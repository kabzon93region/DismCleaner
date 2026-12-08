//! Condition evaluation (`<Applicable>` trees).

use std::path::{Path, PathBuf};

use crate::lang::Lang;
use crate::model::{Cond, Ver};

/// The original plugin whose engines this program implements itself.
const REPLACED_PLUGIN: &str = "ncleaner.dll";

/// Version reported for the replaced plugin: the Dism++ release this build follows.
const REPLACED_PLUGIN_VERSION: Ver = Ver([10, 1, 1002, 2]);

/// Is this path the `NCleaner.dll` plugin that this program replaces?
fn is_replaced_plugin(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.eq_ignore_ascii_case(REPLACED_PLUGIN))
        .unwrap_or(false)
}

/// Everything the conditions need from the operating system.
///
/// Kept as a trait so the logic is unit-testable without touching the machine.
pub trait SysProbe {
    fn os_version(&self) -> Ver;
    fn image_flags(&self) -> u32;
    fn arch(&self) -> u32;
    fn reg_key_exists(&self, key: &str) -> bool;
    /// Returns `(type code, string form)` of a registry value.
    fn reg_value(&self, key: &str, value: Option<&str>) -> Option<(u32, String)>;
    fn file_exists(&self, path: &Path) -> bool;
    fn file_version(&self, path: &Path) -> Option<Ver>;
    fn service_start_type(&self, name: &str) -> Option<u32>;
    /// Expand environment variables and Dism++ tokens (`%0%`, `%System%`, …).
    fn expand(&self, raw: &str) -> PathBuf;
}

/// Real probe backed by the Win32 layer.
pub struct WinProbe {
    pub app_dir: PathBuf,
    pub version: Ver,
    pub arch: u32,
}

impl WinProbe {
    pub fn new(app_dir: PathBuf) -> WinProbe {
        WinProbe {
            app_dir,
            version: crate::winapi::os_version(),
            arch: crate::winapi::arch_code(),
        }
    }
}

impl SysProbe for WinProbe {
    fn os_version(&self) -> Ver {
        self.version
    }

    fn image_flags(&self) -> u32 {
        crate::winapi::image_flags()
    }

    fn arch(&self) -> u32 {
        self.arch
    }

    fn reg_key_exists(&self, key: &str) -> bool {
        crate::winapi::reg_key_exists(key)
    }

    fn reg_value(&self, key: &str, value: Option<&str>) -> Option<(u32, String)> {
        crate::winapi::reg_query(key, value).map(|v| (v.ty, crate::winapi::reg_value_to_string(&v)))
    }

    fn file_exists(&self, path: &Path) -> bool {
        crate::winapi::file_exists(path)
    }

    fn file_version(&self, path: &Path) -> Option<Ver> {
        crate::winapi::file_version(path)
    }

    fn service_start_type(&self, name: &str) -> Option<u32> {
        crate::winapi::service_start_type(name)
    }

    fn expand(&self, raw: &str) -> PathBuf {
        PathBuf::from(crate::paths::expand_env(raw, &self.app_dir))
    }
}

/// Evaluate a condition tree.
pub fn eval(cond: &Cond, probe: &dyn SysProbe) -> bool {
    match cond {
        Cond::True => true,
        Cond::False => false,
        Cond::OsVersion(cmp, ver) => cmp.test(&probe.os_version(), ver),
        Cond::ImageFlags(mask) => probe.image_flags() & *mask != 0,
        Cond::Arch(v) => probe.arch() == *v,
        Cond::RegExist {
            key,
            value,
            ty,
            data,
        } => {
            if value.is_none() {
                return probe.reg_key_exists(key);
            }
            let Some((got_ty, got)) = probe.reg_value(key, value.as_deref()) else {
                return false;
            };
            if let Some(want_ty) = ty {
                if let Some(code) = crate::winapi::reg_type_code(want_ty) {
                    if code != got_ty {
                        return false;
                    }
                }
            }
            match data {
                None => true,
                Some(want) => got.eq_ignore_ascii_case(want.trim()),
            }
        }
        Cond::FileExist(path) => {
            let p = probe.expand(path);
            probe.file_exists(&p)
        }
        Cond::FileVersion { path, cmp, ver } => {
            let p = probe.expand(path);
            match probe.file_version(&p) {
                Some(have) => cmp.test(&have, ver),
                // Some rules require the original `NCleaner.dll` plugin ("version
                // >= 1.0.3.5"). Those engines are built into this program, so a
                // missing plugin file means the requirement is met by the program.
                None if is_replaced_plugin(&p) => cmp.test(&REPLACED_PLUGIN_VERSION, ver),
                None => false,
            }
        }
        Cond::QueryServiceStart { name, ty } => match probe.service_start_type(name) {
            // Without `Type` the condition only asks whether the service exists.
            Some(_) if ty.is_none() => true,
            Some(start) => ty.map(|t| t == start).unwrap_or(true),
            None => false,
        },
        Cond::And(items) => items.iter().all(|c| eval(c, probe)),
        Cond::Or(items) => items.iter().any(|c| eval(c, probe)),
        Cond::Not(inner) => !eval(inner, probe),
        Cond::Unknown(_) => false,
    }
}

/// Debug helper: render a condition as a readable one-liner.
pub fn describe(cond: &Cond) -> String {
    match cond {
        Cond::True => crate::tr!("всегда").into(),
        Cond::False => crate::tr!("никогда").into(),
        Cond::OsVersion(cmp, v) => crate::tf!("ОС {0} {1}", format!("{:}", cmp.as_str()), format!("{:}", v.major_minor())),
        Cond::ImageFlags(m) => crate::tf!("режим образа {0}", format!("{:}", m)),
        Cond::Arch(a) => crate::tf!("архитектура {0}", format!("{:}", a)),
        Cond::RegExist { key, value, data, .. } => match (value, data) {
            (None, _) => crate::tf!("ключ {0}", format!("{:}", key)),
            (Some(v), None) => crate::tf!("значение {0}", format!("{:}", v)),
            (Some(v), Some(d)) => format!("{v} = {d}"),
        },
        Cond::FileExist(p) => crate::tf!("файл {0}", format!("{:}", p)),
        Cond::FileVersion { path, cmp, ver } => {
            crate::tf!("версия {0} {1} {2}", format!("{:}", short(path)), format!("{:}", cmp.as_str()), format!("{:}", ver))
        }
        Cond::QueryServiceStart { name, ty } => match ty {
            None => crate::tf!("служба {0}", format!("{:}", name)),
            Some(t) => crate::tf!("служба {0} = {1}", format!("{:}", name), format!("{:}", t)),
        },
        Cond::And(items) => items.iter().map(describe).collect::<Vec<_>>().join(crate::tr!(" И ")),
        Cond::Or(items) => items.iter().map(describe).collect::<Vec<_>>().join(crate::tr!(" ИЛИ ")),
        Cond::Not(inner) => crate::tf!("НЕ ({0})", format!("{:}", describe(inner))),
        Cond::Unknown(tag) => crate::tf!("неизвестное условие {0}", format!("{:}", tag)),
    }
}

fn short(p: &str) -> &str {
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

/// Test probe with configurable answers.
pub struct MockProbe {
    pub version: Ver,
    pub flags: u32,
    pub arch: u32,
    pub files: Vec<(String, Option<Ver>)>,
    pub reg: Vec<(String, Option<String>, u32, String)>,
    pub services: Vec<(String, u32)>,
    pub lang: Lang,
}

impl Default for MockProbe {
    fn default() -> Self {
        MockProbe {
            version: Ver([10, 0, 19045, 0]),
            flags: 1,
            arch: 9,
            files: Vec::new(),
            reg: Vec::new(),
            services: Vec::new(),
            lang: Lang::empty(),
        }
    }
}

impl SysProbe for MockProbe {
    fn os_version(&self) -> Ver {
        self.version
    }
    fn image_flags(&self) -> u32 {
        self.flags
    }
    fn arch(&self) -> u32 {
        self.arch
    }
    fn reg_key_exists(&self, key: &str) -> bool {
        self.reg.iter().any(|(k, v, _, _)| k.eq_ignore_ascii_case(key) && v.is_none())
            || self.reg.iter().any(|(k, v, _, _)| k.eq_ignore_ascii_case(key) && v.is_some())
    }
    fn reg_value(&self, key: &str, value: Option<&str>) -> Option<(u32, String)> {
        self.reg
            .iter()
            .find(|(k, v, _, _)| {
                k.eq_ignore_ascii_case(key)
                    && match (value, v) {
                        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                        (None, None) => true,
                        _ => false,
                    }
            })
            .map(|(_, _, t, d)| (*t, d.clone()))
    }
    fn file_exists(&self, path: &Path) -> bool {
        let s = path.to_string_lossy().to_lowercase();
        self.files.iter().any(|(f, _)| f.to_lowercase() == s)
    }
    fn file_version(&self, path: &Path) -> Option<Ver> {
        let s = path.to_string_lossy().to_lowercase();
        self.files
            .iter()
            .find(|(f, _)| f.to_lowercase() == s)
            .and_then(|(_, v)| *v)
    }
    fn service_start_type(&self, name: &str) -> Option<u32> {
        self.services
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, t)| *t)
    }
    fn expand(&self, raw: &str) -> PathBuf {
        // Stand-in for the system: substitute the two tokens the engine needs.
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let system_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let mut s = raw.replace("%0%", "C:\\App\\");
        s = s.replace("%SystemRoot%", &system_root);
        s = s.replace("%SystemDrive%", &system_drive);
        PathBuf::from(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Cmp;

    fn probe() -> MockProbe {
        let mut p = MockProbe::default();
        p.files = vec![
            (r"c:\app\config\ncleaner.dll".to_string(), Some(Ver([1, 0, 4, 0]))),
            (r"c:\windows\system32\notepad.exe".to_string(), None),
        ];
        p.reg = vec![
            (
                r"HKEY_CURRENT_USER\SOFTWARE\Microsoft\Windows\CurrentVersion\Search".into(),
                Some("SearchboxTaskbarMode".into()),
                4,
                "0".into(),
            ),
            (r"HKEY_LOCAL_MACHINE\SOFTWARE\7-Zip".into(), None, 0, String::new()),
        ];
        p.services = vec![("PcaSvc".into(), 4), ("DPS".into(), 2)];
        p
    }

    #[test]
    fn os_version_compares() {
        let p = probe();
        assert!(eval(
            &Cond::OsVersion(Cmp::Ge, Ver::parse("10.0")),
            &p
        ));
        assert!(eval(&Cond::OsVersion(Cmp::Lt, Ver::parse("6.1")), &p) == false);
        assert!(eval(&Cond::OsVersion(Cmp::Lt, Ver::parse("10.1")), &p));
    }

    #[test]
    fn image_flags_is_a_mask() {
        let p = probe();
        assert!(eval(&Cond::ImageFlags(1), &p));
        assert!(!eval(&Cond::ImageFlags(40), &p));
    }

    #[test]
    fn arch_matches_exactly() {
        let p = probe();
        assert!(eval(&Cond::Arch(9), &p));
        assert!(!eval(&Cond::Arch(0), &p));
    }

    #[test]
    fn reg_exist_checks_key_value_and_data() {
        let p = probe();
        let key = r"HKEY_CURRENT_USER\SOFTWARE\Microsoft\Windows\CurrentVersion\Search";
        assert!(eval(
            &Cond::RegExist {
                key: key.into(),
                value: None,
                ty: None,
                data: None
            },
            &p
        ));
        assert!(eval(
            &Cond::RegExist {
                key: key.into(),
                value: Some("SearchboxTaskbarMode".into()),
                ty: None,
                data: Some("0".into())
            },
            &p
        ));
        assert!(!eval(
            &Cond::RegExist {
                key: key.into(),
                value: Some("SearchboxTaskbarMode".into()),
                ty: None,
                data: Some("1".into())
            },
            &p
        ));
        assert!(!eval(
            &Cond::RegExist {
                key: r"HKEY_LOCAL_MACHINE\SOFTWARE\Nope".into(),
                value: None,
                ty: None,
                data: None
            },
            &p
        ));
    }

    #[test]
    fn file_exist_and_version() {
        let p = probe();
        assert!(eval(
            &Cond::FileExist(r"C:\Windows\System32\notepad.exe".into()),
            &p
        ));
        assert!(!eval(
            &Cond::FileExist(r"C:\Windows\System32\missing.exe".into()),
            &p
        ));
        assert!(eval(
            &Cond::FileVersion {
                path: r"%0%Config\NCleaner.dll".into(),
                cmp: Cmp::Ge,
                ver: Ver::parse("1.0.3.5")
            },
            &p
        ));
    }

    #[test]
    fn service_conditions() {
        let p = probe();
        assert!(eval(
            &Cond::QueryServiceStart {
                name: "PcaSvc".into(),
                ty: None
            },
            &p
        ));
        assert!(eval(
            &Cond::QueryServiceStart {
                name: "PcaSvc".into(),
                ty: Some(4)
            },
            &p
        ));
        assert!(!eval(
            &Cond::QueryServiceStart {
                name: "PcaSvc".into(),
                ty: Some(2)
            },
            &p
        ));
        assert!(!eval(
            &Cond::QueryServiceStart {
                name: "NopeSvc".into(),
                ty: None
            },
            &p
        ));
    }

    #[test]
    fn boolean_combinators() {
        let p = probe();
        let a = Cond::ImageFlags(1);
        let b = Cond::Arch(0);
        assert!(eval(&Cond::And(vec![a.clone()]), &p));
        assert!(eval(&Cond::Or(vec![a.clone(), b.clone()]), &p));
        assert!(!eval(&Cond::And(vec![a.clone(), b.clone()]), &p));
        assert!(eval(&Cond::Not(Box::new(b)), &p));
    }
}
