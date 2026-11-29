//! Thin Win32 layer: only what the rule engine needs.
//!
//! Declarations are written by hand on purpose: the set is small and stable,
//! and this keeps the crate independent of binding-crate version churn.

#![allow(non_snake_case, clippy::missing_safety_doc)]

use std::ffi::c_void;
use std::path::Path;

use crate::model::Ver;

type BOOL = i32;
type DWORD = u32;
type HKEY = isize;
type HANDLE = *mut c_void;
type PCWSTR = *const u16;
type PWSTR = *mut u16;

const HKEY_CLASSES_ROOT: HKEY = 0x8000_0000u32 as i32 as isize;
const HKEY_CURRENT_USER: HKEY = 0x8000_0001u32 as i32 as isize;
const HKEY_LOCAL_MACHINE: HKEY = 0x8000_0002u32 as i32 as isize;
const HKEY_USERS: HKEY = 0x8000_0003u32 as i32 as isize;
const HKEY_CURRENT_CONFIG: HKEY = 0x8000_0005u32 as i32 as isize;

pub const KEY_READ: DWORD = 0x2_0019;
pub const KEY_WRITE: DWORD = 0x2_0006;
const KEY_WOW64_32KEY: DWORD = 0x0200;

pub const REG_SZ: DWORD = 1;
pub const REG_EXPAND_SZ: DWORD = 2;
pub const REG_BINARY: DWORD = 3;
pub const REG_DWORD: DWORD = 4;
pub const REG_QWORD: DWORD = 11;

pub const ERROR_SUCCESS: DWORD = 0;
const ERROR_MORE_DATA: DWORD = 234;
const ERROR_NO_MORE_ITEMS: DWORD = 259;

const FILE_ATTRIBUTE_REPARSE_POINT: DWORD = 0x400;
const FILE_ATTRIBUTE_DIRECTORY: DWORD = 0x10;

const SC_MANAGER_CONNECT: DWORD = 0x0001;
const SERVICE_QUERY_CONFIG: DWORD = 0x0001;
const SERVICE_CHANGE_CONFIG: DWORD = 0x0002;

const CSIDL_PERSONAL: i32 = 0x0005;

extern "system" {
    fn GetSystemDirectoryW(buf: PWSTR, size: u32) -> u32;
    fn ExpandEnvironmentStringsW(src: PCWSTR, dst: PWSTR, size: u32) -> u32;
    fn GetFileAttributesW(path: PCWSTR) -> DWORD;
    fn DeleteFileW(path: PCWSTR) -> BOOL;
    fn RemoveDirectoryW(path: PCWSTR) -> BOOL;
    fn MoveFileExW(existing: PCWSTR, new: PCWSTR, flags: DWORD) -> BOOL;
    fn SetFileAttributesW(path: PCWSTR, attrs: DWORD) -> BOOL;
    fn LoadLibraryW(name: PCWSTR) -> HANDLE;
    fn GetProcAddress(module: HANDLE, name: *const u8) -> *mut c_void;
    fn CloseHandle(h: HANDLE) -> BOOL;
}

#[link(name = "advapi32")]
extern "system" {
    #[link_name = "GetTokenInformation"]
    fn token_information(
        token: HANDLE,
        class: DWORD,
        info: *mut c_void,
        len: DWORD,
        needed: *mut DWORD,
    ) -> BOOL;
    fn RegCloseKey(key: HKEY) -> DWORD;
    fn RegOpenKeyExW(key: HKEY, sub: PCWSTR, options: DWORD, sam: DWORD, out: *mut HKEY) -> DWORD;
    fn RegQueryValueExW(
        key: HKEY,
        name: PCWSTR,
        reserved: *mut DWORD,
        ty: *mut DWORD,
        data: *mut u8,
        size: *mut DWORD,
    ) -> DWORD;
    fn RegCreateKeyExW(
        key: HKEY,
        sub: PCWSTR,
        reserved: DWORD,
        class: PCWSTR,
        options: DWORD,
        sam: DWORD,
        sa: *const c_void,
        out: *mut HKEY,
        disposition: *mut DWORD,
    ) -> DWORD;
    fn RegSetValueExW(key: HKEY, name: PCWSTR, reserved: DWORD, ty: DWORD, data: *const u8, cb: DWORD)
        -> DWORD;
    fn RegDeleteValueW(key: HKEY, name: PCWSTR) -> DWORD;
    fn RegDeleteKeyW(key: HKEY, sub: PCWSTR) -> DWORD;
    fn RegEnumKeyExW(
        key: HKEY,
        index: DWORD,
        name: PWSTR,
        name_len: *mut DWORD,
        reserved: *mut DWORD,
        class: PWSTR,
        class_len: *mut DWORD,
        last_write: *mut c_void,
    ) -> DWORD;

    fn OpenSCManagerW(machine: PCWSTR, database: PCWSTR, access: DWORD) -> HANDLE;
    fn OpenServiceW(scm: HANDLE, name: PCWSTR, access: DWORD) -> HANDLE;
    fn QueryServiceConfigW(svc: HANDLE, buf: *mut c_void, size: DWORD, needed: *mut DWORD) -> BOOL;
    fn ChangeServiceConfigW(
        svc: HANDLE,
        svc_type: DWORD,
        start_type: DWORD,
        error_control: DWORD,
        binary_path: PCWSTR,
        load_order: PCWSTR,
        tag_id: *mut DWORD,
        dependencies: PCWSTR,
        start_name: PCWSTR,
        password: PCWSTR,
        display_name: PCWSTR,
    ) -> BOOL;
    fn CloseServiceHandle(h: HANDLE) -> BOOL;

    fn OpenProcessToken(process: HANDLE, access: DWORD, token: *mut HANDLE) -> BOOL;
    fn LookupPrivilegeValueW(system: PCWSTR, name: PCWSTR, luid: *mut u64) -> BOOL;
    fn AdjustTokenPrivileges(
        token: HANDLE,
        disable_all: BOOL,
        new_state: *const c_void,
        len: DWORD,
        prev: *mut c_void,
        ret_len: *mut DWORD,
    ) -> BOOL;
    fn GetCurrentProcess() -> HANDLE;
}

#[link(name = "version")]
extern "system" {
    fn GetFileVersionInfoSizeW(path: PCWSTR, handle: *mut DWORD) -> DWORD;
    fn GetFileVersionInfoW(path: PCWSTR, handle: DWORD, size: DWORD, data: *mut c_void) -> BOOL;
    fn VerQueryValueW(
        block: *const c_void,
        sub: PCWSTR,
        out: *mut *mut c_void,
        len: *mut u32,
    ) -> BOOL;
}

#[link(name = "shell32")]
extern "system" {
    fn SHGetFolderPathW(hwnd: *mut c_void, csidl: i32, token: HANDLE, flags: DWORD, path: PWSTR) -> i32;
    fn SHChangeNotify(event: i32, flags: u32, item1: *const c_void, item2: *const c_void);
}

#[link(name = "user32")]
extern "system" {
    fn SendMessageTimeoutW(
        hwnd: *mut c_void,
        msg: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
}

/// `RtlGetVersion` is the only reliable way to get the real OS build.
#[repr(C)]
struct OsVersionInfoW {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    csd: [u16; 128],
}

pub fn to_wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

unsafe fn from_wide_buf(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn os_version() -> Ver {
    unsafe {
        let name = to_wide("ntdll.dll");
        let lib = LoadLibraryW(name.as_ptr());
        if lib.is_null() {
            return Ver([10, 0, 0, 0]);
        }
        let proc = GetProcAddress(lib, b"RtlGetVersion\0".as_ptr());
        if proc.is_null() {
            return Ver([10, 0, 0, 0]);
        }
        let f: extern "system" fn(*mut OsVersionInfoW) -> i32 = std::mem::transmute(proc);
        let mut info = OsVersionInfoW {
            size: std::mem::size_of::<OsVersionInfoW>() as u32,
            major: 0,
            minor: 0,
            build: 0,
            platform: 0,
            csd: [0; 128],
        };
        if f(&mut info) == 0 {
            Ver([info.major, info.minor, info.build, 0])
        } else {
            Ver([10, 0, 0, 0])
        }
    }
}

/// `PROCESSOR_ARCHITECTURE_*` value: x86 = 0, AMD64 = 9, ARM64 = 12.
pub fn arch_code() -> u32 {
    if cfg!(target_arch = "x86_64") {
        9
    } else if cfg!(target_arch = "aarch64") {
        12
    } else {
        0
    }
}

/// Dism++ `ImageFlags`: `1` means "live (online) system".
pub fn image_flags() -> u32 {
    1
}

pub fn expand_env_strings(input: &str) -> String {
    let src = to_wide(input);
    let mut buf = vec![0u16; 32768];
    unsafe {
        let n = ExpandEnvironmentStringsW(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32);
        if n == 0 || n as usize > buf.len() {
            return input.to_string();
        }
        from_wide_buf(&buf)
    }
}

pub fn system_directory() -> Option<String> {
    let mut buf = vec![0u16; 1024];
    unsafe {
        let n = GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32);
        if n == 0 || n as usize > buf.len() {
            return None;
        }
        Some(from_wide_buf(&buf))
    }
}

/// The Windows folder, asked from Windows rather than read from `%SystemRoot%`.
///
/// The environment block is inherited: a program started from a normal shell
/// inherits whatever `SystemRoot` that shell had. An elevated process must not
/// take "where Windows lives" from data it inherited, or it may run a tool from
/// an attacker-chosen folder.
pub fn windows_directory() -> std::path::PathBuf {
    if let Some(system32) = system_directory() {
        if let Some(parent) = std::path::Path::new(&system32).parent() {
            return parent.to_path_buf();
        }
    }
    std::path::PathBuf::from(r"C:\Windows")
}

pub fn documents_directory() -> Option<String> {
    let mut buf = vec![0u16; 1024];
    unsafe {
        let hr = SHGetFolderPathW(std::ptr::null_mut(), CSIDL_PERSONAL, std::ptr::null_mut(), 0, buf.as_mut_ptr());
        if hr >= 0 {
            Some(from_wide_buf(&buf))
        } else {
            None
        }
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetUserDefaultLocaleName(buf: PWSTR, size: i32) -> i32;
}

/// Current user locale, e.g. `ru-RU`.
pub fn user_locale_name() -> String {
    let mut buf = vec![0u16; 128];
    unsafe {
        let n = GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32);
        if n > 0 {
            from_wide_buf(&buf)
        } else {
            "en-US".to_string()
        }
    }
}

pub struct FileInfo {
    pub is_dir: bool,
    pub is_reparse: bool,
}

/// Fixed local drives as `C:\` strings, for rules like `*\System Volume Information`.
pub fn fixed_drives() -> Vec<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: PCWSTR) -> u32;
    }
    const DRIVE_FIXED: u32 = 3;
    let mut out = Vec::new();
    unsafe {
        let mask = GetLogicalDrives();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            let w = to_wide(&root);
            if GetDriveTypeW(w.as_ptr()) == DRIVE_FIXED {
                out.push(root);
            }
        }
    }
    out
}

pub fn file_info(path: &Path) -> Option<FileInfo> {
    let w = to_wide(&path.to_string_lossy());
    unsafe {
        let attrs = GetFileAttributesW(w.as_ptr());
        if attrs == u32::MAX {
            return None;
        }
        Some(FileInfo {
            is_dir: attrs & FILE_ATTRIBUTE_DIRECTORY != 0,
            is_reparse: attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0,
        })
    }
}

pub fn file_exists(path: &Path) -> bool {
    file_info(path).is_some()
}

pub fn file_version(path: &Path) -> Option<Ver> {
    let w = to_wide(&path.to_string_lossy());
    unsafe {
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeW(w.as_ptr(), &mut handle);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(w.as_ptr(), 0, size, data.as_mut_ptr() as *mut c_void) == 0 {
            return None;
        }
        let sub = to_wide("\\");
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if VerQueryValueW(data.as_ptr() as *const c_void, sub.as_ptr(), &mut ptr, &mut len) == 0
            || ptr.is_null()
            || len < 16
        {
            return None;
        }
        let fixed = std::slice::from_raw_parts(ptr as *const u32, 4);
        // VS_FIXEDFILEINFO starts with signature, strucVersion, then MS/LS pairs.
        let ms = *fixed.get(2)?;
        let ls = *fixed.get(3)?;
        Some(Ver([ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff]))
    }
}

// ---------------------------------------------------------------- registry

/// Integrity level of the current process, as the RID of its mandatory label.
///
/// `0x1000` low, `0x2000` medium, `0x3000` high, `0x4000` system. A sandboxed
/// process runs low and cannot write `HKEY_CURRENT_USER\SOFTWARE` at all, which
/// is why settings would fail with `ACCESS_DENIED` — worth telling the user
/// instead of showing a bare error code.
pub fn integrity_level() -> u32 {
    const TOKEN_QUERY: DWORD = 0x0008;
    const TOKEN_INTEGRITY_LEVEL: DWORD = 25;
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return 0;
        }
        let mut needed = 0u32;
        token_information(
            token,
            TOKEN_INTEGRITY_LEVEL,
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
        if needed == 0 {
            CloseHandle(token);
            return 0;
        }
        let mut buf = vec![0u8; needed as usize];
        let ok = token_information(
            token,
            TOKEN_INTEGRITY_LEVEL,
            buf.as_mut_ptr() as *mut c_void,
            needed,
            &mut needed,
        );
        CloseHandle(token);
        if ok == 0 {
            return 0;
        }
        // TOKEN_MANDATORY_LABEL starts with SID_AND_ATTRIBUTES whose first
        // field is the SID pointer; the last sub-authority is the level.
        let sid = *(buf.as_ptr() as *const *const u8);
        if sid.is_null() {
            return 0;
        }
        let count = *sid.add(1) as usize;
        if count == 0 {
            return 0;
        }
        let last = sid.add(8 + 4 * (count - 1)) as *const u32;
        *last
    }
}

/// One short phrase for the log, in plain words.
///
/// "Песочница" in the old wording meant nothing to a person reading the window:
/// what actually happened is that the program was started from a folder Windows
/// does not trust, so it may only read.
pub fn integrity_name(level: u32) -> &'static str {
    match level {
        0 => crate::tr!("неизвестно"),
        l if l < 0x2000 => crate::tr!("из небезопасного места (только чтение)"),
        l if l < 0x3000 => crate::tr!("обычный"),
        l if l < 0x4000 => crate::tr!("с правами администратора"),
        _ => crate::tr!("системный"),
    }
}

// ----------------------------------------------------------- folder security

/// Security identifier and an access-control list, as Windows passes them.
type Psid = *mut c_void;
type Pacl = *const c_void;

#[repr(C)]
struct SidAuthority {
    value: [u8; 6],
}

/// Self-relative ACL header: revision, size, then the number of entries.
#[repr(C)]
struct AclHeader {
    revision: u8,
    sbz1: u8,
    size: u16,
    count: u16,
    sbz2: u16,
}

/// Size of [`AclHeader`], i.e. where the first entry starts.
const ACL_HEADER: usize = 8;

const ACCESS_ALLOWED_ACE_TYPE: u8 = 0x00;
const ACCESS_DENIED_ACE_TYPE: u8 = 0x01;
const ACCESS_ALLOWED_CALLBACK_ACE_TYPE: u8 = 0x09;
const ACCESS_DENIED_CALLBACK_ACE_TYPE: u8 = 0x0A;

#[link(name = "advapi32")]
extern "system" {
    #[link_name = "GetNamedSecurityInfoW"]
    fn named_security_info(
        object: PCWSTR,
        object_type: DWORD,
        security_info: DWORD,
        owner: *mut Psid,
        group: *mut Psid,
        dacl: *mut Pacl,
        sacl: *mut Pacl,
        descriptor: *mut Psid,
    ) -> DWORD;
    #[link_name = "AllocateAndInitializeSid"]
    fn allocate_sid(
        authority: *const SidAuthority,
        count: u8,
        a0: DWORD,
        a1: DWORD,
        a2: DWORD,
        a3: DWORD,
        a4: DWORD,
        a5: DWORD,
        a6: DWORD,
        a7: DWORD,
        sid: *mut Psid,
    ) -> BOOL;
    #[link_name = "FreeSid"]
    fn free_sid(sid: Psid) -> Psid;
    #[link_name = "GetLengthSid"]
    fn length_sid(sid: Psid) -> DWORD;
    #[link_name = "EqualSid"]
    fn equal_sid(first: Psid, second: Psid) -> BOOL;
}

#[link(name = "kernel32")]
extern "system" {
    #[link_name = "LocalFree"]
    fn local_free(memory: *mut c_void) -> *mut c_void;
}

/// Can an ordinary user of this account change this file — write, replace, rename
/// or delete it?
///
/// This is the question behind the approved rule "portable copy may only look".
/// Windows itself answers it: we read the object's access list and walk it,
/// comparing the real SIDs of the running account, `BUILTIN\Users`,
/// `Authenticated Users` and `Everyone`. Administrator rights are deliberately
/// ignored: the point is whether *someone else, running as this user without
/// elevation*, could replace the program before it asks for elevation.
///
/// `None` means Windows could not tell (missing path, unreadable security
/// descriptor, an entry type this code does not understand). Callers must treat
/// it as "not safe".
pub fn users_may_change(path: &Path) -> Option<bool> {
    // Write data / append / write EA / write attributes / delete / delete child /
    // change permissions / take ownership.
    const CHANGING: DWORD = 0x2 | 0x4 | 0x10 | 0x100 | 0x1_0000 | 0x40 | 0x4_0000 | 0x8_0000;
    check_rights(path, CHANGING)
}

/// Can an ordinary user replace or remove *entries inside* this folder?
///
/// Adding a new file to a folder is not the same as replacing the program that is
/// already there: a folder created at the root of a drive lets an ordinary user
/// create files but not delete or rename existing ones. Only the rights that allow
/// replacing or removing a child count here.
pub fn users_may_replace_children(dir: &Path) -> Option<bool> {
    // Delete / delete child / change permissions / take ownership.
    const REPLACING: DWORD = 0x1_0000 | 0x40 | 0x4_0000 | 0x8_0000;
    check_rights(dir, REPLACING)
}

fn check_rights(path: &Path, bits: DWORD) -> Option<bool> {
    const SE_FILE_OBJECT: DWORD = 1;
    const DACL_SECURITY_INFORMATION: DWORD = 0x0000_0004;

    let wide = to_wide(&path.to_string_lossy());
    let mut dacl: Pacl = std::ptr::null();
    let mut descriptor: Psid = std::ptr::null_mut();
    unsafe {
        let code = named_security_info(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        );
        if code != 0 || descriptor.is_null() {
            return None;
        }
        // No access list at all means "everyone may do anything".
        let answer = if dacl.is_null() {
            Some(true)
        } else {
            changing_rights(dacl, bits)
        };
        local_free(descriptor);
        answer
    }
}

/// Does any trustee that represents an ordinary user have a changing right?
///
/// The access list is walked by hand instead of asking
/// `GetEffectiveRightsFromAcl`: that helper treats the CREATOR OWNER entry as
/// meaning "the trustee asked about", so every administrator looked like the
/// owner of `C:\Program Files` and the folder looked writable. Walking the list
/// compares real SIDs, and an entry type this code does not understand makes the
/// answer "unknown" rather than "safe".
unsafe fn changing_rights(dacl: Pacl, changing: DWORD) -> Option<bool> {
    let header = &*(dacl as *const AclHeader);
    let total = header.size as usize;
    if total < ACL_HEADER || header.count as usize > 4096 {
        return None;
    }
    let trustees = relevant_sids();
    if trustees.is_empty() {
        return None;
    }
    let mut allowed: DWORD = 0;
    let mut denied: DWORD = 0;
    let mut offset = ACL_HEADER;
    for _ in 0..header.count {
        if offset + 8 > total {
            return None;
        }
        let ace = (dacl as *const u8).add(offset);
        let ace_type = *ace;
        let ace_size = *(ace.add(2) as *const u16) as usize;
        if ace_size < 8 || offset + ace_size > total {
            return None;
        }
        let mask = *(ace.add(4) as *const DWORD);
        let sid = ace.add(8) as Psid;
        let ours = trustees
            .iter()
            .any(|known| equal_sid(sid, known.as_ptr() as Psid) != 0);
        match ace_type {
            ACCESS_ALLOWED_ACE_TYPE | ACCESS_ALLOWED_CALLBACK_ACE_TYPE if ours => allowed |= mask,
            ACCESS_DENIED_ACE_TYPE | ACCESS_DENIED_CALLBACK_ACE_TYPE if ours => denied |= mask,
            ACCESS_ALLOWED_ACE_TYPE
            | ACCESS_ALLOWED_CALLBACK_ACE_TYPE
            | ACCESS_DENIED_ACE_TYPE
            | ACCESS_DENIED_CALLBACK_ACE_TYPE => {}
            // Object ACEs and anything newer: refuse to guess.
            _ => return None,
        }
        offset += ace_size;
    }
    Some((allowed & !denied) & changing != 0)
}

/// SIDs that stand for "an ordinary user of this machine".
unsafe fn relevant_sids() -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    if let Some(account) = current_user_sid() {
        out.push(account);
    }
    // BUILTIN\Users, NT AUTHORITY\Authenticated Users, and Everyone: a normal
    // (non-elevated) process always carries at least one of these.
    let wanted = [
        (SidAuthority { value: [0, 0, 0, 0, 0, 5] }, 2u8, 32u32, 545u32),
        (SidAuthority { value: [0, 0, 0, 0, 0, 5] }, 1u8, 11u32, 0u32),
        (SidAuthority { value: [0, 0, 0, 0, 0, 1] }, 1u8, 0u32, 0u32),
    ];
    for (authority, count, first, second) in wanted {
        let mut sid: Psid = std::ptr::null_mut();
        if allocate_sid(&authority, count, first, second, 0, 0, 0, 0, 0, 0, &mut sid) != 0 {
            if let Some(copy) = copy_sid(sid) {
                out.push(copy);
            }
            free_sid(sid);
        }
    }
    out
}

/// Byte copy of a SID, so it can outlive the buffer that produced it.
unsafe fn copy_sid(sid: Psid) -> Option<Vec<u8>> {
    if sid.is_null() {
        return None;
    }
    let len = length_sid(sid) as usize;
    if len == 0 {
        return None;
    }
    let mut copy = vec![0u8; len];
    std::ptr::copy_nonoverlapping(sid as *const u8, copy.as_mut_ptr(), len);
    Some(copy)
}

/// Copy of the SID of the account running this process.
unsafe fn current_user_sid() -> Option<Vec<u8>> {
    const TOKEN_QUERY: DWORD = 0x0008;
    const TOKEN_USER: DWORD = 1;
    let mut token: HANDLE = std::ptr::null_mut();
    if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
        return None;
    }
    let mut needed = 0u32;
    token_information(
        token,
        TOKEN_USER,
        std::ptr::null_mut(),
        0,
        &mut needed,
    );
    if needed == 0 {
        CloseHandle(token);
        return None;
    }
    let mut buffer = vec![0u8; needed as usize];
    let ok = token_information(
        token,
        TOKEN_USER,
        buffer.as_mut_ptr() as *mut c_void,
        needed,
        &mut needed,
    );
    CloseHandle(token);
    if ok == 0 {
        return None;
    }
    // TOKEN_USER starts with SID_AND_ATTRIBUTES { PSID Sid; DWORD Attributes; }.
    let sid = *(buffer.as_ptr() as *const Psid);
    copy_sid(sid)
}

pub struct RegValue {
    pub ty: DWORD,
    pub data: Vec<u8>,
}

fn split_root(key: &str) -> Option<(HKEY, String)> {
    let key = key.trim();
    let (root, rest) = if let Some(r) = key.strip_prefix("HKEY_LOCAL_MACHINE") {
        (HKEY_LOCAL_MACHINE, r)
    } else if let Some(r) = key.strip_prefix("HKLM") {
        (HKEY_LOCAL_MACHINE, r)
    } else if let Some(r) = key.strip_prefix("HKEY_CURRENT_USER") {
        (HKEY_CURRENT_USER, r)
    } else if let Some(r) = key.strip_prefix("HKCU") {
        (HKEY_CURRENT_USER, r)
    } else if let Some(r) = key.strip_prefix("HKEY_CLASSES_ROOT") {
        (HKEY_CLASSES_ROOT, r)
    } else if let Some(r) = key.strip_prefix("HKCR") {
        (HKEY_CLASSES_ROOT, r)
    } else if let Some(r) = key.strip_prefix("HKEY_USERS") {
        (HKEY_USERS, r)
    } else if let Some(r) = key.strip_prefix("HKU") {
        (HKEY_USERS, r)
    } else if let Some(r) = key.strip_prefix("HKEY_CURRENT_CONFIG") {
        (HKEY_CURRENT_CONFIG, r)
    } else if let Some(r) = key.strip_prefix("HKCC") {
        (HKEY_CURRENT_CONFIG, r)
    } else {
        return None;
    };
    Some((root, rest.trim_start_matches('\\').to_string()))
}

fn open_key(key: &str, sam: DWORD, wow64: bool) -> Option<HKEY> {
    let (root, sub) = split_root(key)?;
    let sub_w = to_wide(&sub);
    let sam = if wow64 { sam | KEY_WOW64_32KEY } else { sam };
    unsafe {
        let mut h: HKEY = 0;
        let rc = RegOpenKeyExW(root, sub_w.as_ptr(), 0, sam, &mut h);
        if rc == ERROR_SUCCESS {
            Some(h)
        } else {
            None
        }
    }
}

pub fn reg_key_exists(key: &str) -> bool {
    match open_key(key, KEY_READ, false) {
        Some(h) => {
            unsafe { RegCloseKey(h) };
            true
        }
        None => false,
    }
}

pub fn reg_query(key: &str, value: Option<&str>) -> Option<RegValue> {
    let h = open_key(key, KEY_READ, false)?;
    let name_w = value.map(to_wide);
    let name_ptr = name_w.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
    unsafe {
        let mut ty: DWORD = 0;
        let mut size: DWORD = 0;
        let rc = RegQueryValueExW(h, name_ptr, std::ptr::null_mut(), &mut ty, std::ptr::null_mut(), &mut size);
        if rc != ERROR_SUCCESS && rc != ERROR_MORE_DATA {
            RegCloseKey(h);
            return None;
        }
        let mut data = vec![0u8; size as usize + 2];
        let mut size2 = data.len() as DWORD;
        let rc = RegQueryValueExW(h, name_ptr, std::ptr::null_mut(), &mut ty, data.as_mut_ptr(), &mut size2);
        RegCloseKey(h);
        if rc != ERROR_SUCCESS {
            return None;
        }
        data.truncate(size2 as usize);
        Some(RegValue { ty, data })
    }
}

/// Human-readable representation used for `Data="…"` comparisons.
pub fn reg_value_to_string(v: &RegValue) -> String {
    match v.ty {
        REG_DWORD => {
            if v.data.len() >= 4 {
                u32::from_le_bytes([v.data[0], v.data[1], v.data[2], v.data[3]]).to_string()
            } else {
                String::new()
            }
        }
        REG_QWORD => {
            let mut b = [0u8; 8];
            for (i, x) in v.data.iter().take(8).enumerate() {
                b[i] = *x;
            }
            u64::from_le_bytes(b).to_string()
        }
        REG_SZ | REG_EXPAND_SZ => {
            let units: Vec<u16> = v
                .data
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            from_wide_units(&units)
        }
        _ => v.data.iter().map(|b| format!("{b:02X}")).collect(),
    }
}

pub fn from_wide_units(units: &[u16]) -> String {
    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

pub fn reg_type_code(name: &str) -> Option<DWORD> {
    match name.trim().to_ascii_uppercase().as_str() {
        "REG_SZ" => Some(REG_SZ),
        "REG_EXPAND_SZ" => Some(REG_EXPAND_SZ),
        "REG_BINARY" => Some(REG_BINARY),
        "REG_DWORD" => Some(REG_DWORD),
        "REG_QWORD" => Some(REG_QWORD),
        _ => None,
    }
}

pub fn reg_type_name(code: DWORD) -> &'static str {
    match code {
        REG_SZ => "REG_SZ",
        REG_EXPAND_SZ => "REG_EXPAND_SZ",
        REG_BINARY => "REG_BINARY",
        REG_DWORD => "REG_DWORD",
        REG_QWORD => "REG_QWORD",
        _ => "REG_NONE",
    }
}

/// Encode a textual `Data="…"` attribute into registry bytes.
pub fn encode_reg_data(ty: DWORD, text: &str) -> Vec<u8> {
    match ty {
        REG_DWORD => {
            let v: u32 = text.trim().parse().unwrap_or(0);
            v.to_le_bytes().to_vec()
        }
        REG_QWORD => {
            let v: u64 = text.trim().parse().unwrap_or(0);
            v.to_le_bytes().to_vec()
        }
        REG_BINARY => {
            let cleaned: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
            let mut out = Vec::new();
            let bytes = cleaned.as_bytes();
            let mut i = 0;
            while i + 1 < bytes.len() {
                let pair = std::str::from_utf8(&bytes[i..i + 2]).unwrap_or("00");
                out.push(u8::from_str_radix(pair, 16).unwrap_or(0));
                i += 2;
            }
            out
        }
        _ => {
            let mut out: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
            out.extend_from_slice(&[0, 0]);
            out
        }
    }
}

pub fn reg_write(
    key: &str,
    value: Option<&str>,
    ty: DWORD,
    data: &[u8],
    op: crate::model::RegOp,
    default_data: Option<&[u8]>,
    wow64: bool,
) -> Result<(), DWORD> {
    let (root, sub) = split_root(key).ok_or(1u32)?;
    let sub_w = to_wide(&sub);
    let sam = KEY_WRITE | if wow64 { KEY_WOW64_32KEY } else { 0 };
    unsafe {
        let mut h: HKEY = 0;
        let rc = RegCreateKeyExW(
            root,
            sub_w.as_ptr(),
            0,
            std::ptr::null(),
            0,
            sam,
            std::ptr::null(),
            &mut h,
            std::ptr::null_mut(),
        );
        if rc != ERROR_SUCCESS {
            return Err(rc);
        }
        let name_w = value.map(to_wide);
        let name_ptr = name_w.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());

        let final_data: Vec<u8> = match op {
            crate::model::RegOp::Set => data.to_vec(),
            _ => {
                // Read current value; fall back to the rule's Default.
                let current = reg_query(key, value);
                let base: u64 = match (&current, op) {
                    (Some(v), _) if v.ty == REG_DWORD && v.data.len() >= 4 => {
                        u32::from_le_bytes([v.data[0], v.data[1], v.data[2], v.data[3]]) as u64
                    }
                    _ => match default_data {
                        Some(d) if d.len() >= 4 => {
                            u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as u64
                        }
                        _ => 0,
                    },
                };
                let operand = if data.len() >= 4 {
                    u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as u64
                } else {
                    0
                };
                let result = match op {
                    crate::model::RegOp::Or => base | operand,
                    crate::model::RegOp::And => base & operand,
                    crate::model::RegOp::Xor => base ^ operand,
                    crate::model::RegOp::Set => operand,
                } as u32;
                result.to_le_bytes().to_vec()
            }
        };
        let ty = match op {
            crate::model::RegOp::Set => ty,
            _ => REG_DWORD,
        };
        let rc = RegSetValueExW(h, name_ptr, 0, ty, final_data.as_ptr(), final_data.len() as DWORD);
        RegCloseKey(h);
        if rc == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(rc)
        }
    }
}

pub fn reg_delete_value(key: &str, value: &str, wow64: bool) -> Result<(), DWORD> {
    let h = open_key(key, KEY_WRITE, wow64).ok_or(2u32)?;
    let name_w = to_wide(value);
    unsafe {
        let rc = RegDeleteValueW(h, name_w.as_ptr());
        RegCloseKey(h);
        if rc == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(rc)
        }
    }
}

/// Delete a key and all of its subkeys.
pub fn reg_delete_tree(key: &str, wow64: bool) -> Result<(), DWORD> {
    let h = open_key(key, KEY_READ | KEY_WRITE, wow64).ok_or(2u32)?;
    unsafe {
        let mut names: Vec<String> = Vec::new();
        let mut index = 0u32;
        loop {
            let mut buf = vec![0u16; 512];
            let mut len = 512u32;
            let rc = RegEnumKeyExW(
                h,
                index,
                buf.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc != ERROR_SUCCESS {
                break;
            }
            names.push(from_wide_buf(&buf));
            index += 1;
        }
        RegCloseKey(h);
        for name in names {
            let child = format!("{}\\{}", key.trim_end_matches('\\'), name);
            let _ = reg_delete_tree(&child, wow64);
        }
    }
    let (root, sub) = split_root(key).ok_or(1u32)?;
    let sub_w = to_wide(&sub);
    unsafe {
        let rc = RegDeleteKeyW(root, sub_w.as_ptr());
        if rc == ERROR_SUCCESS || rc == 2 {
            Ok(())
        } else {
            Err(rc)
        }
    }
}

pub fn reg_move(
    key: &str,
    new_key: &str,
    value: Option<&str>,
    new_value: Option<&str>,
    wow64: bool,
) -> Result<(), DWORD> {
    match value {
        Some(v) => {
            let current = reg_query(key, Some(v)).ok_or(2u32)?;
            let target_name = new_value.unwrap_or(v);
            reg_write(new_key, Some(target_name), current.ty, &current.data, crate::model::RegOp::Set, None, wow64)?;
            reg_delete_value(key, v, wow64)
        }
        None => {
            // Move a whole key: copy values one level deep, then delete source.
            let h = open_key(key, KEY_READ, wow64).ok_or(2u32)?;
            let mut names: Vec<String> = Vec::new();
            unsafe {
                let mut index = 0u32;
                loop {
                    let mut buf = vec![0u16; 512];
                    let mut len = 512u32;
                    let mut ty = 0u32;
                    let mut size = 0u32;
                    let rc = RegEnumValueW(
                        h,
                        index,
                        buf.as_mut_ptr(),
                        &mut len,
                        std::ptr::null_mut(),
                        &mut ty,
                        std::ptr::null_mut(),
                        &mut size,
                    );
                    if rc == ERROR_NO_MORE_ITEMS || rc != ERROR_SUCCESS {
                        break;
                    }
                    names.push(from_wide_buf(&buf));
                    index += 1;
                }
                RegCloseKey(h);
            }
            for n in names {
                if let Some(v) = reg_query(key, Some(&n)) {
                    reg_write(new_key, Some(&n), v.ty, &v.data, crate::model::RegOp::Set, None, wow64)?;
                }
            }
            reg_delete_tree(key, wow64)
        }
    }
}

#[link(name = "advapi32")]
extern "system" {
    fn RegEnumValueW(
        key: HKEY,
        index: DWORD,
        name: PWSTR,
        name_len: *mut DWORD,
        reserved: *mut DWORD,
        ty: *mut DWORD,
        data: *mut u8,
        size: *mut DWORD,
    ) -> DWORD;
}

// ----------------------------------------------------------------- services

pub fn service_start_type(name: &str) -> Option<u32> {
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return None;
        }
        let name_w = to_wide(name);
        let svc = OpenServiceW(scm, name_w.as_ptr(), SERVICE_QUERY_CONFIG);
        if svc.is_null() {
            CloseServiceHandle(scm);
            return None;
        }
        let mut buf = vec![0u8; 8192];
        let mut needed = 0u32;
        let ok = QueryServiceConfigW(
            svc,
            buf.as_mut_ptr() as *mut c_void,
            buf.len() as u32,
            &mut needed,
        );
        CloseServiceHandle(svc);
        CloseServiceHandle(scm);
        if ok == 0 {
            return None;
        }
        // QUERY_SERVICE_CONFIGW: dwServiceType, dwStartType, dwErrorControl, …
        let words = buf.as_ptr() as *const u32;
        Some(*words.add(1))
    }
}

pub fn set_service_start(name: &str, start_type: u32) -> bool {
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return false;
        }
        let name_w = to_wide(name);
        let svc = OpenServiceW(scm, name_w.as_ptr(), SERVICE_CHANGE_CONFIG);
        if svc.is_null() {
            CloseServiceHandle(scm);
            return false;
        }
        let ok = ChangeServiceConfigW(
            svc,
            0xFFFF_FFFF, // SERVICE_NO_CHANGE
            start_type,
            0xFFFF_FFFF,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        );
        CloseServiceHandle(svc);
        CloseServiceHandle(scm);
        ok != 0
    }
}

// ------------------------------------------------------------- shell / misc

/// Relaunch this executable elevated (UAC prompt). Returns true when started.
pub fn run_elevated(exe: &Path) -> bool {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            op: PCWSTR,
            file: PCWSTR,
            params: PCWSTR,
            dir: PCWSTR,
            show: i32,
        ) -> HANDLE;
    }
    let op = to_wide("runas");
    let file = to_wide(&exe.to_string_lossy());
    unsafe {
        let r = ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        );
        (r as isize) > 32
    }
}

/// Open an `https:` address in the default browser. Returns true when Windows
/// accepted the request.
///
/// Only a fixed address written into the program reaches this function — never
/// text from a file, a preset or the clipboard.
pub fn open_web_page(url: &str) -> bool {
    if !url.starts_with("https://") {
        return false;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            op: PCWSTR,
            file: PCWSTR,
            params: PCWSTR,
            dir: PCWSTR,
            show: i32,
        ) -> HANDLE;
    }
    let op = to_wide("open");
    let file = to_wide(url);
    unsafe {
        let r = ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        );
        (r as isize) > 32
    }
}

/// Simple modal message box (used when the GUI is started with console args).
pub fn message_box(title: &str, text: &str) {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: *mut c_void, text: PCWSTR, caption: PCWSTR, flags: u32) -> i32;
    }
    let t = to_wide(text);
    let c = to_wide(title);
    unsafe {
        MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), 0x0000_0040);
    }
}

pub fn sh_change_notify_assoc() {
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    const SHCNF_IDLIST: u32 = 0;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) }
}

pub fn send_setting_change(msg: u32, wparam: usize, lparam: isize, explorer_only: bool) {
    const WM_SETTINGCHANGE: u32 = 0x001A;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;
    let msg = if msg == 0 { WM_SETTINGCHANGE } else { msg };
    let target: *mut c_void = if explorer_only {
        std::ptr::null_mut()
    } else {
        0xFFFFusize as *mut c_void // HWND_BROADCAST
    };
    let mut result = 0usize;
    unsafe {
        SendMessageTimeoutW(target, msg, wparam, lparam, SMTO_ABORTIFHUNG, 1000, &mut result);
    }
}

/// Full path of a system tool.
///
/// Never resolved through `%PATH%`: an elevated process must run the real file
/// from the Windows folder, not a same-named file somewhere earlier in the path.
pub fn system32_exe(file: &str) -> std::path::PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    std::path::PathBuf::from(root).join("System32").join(file)
}

pub fn delete_file(path: &Path) -> bool {
    delete_file_code(path).is_ok()
}

/// Delete one file and report the Win32 error code when it fails.
pub fn delete_file_code(path: &Path) -> Result<(), u32> {
    let w = to_wide(&path.to_string_lossy());
    unsafe {
        if DeleteFileW(w.as_ptr()) != 0 {
            return Ok(());
        }
    }
    let first = std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(0) as u32;
    // A read-only file must be cleared before it can be deleted.
    if let Ok(meta) = std::fs::metadata(path) {
        let mut p = meta.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        let _ = std::fs::set_permissions(path, p);
    }
    let w = to_wide(&path.to_string_lossy());
    unsafe {
        if DeleteFileW(w.as_ptr()) != 0 {
            return Ok(());
        }
    }
    let second = std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(0) as u32;
    Err(if second != 0 { second } else { first })
}

pub fn remove_dir(path: &Path) -> bool {
    remove_dir_code(path).is_ok()
}

/// Remove one empty folder and report the Win32 error code when it fails.
pub fn remove_dir_code(path: &Path) -> Result<(), u32> {
    let w = to_wide(&path.to_string_lossy());
    unsafe {
        if RemoveDirectoryW(w.as_ptr()) != 0 {
            return Ok(());
        }
    }
    let first = std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(0) as u32;
    // Read-only and system folders refuse removal until the attribute is gone.
    clear_attributes(path);
    let w = to_wide(&path.to_string_lossy());
    unsafe {
        if RemoveDirectoryW(w.as_ptr()) != 0 {
            return Ok(());
        }
    }
    let second = std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(0) as u32;
    Err(if second != 0 { second } else { first })
}

/// Drop read-only/system attributes so the entry can be removed.
pub fn clear_attributes(path: &Path) -> bool {
    const FILE_ATTRIBUTE_NORMAL: DWORD = 0x80;
    let w = to_wide(&path.to_string_lossy());
    unsafe { SetFileAttributesW(w.as_ptr(), FILE_ATTRIBUTE_NORMAL) != 0 }
}

/// Ask Windows to delete the entry at the next reboot.
///
/// This is the only way to get rid of a file another program keeps open: the
/// delete is queued in the registry (`PendingFileRenameOperations`) and runs
/// before anything else starts. Same trick Dism++ uses.
pub fn delete_on_reboot(path: &Path) -> bool {
    const MOVEFILE_DELAY_UNTIL_REBOOT: DWORD = 0x4;
    let w = to_wide(&path.to_string_lossy());
    unsafe { MoveFileExW(w.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) != 0 }
}

/// Take ownership of one entry and grant Administrators full access.
///
/// Only used right before deleting something Windows refuses to touch
/// (`C:\Windows\Installer\$PatchCache$`, other users' recycle bins). Uses the
/// system tools because they are language independent through the group SID.
pub fn take_ownership(path: &Path) -> bool {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let takeown = format!("{sys}\\System32\\takeown.exe");
    let icacls = format!("{sys}\\System32\\icacls.exe");
    if !Path::new(&takeown).exists() || !Path::new(&icacls).exists() {
        return false;
    }
    let target = path.to_string_lossy().to_string();
    let owned = run_capture(
        &takeown,
        &[
            "/f".to_string(),
            target.clone(),
            "/a".to_string(),
            "/d".to_string(),
            "y".to_string(),
        ],
    )
    .map(|(code, _)| code == 0)
    .unwrap_or(false);
    let granted = run_capture(
        &icacls,
        &[
            target,
            "/grant".to_string(),
            "*S-1-5-32-544:(F)".to_string(),
            "/c".to_string(),
            "/q".to_string(),
        ],
    )
    .map(|(code, _)| code == 0)
    .unwrap_or(false);
    owned || granted
}

/// Privileges a cleanup pass needs: reading files it was not granted access to,
/// restoring them after a failed delete, and taking ownership of leftovers.
///
/// Deliberately without `SeDebugPrivilege`: the program never inspects other
/// processes, so holding that right would only widen the damage of a mistake.
/// Enabled only for the duration of a real (non-estimate) operation.
pub fn enable_file_privileges() -> Vec<String> {
    enable_privileges(&[
        "SeBackupPrivilege",
        "SeRestorePrivilege",
        "SeTakeOwnershipPrivilege",
    ])
}

/// Enable a set of privileges for the current process (best effort).
pub fn enable_privileges(names: &[&str]) -> Vec<String> {
    let mut enabled = Vec::new();
    unsafe {
        const TOKEN_ADJUST_PRIVILEGES: u32 = 0x0020;
        const TOKEN_QUERY: u32 = 0x0008;
        const SE_PRIVILEGE_ENABLED: u32 = 0x0000_0002;
        #[repr(C)]
        struct TokenPrivileges {
            count: u32,
            luid: u64,
            attributes: u32,
        }
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0 {
            return enabled;
        }
        for name in names {
            let name_w = to_wide(name);
            let mut luid = 0u64;
            if LookupPrivilegeValueW(std::ptr::null(), name_w.as_ptr(), &mut luid) == 0 {
                continue;
            }
            let tp = TokenPrivileges {
                count: 1,
                luid,
                attributes: SE_PRIVILEGE_ENABLED,
            };
            let ok = AdjustTokenPrivileges(
                token,
                0,
                &tp as *const _ as *const c_void,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if ok != 0 {
                enabled.push((*name).to_string());
            }
        }
        CloseHandle(token);
    }
    enabled
}

/// Small helper used by the read-only tests.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        const TOKEN_QUERY: u32 = 0x0008;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        #[repr(C)]
        struct TokenElevation {
            token_is_elevated: u32,
        }
        const TOKEN_ELEVATION: u32 = 20;
        let mut elev = TokenElevation { token_is_elevated: 0 };
        let mut ret = 0u32;
        let ok = token_information(
            token,
            TOKEN_ELEVATION,
            &mut elev as *mut _ as *mut c_void,
            std::mem::size_of::<TokenElevation>() as u32,
            &mut ret,
        );
        CloseHandle(token);
        ok != 0 && elev.token_is_elevated != 0
    }
}

// ------------------------------------------------------------- event logs

#[link(name = "wevtapi")]
extern "system" {
    fn EvtOpenChannelEnum(session: u64, flags: u32) -> HANDLE;
    fn EvtNextChannelPath(
        channel_enum: HANDLE,
        buffer_size: u32,
        buffer: PWSTR,
        buffer_used: *mut u32,
    ) -> BOOL;
    fn EvtClearLog(
        session: u64,
        channel: PCWSTR,
        target_log_file: PCWSTR,
        flags: u32,
    ) -> BOOL;
    fn EvtClose(object: HANDLE) -> BOOL;
}

/// `%SystemRoot%\System32\winevt\Logs`
pub fn event_log_dir() -> Option<std::path::PathBuf> {
    let root = std::env::var("SystemRoot").ok()?;
    Some(
        std::path::PathBuf::from(root)
            .join("System32")
            .join("winevt")
            .join("Logs"),
    )
}

/// All event log channel names registered on this system.
pub fn enumerate_event_channels() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let handle = EvtOpenChannelEnum(0, 0);
        if handle.is_null() {
            return out;
        }
        loop {
            let mut buf = vec![0u16; 1024];
            let mut used = 0u32;
            let ok = EvtNextChannelPath(
                handle,
                buf.len() as u32,
                buf.as_mut_ptr(),
                &mut used,
            );
            if ok == 0 {
                break;
            }
            out.push(from_wide_buf(&buf));
            if out.len() > 10_000 {
                break;
            }
        }
        EvtClose(handle);
    }
    out
}

/// Clear one channel. Returns false for channels that cannot be cleared.
pub fn clear_event_log(channel: &str) -> bool {
    let ch = to_wide(channel);
    unsafe { EvtClearLog(0, ch.as_ptr(), std::ptr::null(), 0) != 0 }
}

// ------------------------------------------------------------------- MSI

#[link(name = "msi")]
extern "system" {
    fn MsiEnumProductsW(index: u32, product_code: PWSTR) -> u32;
    fn MsiGetProductInfoW(
        product: PCWSTR,
        property: PCWSTR,
        value: PWSTR,
        size: *mut u32,
    ) -> u32;
}

/// What the MSI inventory found, and whether it is the whole truth.
///
/// Deleting a file from `%SystemRoot%\Installer` because "no product references
/// it" is only safe when the list of products is complete. Windows returns
/// `ERROR_NO_MORE_ITEMS` at the end of a successful enumeration; any other error,
/// or a product whose `LocalPackage` cannot be read, means the list is partial —
/// and a partial list must never be used as a reason to delete.
#[derive(Debug, Clone, Default)]
pub struct MsiInventory {
    /// `LocalPackage` paths, lower-cased and normalised.
    pub packages: Vec<String>,
    /// True when the enumeration finished normally and every product answered.
    pub complete: bool,
    /// Products whose `LocalPackage` could not be read.
    pub unreadable: usize,
}

/// `LocalPackage` paths of every installed MSI product, with a completeness flag.
pub fn msi_inventory() -> MsiInventory {
    const ERROR_NO_MORE_ITEMS: u32 = 259;
    let mut out = MsiInventory::default();
    let prop = to_wide("LocalPackage");
    let mut complete = true;
    unsafe {
        let mut index = 0u32;
        loop {
            let mut code = [0u16; 64];
            let rc = MsiEnumProductsW(index, code.as_mut_ptr());
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc != ERROR_SUCCESS {
                // The enumeration stopped early: we do not know the rest.
                complete = false;
                break;
            }
            index += 1;
            let mut buf = vec![0u16; 1024];
            let mut size = buf.len() as u32;
            let rc = MsiGetProductInfoW(
                code.as_ptr(),
                prop.as_ptr(),
                buf.as_mut_ptr(),
                &mut size,
            );
            if rc == ERROR_MORE_DATA {
                buf = vec![0u16; size as usize + 2];
                let mut size2 = buf.len() as u32;
                if MsiGetProductInfoW(code.as_ptr(), prop.as_ptr(), buf.as_mut_ptr(), &mut size2)
                    != ERROR_SUCCESS
                {
                    out.unreadable += 1;
                    complete = false;
                    continue;
                }
            } else if rc != ERROR_SUCCESS {
                // Some products keep no local package (patches, advertised
                // installs); we cannot tell those apart from a read failure.
                out.unreadable += 1;
                complete = false;
                continue;
            }
            let path = from_wide_buf(&buf);
            if !path.is_empty() {
                out.packages.push(normalize_path(&path));
            }
        }
    }
    out.complete = complete;
    out
}
/// Lower-case, backslash-normalised absolute path for comparisons.
pub fn normalize_path(p: &str) -> String {
    let mut s = p.replace('/', "\\").to_lowercase();
    if let Some(stripped) = s.strip_prefix("\\\\?\\") {
        s = stripped.to_string();
    }
    s
}

/// Entries of a directory whose names match one of the extensions.
pub fn files_with_ext(dir: &std::path::Path, exts: &[&str]) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if exts.iter().any(|e| name.ends_with(e)) {
                if entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                    out.push(entry.path());
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------- processes

/// Run a console tool, capture its output into a temp file, enforce a timeout.
///
/// Output is decoded as UTF-8 with replacement: Windows tools print in the OEM
/// code page, so non-ASCII text may be unreadable, but exit codes and ASCII
/// tokens stay usable. Never blocks longer than `timeout_secs`.
pub fn run_and_capture(
    exe: &Path,
    args: &[&str],
    timeout_secs: u64,
) -> (Option<i32>, String, bool) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    run_and_capture_with(exe, args, timeout_secs, CREATE_NO_WINDOW)
}

/// Same as [`run_and_capture`] but with explicit creation flags.
///
/// Some Windows components refuse to work without a console at all
/// (`Get-AppxPackage` is one of them), so callers may pass
/// `CREATE_NEW_CONSOLE` instead of `CREATE_NO_WINDOW`.
pub fn run_and_capture_with(
    exe: &Path,
    args: &[&str],
    timeout_secs: u64,
    create_flags: u32,
) -> (Option<i32>, String, bool) {
    use std::os::windows::process::CommandExt;
    use std::time::{Duration, Instant};

    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // A fresh file, created exclusively: a name that already existed is not
    // truncated and not reused, so nothing that another process put there is
    // captured instead of the tool's own output.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let (tmp, file) = match create_capture_file(n, nanos) {
        Ok(pair) => pair,
        Err(e) => return (None, e, false),
    };
    let err_file = file.try_clone().ok();

    let mut cmd = std::process::Command::new(exe);
    cmd.args(args).creation_flags(create_flags).stdout(file);
    if let Some(f) = err_file {
        cmd.stderr(f);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return (None, crate::tf!("не удалось запустить: {0}", format!("{:}", e)), false);
        }
    };

    let start = Instant::now();
    let mut timed_out = false;
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if start.elapsed() >= Duration::from_secs(timeout_secs) {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break Some(-1);
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(_) => break None,
        }
    };

    let text = std::fs::read(&tmp)
        .map(|b| decode_console_output(&b))
        .unwrap_or_default();
    let _ = std::fs::remove_file(&tmp);
    (code, text, timed_out)
}

/// Create the output file of a captured command with a name nobody else used.
fn create_capture_file(
    counter: u64,
    nanos: u128,
) -> Result<(std::path::PathBuf, std::fs::File), String> {
    let dir = writable_dir();
    for attempt in 0..8u32 {
        let name = format!(
            "dismpp-{}-{}-{}-{}.out",
            std::process::id(),
            counter,
            nanos,
            attempt
        );
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(crate::tf!("не удалось создать временный файл: {0}", format!("{:}", e))),
        }
    }
    Err(crate::tr!("не удалось создать временный файл: все имена заняты").to_string())
}
/// `CREATE_NEW_CONSOLE` — needed by some Windows components.
pub const CREATE_NEW_CONSOLE_FLAG: u32 = 0x0000_0010;

/// Run a console program, capture everything it prints.
///
/// Used for `dism.exe`: the DISM API is not usable on every machine (a broken
/// servicing stack makes `DismOpenSession` fail while the command line tool still
/// works), and the tool reports its errors as text we want in the log.
pub fn run_capture(program: &str, args: &[String]) -> Result<(i32, String), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| crate::tf!("не удалось запустить {0}: {1}", format!("{:}", program), format!("{:}", e)))?;
    let mut text = decode_console_output(&output.stdout);
    let errors = decode_console_output(&output.stderr);
    if !errors.trim().is_empty() {
        if !text.ends_with('\n') && !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&errors);
    }
    let code = output.status.code().unwrap_or(-1);
    Ok((code, text))
}

/// Run a console program and hand every line to `on_line` while it runs.
///
/// `dism.exe` can spend minutes retrying a broken servicing stack; buffering its
/// output until the end makes the window look frozen. Lines are split on `\r` as
/// well as `\n`, because DISM paints its progress bar with `\r` only.
/// When `cancel` becomes true the child is killed and `Ok(-2)` is returned.
///
/// The pipes are polled with `PeekNamedPipe` instead of being read by helper
/// threads: `dism.exe` starts `dismhost.exe`, which inherits the write end and
/// keeps it open long after DISM itself exits, so a blocking read would never see
/// end-of-file and a cancelled operation would hang in `join`.
pub fn run_stream(
    program: &str,
    args: &[String],
    cancel: &std::sync::atomic::AtomicBool,
    on_line: &mut dyn FnMut(&str),
) -> Result<i32, String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::os::windows::io::AsRawHandle;
    use std::sync::atomic::Ordering;

    #[link(name = "kernel32")]
    extern "system" {
        fn PeekNamedPipe(
            pipe: HANDLE,
            buffer: *mut c_void,
            len: DWORD,
            read: *mut DWORD,
            avail: *mut DWORD,
            left: *mut DWORD,
        ) -> BOOL;
    }

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = std::process::Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| crate::tf!("не удалось запустить {0}: {1}", format!("{:}", program), format!("{:}", e)))?;

    let mut pipes: Vec<std::process::ChildStdout> = Vec::new();
    // Both pipes are `ChildStdout`-shaped when created by `Stdio::piped`, but the
    // standard library names them differently; keep them as boxed readers with a
    // raw handle for peeking.
    let mut sources: Vec<(HANDLE, Box<dyn Read + Send>)> = Vec::new();
    if let Some(out) = child.stdout.take() {
        sources.push((out.as_raw_handle() as HANDLE, Box::new(out)));
    }
    if let Some(err) = child.stderr.take() {
        sources.push((err.as_raw_handle() as HANDLE, Box::new(err)));
    }
    let _ = &mut pipes;

    let mut pending: Vec<u8> = Vec::new();
    let emit = |pending: &mut Vec<u8>, on_line: &mut dyn FnMut(&str)| {
        let mut start = 0usize;
        for (index, byte) in pending.iter().enumerate() {
            if *byte == b'\n' || *byte == b'\r' {
                let piece = &pending[start..index];
                if !piece.is_empty() {
                    on_line(decode_console_output(piece).trim_end());
                }
                start = index + 1;
            }
        }
        if start > 0 {
            pending.drain(..start);
        }
    };

    let mut cancelled = false;
    let mut code: Option<i32> = None;
    let mut idle = 0u32;
    loop {
        let mut got_something = false;
        for (handle, reader) in sources.iter_mut() {
            let mut avail: DWORD = 0;
            let ok = unsafe {
                PeekNamedPipe(
                    *handle,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut avail,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                continue;
            }
            if avail > 0 {
                let mut buf = vec![0u8; avail as usize];
                if let Ok(n) = reader.read(&mut buf) {
                    if n > 0 {
                        pending.extend_from_slice(&buf[..n]);
                        got_something = true;
                    }
                }
            }
        }
        emit(&mut pending, on_line);
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            cancelled = true;
            let _ = child.wait();
            code = Some(-2);
            break;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                code = Some(status.code().unwrap_or(-1));
                // Give the last bytes a chance to arrive, then stop.
                std::thread::sleep(std::time::Duration::from_millis(80));
                for (handle, reader) in sources.iter_mut() {
                    let mut avail: DWORD = 0;
                    let ok = unsafe {
                        PeekNamedPipe(
                            *handle,
                            std::ptr::null_mut(),
                            0,
                            std::ptr::null_mut(),
                            &mut avail,
                            std::ptr::null_mut(),
                        )
                    };
                    if ok != 0 && avail > 0 {
                        let mut buf = vec![0u8; avail as usize];
                        if let Ok(n) = reader.read(&mut buf) {
                            pending.extend_from_slice(&buf[..n]);
                        }
                    }
                }
                emit(&mut pending, on_line);
                break;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        if got_something {
            idle = 0;
        } else {
            idle += 1;
        }
        let _ = idle;
        std::thread::sleep(std::time::Duration::from_millis(70));
    }
    if !pending.is_empty() {
        let text = decode_console_output(&pending);
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            on_line(trimmed);
        }
    }
    if cancelled {
        return Ok(-2);
    }
    Ok(code.unwrap_or(-1))
}

/// Decode the output of a console program: some tools (`pnputil`, for example)
/// write UTF-16LE with a BOM, others print in the OEM code page.
pub fn decode_console_output(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] == 0xfe {
        let mut units = Vec::with_capacity((bytes.len() - 2) / 2);
        let mut i = 2;
        while i + 1 < bytes.len() {
            units.push(u16::from_le_bytes([bytes[i], bytes[i + 1]]));
            i += 2;
        }
        return String::from_utf16_lossy(&units);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    decode_oem_output(bytes)
}

/// Decode bytes with an explicit code page; used for the OEM fallback and by
/// tests that must not depend on the language of the machine.
fn decode_with_code_page(bytes: &[u8], code_page: u32) -> Option<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            flags: u32,
            src: *const u8,
            src_len: i32,
            dst: *mut u16,
            dst_len: i32,
        ) -> i32;
    }
    unsafe {
        let need = MultiByteToWideChar(
            code_page,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            std::ptr::null_mut(),
            0,
        );
        if need <= 0 {
            return None;
        }
        let mut buf = vec![0u16; need as usize];
        let written = MultiByteToWideChar(
            code_page,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            buf.as_mut_ptr(),
            need,
        );
        if written <= 0 {
            return None;
        }
        buf.truncate(written as usize);
        Some(String::from_utf16_lossy(&buf))
    }
}

/// Decode console bytes in the OEM code page of this machine (866 on Russian
/// Windows, 437 or 850 elsewhere).
fn decode_oem_output(bytes: &[u8]) -> String {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetOEMCP() -> u32;
    }
    let oem = unsafe { GetOEMCP() };
    let code_page = if oem == 0 { 1 } else { oem };
    decode_with_code_page(bytes, code_page)
        .unwrap_or_else(|| String::from_utf8_lossy(bytes).to_string())
}

/// Free bytes on the volume that contains `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            dir: PCWSTR,
            available: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> BOOL;
    }
    let w = to_wide(&path.to_string_lossy());
    let mut available: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    unsafe {
        if GetDiskFreeSpaceExW(w.as_ptr(), &mut available, &mut total, &mut total_free) == 0 {
            return None;
        }
    }
    Some(available)
}

/// Human hint for the most common DISM/CBS HRESULTs.
pub fn hresult_hint(code: i32) -> Option<&'static str> {
    let unsigned = code as u32;
    match unsigned {
        0x8004_0154 => Some(crate::tr!("класс не зарегистрирован — служба DISM/CBS недоступна в этой системе")),
        0xC004_0009 => Some(crate::tr!("DISM API не смог запустить служебный процесс (частая причина — путь TEMP на несистемном диске; сам журнал CBS при этом может быть цел)")),
        0x800F_0806 => Some(crate::tr!("есть незавершённые операции, нужна перезагрузка")),
        0x800F_081F => Some(crate::tr!("не найдены исходные файлы компонентов")),
        0x8007_005E => Some(crate::tr!("нужны права администратора")),
        0x8007_0005 => Some(crate::tr!("доступ запрещён — нужны права администратора")),
        0x8007_0032 => Some(crate::tr!("файл занят другим процессом")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_says_where_an_ordinary_user_cannot_write() {
        // Program Files is writable by administrators only: a copy installed
        // there cannot be replaced by someone running as this user.
        let program_files = std::env::var("ProgramFiles").expect("ProgramFiles");
        assert_eq!(
            users_may_change(Path::new(&program_files)),
            Some(false),
            "{program_files}: права должны быть только на чтение"
        );
        assert_eq!(
            users_may_replace_children(Path::new(&program_files)),
            Some(false),
            "{program_files}: записи внутри папки заменять нельзя"
        );
        // The user's own profile is the opposite: anything there can be replaced.
        let profile = std::env::var("USERPROFILE").expect("USERPROFILE");
        assert_eq!(
            users_may_change(Path::new(&profile)),
            Some(true),
            "{profile}: пользователь должен иметь право записи"
        );
        assert_eq!(
            users_may_replace_children(Path::new(&profile)),
            Some(true),
            "{profile}: записи внутри папки пользователь может заменять"
        );
        // A path Windows cannot open is "unknown", never "safe".
        assert_eq!(
            users_may_change(Path::new(r"C:\папка-которой-точно-нет-27f3a1")),
            None
        );
    }

    #[test]
    fn streams_child_output() {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut lines: Vec<String> = Vec::new();
        let mut on_line = |line: &str| lines.push(line.to_string());
        let code = run_stream(
            "cmd.exe",
            &["/c".into(), "echo pervyj & echo vtoroj".into()],
            &cancel,
            &mut on_line,
        )
        .expect("cmd.exe должен запуститься");
        assert_eq!(code, 0);
        let text = lines.join("\n");
        assert!(text.contains("pervyj"), "вывод: {text}");
        assert!(text.contains("vtoroj"), "вывод: {text}");
    }

    #[test]
    fn cancels_a_long_child() {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let started = std::time::Instant::now();
        let mut on_line = |_line: &str| {};
        // ping waits about 9 seconds; cancelling must return far sooner.
        let code = run_stream(
            "cmd.exe",
            &["/c".into(), "ping -n 10 127.0.0.1".into()],
            &cancel,
            &mut on_line,
        )
        .expect("cmd.exe должен запуститься");
        let elapsed = started.elapsed();
        assert_eq!(code, -2, "ожидался код отмены");
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "отмена заняла {elapsed:?}"
        );
    }

    #[test]
    fn reports_missing_program() {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut on_line = |_line: &str| {};
        let result = run_stream("no-such-tool-xyz.exe", &[], &cancel, &mut on_line);
        assert!(result.is_err());
    }

    #[test]
    fn parses_pnputil_blocks_by_content() {
        // English labels (console attached).
        let english = "\
Microsoft PnP Utility

Published Name:     oem37.inf
Original Name:      adafruitcircuitplayground.inf
Provider Name:      Adafruit Industries LLC
Class Name:         Ports (COM & LPT)
Driver Version:     02/25/2016 6.2.2600.0
Signer Name:        Adafruit Industries

Published Name:     oem49.inf
Original Name:      amdgpio2.inf
Provider Name:      Advanced Micro Devices, Inc
Class Name:         System devices
Driver Version:     09/15/2022 2.2.0.130
Signer Name:        Microsoft Windows Hardware Compatibility Publisher
";
        let items = parse_driver_packages(english);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].0, "oem37.inf");
        assert_eq!(items[0].1, "adafruitcircuitplayground.inf");
        assert!(items[0].2.contains("Adafruit"));
        assert!(items[0].3.contains("Ports"));
        assert_eq!(items[1].0, "oem49.inf");
    }

    #[test]
    fn parses_pnputil_blocks_with_foreign_labels() {
        // Localized labels (no console attached): only the values are usable.
        let localized = "\
Служба установки драйверов PnP

Опубликованное имя:     oem12.inf
Исходное имя:      foo.inf
Поставщик:      Some Vendor Ltd
Класс:      Клавиатуры
Версия драйвера:     01.02.2023 1.0.0.5
Подпись:      Some Vendor

Опубликованное имя:     oem13.inf
Исходное имя:      bar.inf
Поставщик:      Other Vendor
Класс:      Мыши
Версия драйвера:     02.03.2024 2.0.0.1
Подпись:      Other Vendor
";
        let items = parse_driver_packages(localized);
        assert_eq!(items.len(), 2, "{items:?}");
        assert_eq!(items[0].0, "oem12.inf");
        assert_eq!(items[0].1, "foo.inf");
        assert_eq!(items[1].0, "oem13.inf");
    }

    #[test]
    fn ignores_text_without_packages() {
        assert!(parse_driver_packages("Microsoft PnP Utility\n\n").is_empty());
        assert!(first_inf("Published Name:     oem1.inf", true).is_some());
        assert!(first_inf("Published Name:     adafruit.inf", true).is_none());
        assert!(first_inf("Original Name:      adafruit.inf", false).is_some());
    }

    #[test]
    fn parses_localized_sizes() {
        assert_eq!(parse_size_unit("0", "байт"), Some(0));
        assert_eq!(parse_size_unit("1,5", "ГБ"), Some(1_610_612_736));
        assert_eq!(parse_size_unit("512", "MB"), Some(512 * 1024 * 1024));
        assert_eq!(parse_size_unit("2", "ТБ"), Some(2 * 1024 * 1024 * 1024 * 1024));
        assert_eq!(parse_size_unit("7", "мусор"), None);
    }

    #[test]
    fn decodes_utf16_and_oem_console_output() {
        // UTF-16LE with BOM, as printed by some native tools.
        let mut utf16 = vec![0xff, 0xfe];
        for unit in "Обновления".encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_console_output(&utf16), "Обновления");
        // Plain UTF-8 stays untouched.
        assert_eq!(decode_console_output("ok".as_bytes()), "ok");
        // OEM code page 866: «Служба» = 91 AB E3 A6 A1 A0. Decoding is
        // checked explicitly with CP866 so the result does not depend on the
        // OEM code page of the machine (437 or 850 on English Windows).
        let oem = [0x91u8, 0xAB, 0xE3, 0xA6, 0xA1, 0xA0];
        assert_eq!(super::decode_with_code_page(&oem, 866).as_deref(), Some("Служба"));
        // The public function still decodes the OEM code page of this machine.
        assert!(!decode_console_output(&oem).is_empty());
    }

    #[test]
    fn hard_link_creation_works() {
        // Next to the test binary: the system temp folder is not writable in
        // every sandbox, while the build directory always is.
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("dismpp-hardlink-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let source = dir.join("source.bin");
        let link = dir.join("link.bin");
        let _ = std::fs::remove_file(&link);
        std::fs::write(&source, b"same bytes").unwrap();
        assert!(create_hard_link(&link, &source), "жёсткая ссылка не создалась");
        assert_eq!(std::fs::read(&link).unwrap(), b"same bytes");
        // Writing through one name must be visible through the other.
        std::fs::write(&link, b"changed").unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), b"changed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn system32() -> std::path::PathBuf {
        std::path::PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
            .join("System32")
    }

    #[test]
    fn run_and_capture_gets_output_and_code() {
        let cmd = system32().join("cmd.exe");
        let (code, text, timed_out) = run_and_capture(&cmd, &["/c", "echo", "hello-dism"], 15);
        assert_eq!(code, Some(0), "output: {text:?}");
        assert!(text.contains("hello-dism"), "output was: {text:?}");
        assert!(!timed_out);
    }

    #[test]
    fn run_and_capture_enforces_timeout() {
        let cmd = system32().join("cmd.exe");
        let (_, _, timed_out) = run_and_capture(&cmd, &["/c", "ping", "-n", "20", "127.0.0.1"], 1);
        assert!(timed_out, "должен сработать таймаут");
    }

    #[test]
    fn hresult_hints_are_known() {
        assert!(hresult_hint(0x80040154u32 as i32).unwrap().contains("DISM"));
        assert!(hresult_hint(0x80070005u32 as i32).unwrap().contains("права"));
        assert!(hresult_hint(0x12345678).is_none());
    }

    #[test]
    fn normalize_path_strips_prefix_and_lowercases() {
        assert_eq!(normalize_path(r"\\?\C:\Windows\Installer\A.msi"), r"c:\windows\installer\a.msi");
        assert_eq!(normalize_path("C:/Temp/X.MSI"), r"c:\temp\x.msi");
    }

    #[test]
    fn fixed_drives_include_system() {
        let drives = fixed_drives();
        assert!(!drives.is_empty(), "должен быть хотя бы один фиксированный диск");
        assert!(drives.iter().all(|d| d.ends_with(":\\")));
    }
}

/// Directory guaranteed to be writable: profile cache, then next to the exe,
/// then the system temp folder. `%TEMP%` alone is not always usable.
pub fn writable_dir() -> std::path::PathBuf {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("LOCALAPPDATA") {
        candidates.push(std::path::PathBuf::from(p).join("DismCleaner").join("cache"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("cache"));
        }
    }
    candidates.push(std::env::temp_dir().join("DismCleaner-cache"));

    for dir in &candidates {
        if std::fs::create_dir_all(dir).is_err() {
            continue;
        }
        let probe = dir.join(".write-test");
        match std::fs::File::create(&probe) {
            Ok(_) => {
                let _ = std::fs::remove_file(&probe);
                return dir.clone();
            }
            Err(_) => continue,
        }
    }
    std::env::temp_dir()
}


// --------------------------------------------------------- registry helpers

/// Names of the immediate subkeys of `key`.
pub fn reg_subkeys(key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(h) = open_key(key, KEY_READ, false) else {
        return out;
    };
    unsafe {
        let mut index = 0u32;
        loop {
            let mut buf = vec![0u16; 512];
            let mut len = 512u32;
            let rc = RegEnumKeyExW(
                h,
                index,
                buf.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if rc != ERROR_SUCCESS {
                break;
            }
            out.push(from_wide_buf(&buf));
            index += 1;
            if out.len() > 20_000 {
                break;
            }
        }
        RegCloseKey(h);
    }
    out
}

/// String value of a registry key, trimmed; `None` when absent.
pub fn reg_string(key: &str, value: &str) -> Option<String> {
    let v = reg_query(key, Some(value))?;
    if v.ty != REG_SZ && v.ty != REG_EXPAND_SZ {
        // Some installers store strings as REG_BINARY; decode anyway.
        let s = reg_value_to_string(&v);
        return Some(s.trim().to_string()).filter(|s| !s.is_empty());
    }
    let s = reg_value_to_string(&v);
    Some(s.trim().to_string()).filter(|s| !s.is_empty())
}

/// DWORD value of a registry key.
pub fn reg_dword(key: &str, value: &str) -> Option<u32> {
    let v = reg_query(key, Some(value))?;
    if v.ty != REG_DWORD || v.data.len() < 4 {
        return None;
    }
    Some(u32::from_le_bytes([v.data[0], v.data[1], v.data[2], v.data[3]]))
}

/// True when the key itself exists (even without the default value).
pub fn reg_has_key(key: &str) -> bool {
    reg_key_exists(key)
}

// ------------------------------------------------------------ window / cursor

/// Native window handle (HWND) as an opaque pointer.
pub type Hwnd = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PointI {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn GetCursorPos(p: *mut PointI) -> i32;
    fn ScreenToClient(hwnd: Hwnd, p: *mut PointI) -> i32;
    fn GetClientRect(hwnd: Hwnd, r: *mut RectI) -> i32;
    fn GetWindowRect(hwnd: Hwnd, r: *mut RectI) -> i32;
    fn SetWindowPos(
        hwnd: Hwnd,
        after: Hwnd,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
}

/// Real cursor position inside the window's client area.
///
/// Returns `None` when the cursor is outside the window. This is read from
/// Windows directly, so it stays correct even when the window backend's cached
/// window offset is stale.
pub fn cursor_in_client(hwnd: Hwnd) -> Option<(f32, f32)> {
    unsafe {
        let mut p = PointI::default();
        if GetCursorPos(&mut p) == 0 {
            return None;
        }
        if ScreenToClient(hwnd, &mut p) == 0 {
            return None;
        }
        let mut r = RectI::default();
        if GetClientRect(hwnd, &mut r) == 0 {
            return None;
        }
        if p.x < 0 || p.y < 0 || p.x >= r.right || p.y >= r.bottom {
            return None;
        }
        Some((p.x as f32, p.y as f32))
    }
}

/// Outer position of the window in screen coordinates.
pub fn window_outer_pos(hwnd: Hwnd) -> Option<(i32, i32)> {
    unsafe {
        let mut r = RectI::default();
        if GetWindowRect(hwnd, &mut r) == 0 {
            return None;
        }
        Some((r.left, r.top))
    }
}

/// Move the window one pixel and back.
///
/// The window backend keeps its own copy of the window position to translate
/// mouse input into window coordinates. When Windows places the window somewhere
/// else during start-up, that copy goes stale and every click lands at the wrong
/// place. A real move makes the backend read the position again.
pub fn resync_window_position(hwnd: Hwnd) -> bool {
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    unsafe {
        let mut r = RectI::default();
        if GetWindowRect(hwnd, &mut r) == 0 {
            return false;
        }
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let null: Hwnd = std::ptr::null_mut();
        SetWindowPos(hwnd, null, r.left + 1, r.top, 0, 0, flags);
        SetWindowPos(hwnd, null, r.left, r.top, 0, 0, flags);
        true
    }
}

// ------------------------------------------------------------- local time

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SystemTimeI {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(out: *mut SystemTimeI);
}

/// Local date and time as `YYYY-MM-DD HH:MM`, used for default preset names.
pub fn local_time_text() -> String {
    let mut t = SystemTimeI::default();
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute
    )
}

// ------------------------------------------------------- volume shadow copies

/// Base64 of a UTF-16LE string, for `powershell -EncodedCommand` (no quoting issues).
pub fn powershell_command(script: &str) -> Vec<u8> {
    // base64 of UTF-16LE
    let mut raw = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        raw.extend_from_slice(&unit.to_le_bytes());
    }
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity((raw.len() + 2) / 3 * 4);
    for chunk in raw.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(n >> 18) as usize & 63]);
        out.push(TABLE[(n >> 12) as usize & 63]);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] } else { b'=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] } else { b'=' });
    }
    out
}

fn parse_size_unit(number: &str, unit: &str) -> Option<u64> {
    let value: f64 = number
        .replace(',', ".")
        .replace('\u{a0}', "")
        .replace(' ', "")
        .parse()
        .ok()?;
    let u = unit.trim().to_lowercase();
    let mult: f64 = if u.starts_with(crate::tr!("байт")) || u == "b" || u.starts_with("byte") {
        // «байт», «bytes», «b»
        1.0
    } else if u.starts_with("kb") || u.starts_with(crate::tr!("кб")) {
        1024.0
    } else if u.starts_with("mb") || u.starts_with(crate::tr!("мб")) {
        1024.0 * 1024.0
    } else if u.starts_with("gb") || u.starts_with(crate::tr!("гб")) {
        1024.0 * 1024.0 * 1024.0
    } else if u.starts_with("tb") || u.starts_with(crate::tr!("тб")) {
        1024.0 * 1024.0 * 1024.0 * 1024.0
    } else if u == "k" || u == crate::tr!("к") {
        1024.0
    } else if u == "m" || u == crate::tr!("м") {
        1024.0 * 1024.0
    } else if u == "g" || u == crate::tr!("г") {
        1024.0 * 1024.0 * 1024.0
    } else if u == "t" || u == crate::tr!("т") {
        1024.0 * 1024.0 * 1024.0 * 1024.0
    } else {
        return None;
    };
    Some((value * mult) as u64)
}

/// Space used by shadow copies (restore points) on all volumes, and how many
/// shadow copies exist.
///
/// The label text of `vssadmin` is English on every localization (only units are
/// translated), so this parses by label and tolerates localized units.
pub fn shadow_copy_usage() -> (u64, u64, Vec<String>) {
    let mut notes = Vec::new();
    let mut used = 0u64;
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let vssadmin = Path::new(&sys).join("System32").join("vssadmin.exe");
    if !vssadmin.exists() {
        notes.push(crate::tr!("vssadmin.exe не найден").to_string());
        return (0, 0, notes);
    }

    let (code, text, timed_out) = run_and_capture(&vssadmin, &["list", "shadowstorage"], 120);
    if timed_out {
        notes.push(crate::tr!("vssadmin list shadowstorage не ответил за 2 минуты").to_string());
    }
    // `vssadmin` returns 2 when the query simply found nothing (System Restore
    // is off); that is not an error worth reporting.
    if code != Some(0) && text.to_lowercase().contains("used shadow copy storage") {
        notes.push(crate::tf!("vssadmin list shadowstorage вернул код {0}", format!("{:}", code.map(|c| c.to_string()).unwrap_or_else(|| "?".into()))));
    }
    for line in text.lines() {
        let lower = line.to_lowercase();
        if !lower.contains("used shadow copy storage") {
            continue;
        }
        // "Used Shadow Copy Storage space: 1,23 ГБ (5%)"
        let rest = match line.split_once(':') {
            Some((_, r)) => r,
            None => continue,
        };
        let mut tokens = rest.split_whitespace();
        if let Some(num) = tokens.next() {
            if let Some(unit) = tokens.next() {
                let unit = unit.trim_matches(|c: char| !c.is_alphabetic() && c != '\u{431}');
                if let Some(bytes) = parse_size_unit(num, unit) {
                    used += bytes;
                }
            }
        }
    }

    // Count of shadow copies: "Shadow Copy ID: {…}" lines.
    let mut count = 0u64;
    let (_, list, timed) = run_and_capture(&vssadmin, &["list", "shadows"], 120);
    if !timed {
        count = list
            .lines()
            .filter(|l| l.to_lowercase().contains("shadow copy id"))
            .count() as u64;
    }
    (used, count, notes)
}

/// Delete every shadow copy (all restore points and previous versions).
pub fn shadow_copy_delete_all() -> (bool, String) {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let vssadmin = Path::new(&sys).join("System32").join("vssadmin.exe");
    let (code, text, timed_out) = run_and_capture(
        &vssadmin,
        &["delete", "shadows", "/all", "/quiet"],
        900,
    );
    if timed_out {
        return (false, crate::tr!("vssadmin не завершился за 15 минут").into());
    }
    match code {
        Some(0) => (true, String::new()),
        other => (
            false,
            crate::tf!("vssadmin delete вернул {0}: {1}", format!("{:}", other.map(|c| c.to_string()).unwrap_or_else(|| "?".into())), format!("{:}", text.lines().next().unwrap_or("").trim())),
        ),
    }
}

/// Create a system restore point. Returns the API status (0 = success).
pub fn create_restore_point(description: &str) -> Result<(), String> {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RestorePointInfo {
        event_type: u32,
        restore_pt_type: u32,
        sequence: i64,
        description: [u16; 256],
    }
    #[repr(C)]
    struct StatMgrStatus {
        sequence: i64,
        status: i32,
    }
    const BEGIN_SYSTEM_CHANGE: u32 = 100;
    const MODIFY_SETTINGS: u32 = 12;

    // Loaded at run time, exactly like the original does: `srclient` has no
    // import library in every SDK configuration.
    type SetRestorePoint =
        unsafe extern "system" fn(*const RestorePointInfo, *mut StatMgrStatus) -> i32;
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
    let dll = to_wide("srclient.dll");
    let module = unsafe { LoadLibraryW(dll.as_ptr()) };
    if module.is_null() {
        return Err(crate::tr!("не удалось загрузить srclient.dll (восстановление системы недоступно)").into());
    }
    let proc = unsafe { GetProcAddress(module, c"SRSetRestorePointW".as_ptr() as *const u8) };
    if proc.is_null() {
        return Err(crate::tr!("в srclient.dll нет SRSetRestorePointW").into());
    }
    let set_restore_point: SetRestorePoint = unsafe { std::mem::transmute(proc) };

    let mut info = RestorePointInfo {
        event_type: BEGIN_SYSTEM_CHANGE,
        restore_pt_type: MODIFY_SETTINGS,
        sequence: 0,
        description: [0; 256],
    };
    for (i, unit) in description.encode_utf16().take(255).enumerate() {
        info.description[i] = unit;
    }
    let mut status = StatMgrStatus {
        sequence: 0,
        status: 0,
    };
    let ok = unsafe { set_restore_point(&info, &mut status) };
    if ok != 0 {
        Ok(())
    } else {
        Err(crate::tf!("SRSetRestorePoint не сработал (код {0}), точка восстановления не создана", format!("{:}", status.status)))
    }
}

// --------------------------------------------------------------- devices/drivers

/// INF names of driver packages that are bound to a device right now.
///
/// Uses the WMI/CIM class `Win32_PnPSignedDriver`: it is available on every
/// supported Windows and does not depend on the Appx module that fails in
/// restricted sessions.
pub fn device_inf_paths() -> Option<Vec<String>> {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let ps = Path::new(&sys)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if !ps.exists() {
        return None;
    }
    let script = "Get-CimInstance Win32_PnPSignedDriver | Select-Object -ExpandProperty InfName -Unique | Where-Object { $_ }";
    let encoded = String::from_utf8(powershell_command(script)).ok()?;
    let (code, text, timed) = run_and_capture(
        &ps,
        &["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded],
        120,
    );
    if timed || code != Some(0) {
        return None;
    }
    let mut out: Vec<String> = text
        .lines()
        .map(|l| l.trim().to_lowercase())
        .filter(|l| !l.is_empty() && l.ends_with(".inf"))
        .collect();
    out.sort();
    out.dedup();
    Some(out)
}

/// Third-party driver packages installed in the driver store, as reported by
/// `pnputil /enum-drivers`. Each item is (published inf, original inf, provider,
/// class, version).
pub fn driver_packages() -> Vec<(String, String, String, String, String)> {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let pnputil = Path::new(&sys).join("System32").join("pnputil.exe");
    if !pnputil.exists() {
        return Vec::new();
    }
    let (code, text, _) = run_and_capture(&pnputil, &["/enum-drivers"], 180);
    if code != Some(0) {
        return Vec::new();
    }
    parse_driver_packages(&text)
}

/// Parse the text of `pnputil /enum-drivers`.
///
/// Fields are recognised by content, not by label: `pnputil` prints the labels
/// in the system language when the process has no console attached, so label
/// matching breaks on a localized Windows.
pub fn parse_driver_packages(text: &str) -> Vec<(String, String, String, String, String)> {
    let mut out = Vec::new();
    let mut block: Vec<String> = Vec::new();

    fn flush(block: &mut Vec<String>, out: &mut Vec<(String, String, String, String, String)>) {
        if block.is_empty() {
            return;
        }
        let published = block
            .iter()
            .find_map(|line| first_inf(line, true))
            .unwrap_or_default();
        if published.is_empty() {
            block.clear();
            return;
        }
        let original = block
            .iter()
            .find_map(|line| first_inf(line, false))
            .unwrap_or_default();
        let mut values: Vec<String> = Vec::new();
        for line in block.iter() {
            if let Some((_, value)) = line.split_once(':') {
                let value = value.trim();
                if !value.is_empty() && !value.to_lowercase().ends_with(".inf") {
                    values.push(value.to_string());
                }
            }
        }
        // Order of the remaining fields: provider, class, version, signer.
        let provider = values.first().cloned().unwrap_or_default();
        let class = values.get(1).cloned().unwrap_or_default();
        let version = values.get(2).cloned().unwrap_or_default();
        out.push((published, original, provider, class, version));
        block.clear();
    }

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut block, &mut out);
        } else {
            block.push(trimmed.to_string());
        }
    }
    flush(&mut block, &mut out);
    out
}

/// Первое имя `*.inf` в строке; при `published` — только `oemNN.inf`.
fn first_inf(line: &str, published: bool) -> Option<String> {
    for token in line.split(|c: char| c == ':' || c.is_whitespace()) {
        let token = token.trim();
        let lower = token.to_lowercase();
        if !lower.ends_with(".inf") || tok_is_label(&lower) {
            continue;
        }
        let is_oem = lower.starts_with("oem")
            && lower[3..lower.len() - 4].chars().all(|c| c.is_ascii_digit())
            && lower.len() > 7;
        if published == is_oem {
            return Some(token.to_string());
        }
    }
    None
}

fn tok_is_label(lower: &str) -> bool {
    // «Name», «Имя» и подобные подписи оканчиваются на «.inf» только случайно.
    !lower.contains('.') || lower.ends_with(".inf") && lower.len() < 5
}

/// Remove one driver package from the driver store.
pub fn driver_delete(published_inf: &str) -> Result<(), String> {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let pnputil = Path::new(&sys).join("System32").join("pnputil.exe");
    let (code, text, timed) = run_and_capture(
        &pnputil,
        &["/delete-driver", published_inf, "/uninstall"],
        600,
    );
    if timed {
        return Err(crate::tr!("pnputil не завершился за 10 минут").into());
    }
    match code {
        Some(0) => Ok(()),
        other => Err(crate::tf!("pnputil вернул {0}: {1}", format!("{:}", other.map(|c| c.to_string()).unwrap_or_else(|| "?".into())), format!("{:}", text.lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim()))),
    }
}

// ------------------------------------------------------------------ hard links

#[link(name = "kernel32")]
extern "system" {
    fn CreateHardLinkW(name: *const u16, existing: *const u16, security: *mut c_void) -> i32;
}

/// Create a hard link `link` that points at the same data as `target`.
pub fn create_hard_link(link: &Path, target: &Path) -> bool {
    let l = to_wide(&link.to_string_lossy());
    let t = to_wide(&target.to_string_lossy());
    unsafe { CreateHardLinkW(l.as_ptr(), t.as_ptr(), std::ptr::null_mut()) != 0 }
}

/// Physical memory: total and available, in bytes.
///
/// `None` when Windows did not answer; callers show "неизвестно" instead of a
/// made-up number.
pub fn memory_status() -> Option<(u64, u64)> {
    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }
    extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> BOOL;
    }
    let mut status = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok == 0 || status.total_phys == 0 {
        None
    } else {
        Some((status.total_phys, status.avail_phys))
    }
}

/// Seconds since Windows started.
pub fn uptime_seconds() -> Option<u64> {
    extern "system" {
        fn GetTickCount64() -> u64;
    }
    let millis = unsafe { GetTickCount64() };
    Some(millis / 1000)
}

#[cfg(test)]
mod runtime_tests {
    use super::*;

    #[test]
    fn windows_reports_real_memory() {
        let (total, available) = memory_status().expect("Windows должна ответить");
        assert!(total > 0, "всего памяти {total}");
        assert!(available <= total, "свободно {available} из {total}");
        // No machine runs Windows on less than 64 MiB.
        assert!(total > 64 * 1024 * 1024, "всего памяти {total}");
    }

    #[test]
    fn uptime_is_a_plausible_number() {
        let seconds = uptime_seconds().expect("время работы");
        // One year is a generous upper bound for an ordinary machine.
        assert!(seconds < 365 * 24 * 60 * 60, "время работы {seconds}");
    }
}

/// Names of all values inside one key (the default value is skipped).
///
/// Used by the startup list: values there are programs, and their names are the
/// only stable identity. `None` when the key does not exist.
pub fn reg_values(key: &str) -> Option<Vec<String>> {
    let h = open_key(key, KEY_READ, false)?;
    unsafe {
        let mut names: Vec<String> = Vec::new();
        let mut index = 0u32;
        loop {
            let mut buf = vec![0u16; 512];
            let mut len = buf.len() as u32;
            let mut ty = 0u32;
            let mut size = 0u32;
            let rc = RegEnumValueW(
                h,
                index,
                buf.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                &mut ty,
                std::ptr::null_mut(),
                &mut size,
            );
            if rc != ERROR_SUCCESS {
                break;
            }
            let name = from_wide_buf(&buf);
            if !name.is_empty() {
                names.push(name);
            }
            index += 1;
        }
        RegCloseKey(h);
        Some(names)
    }
}