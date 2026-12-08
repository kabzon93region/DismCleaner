//! Access to `DismApi.dll` through explicit dynamic loading.
//!
//! Why not `#[link(name = "DismApi")]`: the DLL lives in
//! `%SystemRoot%\System32\Dism\DismApi.dll`, is not on the default search path,
//! and no import library ships with it. Loading it by hand also lets us degrade
//! gracefully on systems (and in WinPE) where DISM is not present at all.

#![allow(non_snake_case)]

use std::ffi::c_void;
use std::sync::Once;

type HRESULT = i32;
type HANDLE = *mut c_void;
type PCWSTR = *const u16;
type DismSession = u32;

const S_OK: HRESULT = 0;

/// `DISM_ONLINE_IMAGE` — the magic image path that means "this machine".
const DISM_ONLINE_IMAGE: &str = "DISM_{53BFAE52-B167-4E2F-B430-370866786B85}";

#[repr(C)]
struct DismFeatureRaw {
    name: *const u16,
    state: i32,
}

#[repr(C)]
struct DismPackageRaw {
    package_name: *const u16,
    package_state: i32,
    release_type: i32,
    install_time: [u32; 2],
}

#[repr(C)]
struct DismCapabilityRaw {
    name: *const u16,
    state: i32,
}

type FnInitialize = unsafe extern "system" fn(u32, PCWSTR, PCWSTR) -> HRESULT;
type FnShutdown = unsafe extern "system" fn() -> HRESULT;
type FnOpenSession = unsafe extern "system" fn(PCWSTR, PCWSTR, PCWSTR, *mut DismSession) -> HRESULT;
type FnCloseSession = unsafe extern "system" fn(DismSession) -> HRESULT;
type FnDelete = unsafe extern "system" fn(*mut c_void) -> HRESULT;
type FnGetFeatures =
    unsafe extern "system" fn(DismSession, PCWSTR, PCWSTR, *mut *mut DismFeatureRaw, *mut u32) -> HRESULT;
type FnGetPackages =
    unsafe extern "system" fn(DismSession, PCWSTR, PCWSTR, *mut *mut DismPackageRaw, *mut u32) -> HRESULT;
type FnGetCapabilities =
    unsafe extern "system" fn(DismSession, PCWSTR, PCWSTR, *mut *mut DismCapabilityRaw, *mut u32) -> HRESULT;
type FnGetLastError = unsafe extern "system" fn(*mut *mut u16) -> HRESULT;

pub struct DismApi {
    _handle: HANDLE,
    initialize: FnInitialize,
    shutdown: FnShutdown,
    open_session: FnOpenSession,
    close_session: FnCloseSession,
    delete: FnDelete,
    get_features: FnGetFeatures,
    get_capabilities: FnGetCapabilities,
    get_packages: FnGetPackages,
    get_last_error: Option<FnGetLastError>,
}

fn to_wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

unsafe fn wide_to_string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *p.add(len) != 0 {
        len += 1;
        if len > 4096 {
            break;
        }
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

impl DismApi {
    /// Load the library and resolve entry points.
    pub fn load() -> Result<DismApi, String> {
        #[link(name = "kernel32")]
        extern "system" {
            fn LoadLibraryExW(path: PCWSTR, file: HANDLE, flags: u32) -> HANDLE;
            fn GetProcAddress(module: HANDLE, name: *const u8) -> *mut c_void;
        }
        const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x0000_1000;
        const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

        let mut candidates: Vec<String> = Vec::new();
        // Asked from Windows, not read from the inherited environment.
        let root = crate::winapi::windows_directory().to_string_lossy().to_string();
        candidates.push(format!(r"{root}\System32\Dism\DismApi.dll"));
        candidates.push(format!(r"{root}\System32\DismApi.dll"));
        candidates.push("DismApi.dll".to_string());

        let mut last = crate::tr!("DismApi.dll не найдена").to_string();
        unsafe {
            for cand in &candidates {
                let w = to_wide(cand);
                let handle = if cand.contains('\\') {
                    LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)
                } else {
                    LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32)
                };
                if handle.is_null() {
                    last = crate::tf!("не загружена {0} (нет файла или не найдена зависимость)", format!("{:}", cand));
                    continue;
                }
                // Every required symbol must resolve; report which one is missing
                // instead of pretending the library is absent.
                let mut missing: Option<String> = None;
                let get = |name: &str| -> *mut c_void {
                    let c = std::ffi::CString::new(name).unwrap_or_default();
                    GetProcAddress(handle, c.as_ptr() as *const u8)
                };
                // Addresses are checked as raw pointers first. Turning a null
                // into a function pointer and only then asking whether it is
                // missing is undefined behaviour, even if it "works" today.
                let mut required = |name: &str| -> *mut c_void {
                    let p = get(name);
                    if p.is_null() && missing.is_none() {
                        missing = Some(name.to_string());
                    }
                    p
                };
                let ptrs = [
                    ("DismInitialize", required("DismInitialize")),
                    ("DismShutdown", required("DismShutdown")),
                    ("DismOpenSession", required("DismOpenSession")),
                    ("DismCloseSession", required("DismCloseSession")),
                    ("DismDelete", required("DismDelete")),
                    ("DismGetFeatures", required("DismGetFeatures")),
                    ("DismGetCapabilities", required("DismGetCapabilities")),
                    ("DismGetPackages", required("DismGetPackages")),
                ];
                if let Some(name) = &missing {
                    last = crate::tf!("в {0} отсутствует функция {1}", format!("{:}", cand), format!("{:}", name));
                    let _ = name;
                    continue;
                }
                if ptrs.iter().any(|(_, p)| p.is_null()) {
                    last = crate::tf!("в {0} не все функции разрешились", format!("{:}", cand));
                    continue;
                }
                let [
                    (_, p_initialize),
                    (_, p_shutdown),
                    (_, p_open),
                    (_, p_close),
                    (_, p_delete),
                    (_, p_features),
                    (_, p_capabilities),
                    (_, p_packages),
                ] = ptrs;
                let initialize: FnInitialize = std::mem::transmute(p_initialize);
                let shutdown: FnShutdown = std::mem::transmute(p_shutdown);
                let open_session: FnOpenSession = std::mem::transmute(p_open);
                let close_session: FnCloseSession = std::mem::transmute(p_close);
                let delete: FnDelete = std::mem::transmute(p_delete);
                let get_features: FnGetFeatures = std::mem::transmute(p_features);
                let get_capabilities: FnGetCapabilities = std::mem::transmute(p_capabilities);
                let get_packages: FnGetPackages = std::mem::transmute(p_packages);
                let last_error_ptr = get("DismGetLastErrorMessage");
                let get_last_error: Option<FnGetLastError> = if last_error_ptr.is_null() {
                    None
                } else {
                    Some(std::mem::transmute(last_error_ptr))
                };
                return Ok(DismApi {
                    _handle: handle,
                    initialize,
                    shutdown,
                    open_session,
                    close_session,
                    delete,
                    get_features,
                    get_capabilities,
                    get_packages,
                    get_last_error,
                });
            }
        }
        Err(last)
    }

    fn error_text(&self, code: HRESULT) -> String {
        let mut hint = dism_hint(code)
            .or_else(|| crate::winapi::hresult_hint(code))
            .map(|h| format!(" — {h}"))
            .unwrap_or_default();
        if let Some(f) = self.get_last_error {
            unsafe {
                let mut msg: *mut u16 = std::ptr::null_mut();
                if f(&mut msg) == S_OK && !msg.is_null() {
                    let text = wide_to_string(msg);
                    let _ = (self.delete)(msg as *mut c_void);
                    if !text.trim().is_empty() {
                        hint.push_str(&format!(" ({})", text.trim()));
                    }
                }
            }
        }
        format!("HRESULT 0x{:08X}{hint}", code as u32)
    }
}

/// Explain the DISM-specific error codes.
///
/// Verified on a machine with a broken servicing stack: `DismInitialize`
/// returns `0xC0040009`, while `DismApi.dll` itself cannot even be loaded by
/// other tools because one of its dependencies is missing (`0x8007007E`).
pub fn dism_hint(code: HRESULT) -> Option<&'static str> {
    match code as u32 {
        0xC004_0001 => Some(crate::tr!("DISM API не инициализирован")),
        0xC004_0002 => Some(crate::tr!("не удалось открыть сессию обслуживания")),
        0xC004_0003 => Some(crate::tr!("сессия не найдена")),
        0xC004_0005 => Some(crate::tr!("не удалось загрузить образ")),
        0xC004_0006 => Some(crate::tr!("операция отменена")),
        0xC004_0009 => Some(crate::tr!("служба CBS (обслуживание компонентов) не отвечает")),
        0xC004_0020 => Some(crate::tr!("не найдены исходные файлы компонентов")),
        0x8004_0154 => Some(crate::tr!("класс COM не зарегистрирован — стек обслуживания Windows повреждён")),
        0x8007_007E => Some(crate::tr!("не найдена зависимость DismApi.dll")),
        _ => None,
    }
}

/// DISM must be initialised once per process.
static INIT: Once = Once::new();

/// An open servicing session. Closed on drop.
pub struct Session<'a> {
    api: &'a DismApi,
    id: DismSession,
}

impl<'a> Session<'a> {
    /// Open a session for the running OS, using `scratch` as DISM's working
    /// directory.
    ///
    /// `scratch` must be an absolute path on a local fixed volume. Leaving it
    /// to DISM is risky: the API then follows `%TEMP%`, and a temp folder on a
    /// secondary volume makes the API fail with `0xC0040009` while the command
    /// line tool fails with `0x80040154`.
    pub fn online(api: &'a DismApi, scratch: &std::path::Path) -> Result<Session<'a>, String> {
        let mut err: Option<String> = None;
        let scratch_w = to_wide(&scratch.to_string_lossy());
        INIT.call_once(|| {
            // DISM_LOG_ERRORS = 2; a NULL log path means the default location.
            let rc = unsafe { (api.initialize)(2, std::ptr::null(), scratch_w.as_ptr()) };
            if rc != S_OK && rc != 0x8007_005Eu32 as i32 {
                err = Some(api.error_text(rc));
            }
        });
        if let Some(e) = err {
            return Err(format!("DismInitialize: {e}"));
        }
        let image = to_wide(DISM_ONLINE_IMAGE);
        // The documented call passes NULL for both directory arguments, but
        // some builds insist on an explicit Windows directory / system drive.
        // Try the cheap variants first and keep whatever works.
        let windows_dir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let system_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let wd = to_wide(&windows_dir);
        let sd = to_wide(&system_drive);

        let variants: [(*const u16, *const u16); 3] = [
            (std::ptr::null(), std::ptr::null()),
            (std::ptr::null(), sd.as_ptr()),
            (wd.as_ptr(), sd.as_ptr()),
        ];
        let mut last = S_OK;
        for (i, (wd_ptr, sd_ptr)) in variants.iter().enumerate() {
            let mut id: DismSession = 0;
            let rc = unsafe { (api.open_session)(image.as_ptr(), *wd_ptr, *sd_ptr, &mut id) };
            if rc == S_OK {
                return Ok(Session { api, id });
            }
            last = rc;
            let _ = i;
        }
        Err(format!("DismOpenSession: {}", api.error_text(last)))
    }

    /// Installed features with their state.
    pub fn features(&self) -> Result<Vec<(String, i32)>, String> {
        let mut ptr: *mut DismFeatureRaw = std::ptr::null_mut();
        let mut count: u32 = 0;
        let rc = unsafe {
            (self.api.get_features)(
                self.id,
                std::ptr::null(),
                std::ptr::null(),
                &mut ptr,
                &mut count,
            )
        };
        if rc != S_OK {
            return Err(format!("DismGetFeatures: {}", self.api.error_text(rc)));
        }
        let mut out = Vec::with_capacity(count as usize);
        if !ptr.is_null() {
            unsafe {
                for i in 0..count as usize {
                    let item = &*ptr.add(i);
                    out.push((wide_to_string(item.name), item.state));
                }
                let _ = (self.api.delete)(ptr as *mut c_void);
            }
        }
        Ok(out)
    }

    /// Installed update packages: name, state, release type, install time.
    pub fn packages(&self) -> Result<Vec<(String, i32, i64)>, String> {
        let mut ptr: *mut DismPackageRaw = std::ptr::null_mut();
        let mut count: u32 = 0;
        let rc = unsafe {
            (self.api.get_packages)(
                self.id,
                std::ptr::null(),
                std::ptr::null(),
                &mut ptr,
                &mut count,
            )
        };
        if rc != S_OK {
            return Err(format!("DismGetPackages: {}", self.api.error_text(rc)));
        }
        let mut out = Vec::with_capacity(count as usize);
        if !ptr.is_null() {
            unsafe {
                for i in 0..count as usize {
                    let item = &*ptr.add(i);
                    let ft =
                        ((item.install_time[1] as u64) << 32) | item.install_time[0] as u64;
                    out.push((wide_to_string(item.package_name), item.package_state, ft as i64));
                }
                let _ = (self.api.delete)(ptr as *mut c_void);
            }
        }
        Ok(out)
    }

    /// Optional capabilities ("возможности по запросу").
    pub fn capabilities(&self) -> Result<Vec<(String, i32)>, String> {
        let mut ptr: *mut DismCapabilityRaw = std::ptr::null_mut();
        let mut count: u32 = 0;
        let rc = unsafe {
            (self.api.get_capabilities)(
                self.id,
                std::ptr::null(),
                std::ptr::null(),
                &mut ptr,
                &mut count,
            )
        };
        if rc != S_OK {
            return Err(format!("DismGetCapabilities: {}", self.api.error_text(rc)));
        }
        let mut out = Vec::with_capacity(count as usize);
        if !ptr.is_null() {
            unsafe {
                for i in 0..count as usize {
                    let item = &*ptr.add(i);
                    out.push((wide_to_string(item.name), item.state));
                }
                let _ = (self.api.delete)(ptr as *mut c_void);
            }
        }
        Ok(out)
    }

    pub fn shutdown(&self) {
        unsafe {
            let _ = (self.api.shutdown)();
        }
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.api.close_session)(self.id);
        }
    }
}

/// Load the library, open a session and run `f`.
///
/// The scratch folder is created inside our own cache directory: a path on a
/// local fixed volume, which DISM accepts.
/// Pick a scratch directory DISM will accept.
///
/// Verified on a real machine: a scratch folder on a **non-system** volume makes
/// `DismInitialize` fail (`0xC0040009`) and the command line tool fail with
/// `0x80040154`, while the same call on `C:` works. So the system volume wins;
/// our own cache is only a fallback.
fn scratch_dir() -> Result<std::path::PathBuf, String> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(root) = std::env::var("SystemRoot") {
        candidates.push(std::path::PathBuf::from(root).join("Temp").join("DismCleaner"));
    }
    if let Ok(drive) = std::env::var("SystemDrive") {
        candidates.push(std::path::PathBuf::from(drive).join("Temp").join("DismCleaner"));
    }
    candidates.push(crate::winapi::writable_dir().join("dism-scratch"));

    for dir in candidates {
        if std::fs::create_dir_all(&dir).is_err() {
            continue;
        }
        return Ok(dir);
    }
    Err(crate::tr!("не удалось подготовить каталог подкачки DISM").to_string())
}
pub fn with_session<T>(f: impl FnOnce(&Session<'_>) -> Result<T, String>) -> Result<T, String> {
    let api = DismApi::load()?;
    let scratch = scratch_dir()?;
    let session = Session::online(&api, &scratch)?;
    let out = f(&session);
    session.shutdown();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loader_reports_a_reason_without_panicking() {
        match DismApi::load() {
            Ok(_) => println!("DismApi.dll загружена"),
            Err(e) => {
                println!("DismApi.dll: {e}");
                assert!(!e.is_empty());
            }
        }
    }

    #[test]
    fn known_hints_exist_for_common_codes() {
        assert!(dism_hint(0xC004_0009u32 as i32).unwrap().contains("CBS"));
        assert!(dism_hint(0x8004_0154u32 as i32).unwrap().contains("COM"));
        assert!(dism_hint(0x1234_5678).is_none());
    }

    #[test]
    fn wide_string_roundtrip() {
        let w = to_wide("Компоненты");
        let s = unsafe { wide_to_string(w.as_ptr()) };
        assert_eq!(s, "Компоненты");
    }
}