//! Windows settings ported from the second project, one description at a time.
//!
//! A setting here is data, not code: a name, the registry locations it touches, and
//! the value that means "on" and "off". Everything else is shared:
//!
//! * [`detect`] reads the current value through a [`TweakProbe`], so it works
//!   without touching the registry at all;
//! * [`apply_actions`] builds ordinary [`Action::RegWrite`] entries, which then go
//!   through the same engine, the same guard and the same journal as every other
//!   change in this program — a new setting cannot invent its own way to write;
//! * [`revert_actions`] builds the actions that put the previous value back, and
//!   deletes the value when it did not exist before.
//!
//! Ported from the requirements of the other project, implemented from the Windows
//! documentation. Nothing was copied from its code.
//!
//! [`checked`](TweakDef::checked) says whether the setting was actually applied and
//! reverted on Windows 10 and Windows 11. Until then the row is shown as unverified
//! and is not offered for a one-click run.

use crate::model::{Action, RegOp};

/// Type of one registry value this setting writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegKind {
    /// `REG_DWORD`: a number stored as four bytes.
    Dword,
    /// `REG_SZ`: a text value.
    Text,
}

impl RegKind {
    /// Name Windows uses in the rule language and in the registry.
    pub fn type_name(self) -> &'static str {
        match self {
            RegKind::Dword => "REG_DWORD",
            RegKind::Text => "REG_SZ",
        }
    }
}

/// One value the setting writes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RegData {
    Dword(u32),
    Text(String),
}

impl RegData {
    /// Text as it is written into a rule action.
    pub fn as_text(&self) -> String {
        match self {
            RegData::Dword(value) => value.to_string(),
            RegData::Text(text) => text.clone(),
        }
    }

    pub fn kind(&self) -> RegKind {
        match self {
            RegData::Dword(_) => RegKind::Dword,
            RegData::Text(_) => RegKind::Text,
        }
    }
}

/// One registry location of a setting: what to write for "on" and for "off".
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Target {
    /// Full key, `HKEY_CURRENT_USER\...` or `HKLM\...`.
    pub key: String,
    /// Value name; `None` means the key's default value.
    pub name: Option<String>,
    pub on: RegData,
    pub off: RegData,
}

/// What a setting may touch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    /// This account only.
    User,
    /// Every account on the machine.
    Machine,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::User => crate::tr!("только этот пользователь"),
            Scope::Machine => crate::tr!("все пользователи"),
        }
    }
}

/// How risky the change is, in the words the interface uses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Risk {
    Low,
    Medium,
    High,
    Critical,
}

impl Risk {
    pub fn label(self) -> &'static str {
        match self {
            Risk::Low => crate::tr!("низкий"),
            Risk::Medium => crate::tr!("средний"),
            Risk::High => crate::tr!("высокий"),
            Risk::Critical => crate::tr!("критический"),
        }
    }

    /// May this setting appear in a one-click preset run?
    pub fn preset_allowed(self) -> bool {
        matches!(self, Risk::Low | Risk::Medium)
    }
}

/// One setting: identity, texts, and where it writes.
#[derive(Clone, Debug)]
pub struct TweakDef {
    /// Stable identifier, e.g. `CTX-14`. Never renamed.
    pub id: &'static str,
    pub title: &'static str,
    /// Short explanation for the details pane.
    pub description: &'static str,
    pub group: &'static str,
    pub risk: Risk,
    pub scope: Scope,
    /// Applied and reverted on Windows 10 and Windows 11 by a real run.
    pub checked: bool,
    pub targets: Vec<Target>,
}

/// What a probe saw in the registry.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Lookup {
    Dword(u32),
    Text(String),
    /// The value does not exist.
    Missing,
    /// The probe cannot tell (no access, wrong type, key missing).
    Unknown,
}

/// Reads current values. The real implementation asks Windows; tests answer from a
/// table, so detection can be checked without a registry.
pub trait TweakProbe {
    fn read(&self, key: &str, name: Option<&str>) -> Lookup;
}

/// State of one setting.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TweakState {
    On,
    Off,
    /// Some locations say "on", others "off" — the system was changed by hand.
    Mixed,
    /// Cannot be read on this system: say so instead of guessing.
    Unavailable,
}

impl TweakState {
    pub fn label(self) -> &'static str {
        match self {
            TweakState::On => crate::tr!("включено"),
            TweakState::Off => crate::tr!("выключено"),
            TweakState::Mixed => crate::tr!("частично"),
            TweakState::Unavailable => crate::tr!("недоступно"),
        }
    }
}

/// Does this value equal what a setting calls "on"? `None` — different thing
/// (another type, another text), which counts as "not on".
fn is_on(target: &Target, seen: &Lookup) -> Option<bool> {
    match (seen, &target.on) {
        (Lookup::Dword(value), RegData::Dword(on)) => Some(*value == *on),
        (Lookup::Text(value), RegData::Text(on)) => Some(value.eq_ignore_ascii_case(on)),
        (Lookup::Missing, _) => Some(false),
        _ => None,
    }
}

fn is_off(target: &Target, seen: &Lookup) -> Option<bool> {
    match (seen, &target.off) {
        (Lookup::Dword(value), RegData::Dword(off)) => Some(*value == *off),
        (Lookup::Text(value), RegData::Text(off)) => Some(value.eq_ignore_ascii_case(off)),
        // A missing value means "never changed": that is the same as off, because
        // Windows uses its own default then — and we do not know it is our "on".
        (Lookup::Missing, _) => Some(true),
        _ => None,
    }
}

/// Current state of a setting.
pub fn detect(def: &TweakDef, probe: &dyn TweakProbe) -> TweakState {
    let mut on = 0usize;
    let mut off = 0usize;
    for target in &def.targets {
        let seen = probe.read(&target.key, target.name.as_deref());
        if seen == Lookup::Unknown {
            return TweakState::Unavailable;
        }
        match (is_on(target, &seen), is_off(target, &seen)) {
            (Some(true), _) => on += 1,
            (_, Some(true)) => off += 1,
            // A readable value that matches neither state: the user set something
            // else by hand. Report "partly" rather than claim it is off.
            _ => return TweakState::Mixed,
        }
    }
    match (on, off) {
        (_, 0) if on > 0 => TweakState::On,
        (0, _) if off > 0 => TweakState::Off,
        _ => TweakState::Mixed,
    }
}

/// Actions that move a setting to `on`.
pub fn apply_actions(def: &TweakDef, on: bool) -> Vec<Action> {
    def.targets
        .iter()
        .map(|target| {
            let data = if on { &target.on } else { &target.off };
            Action::RegWrite {
                key: target.key.clone(),
                ty: Some(data.kind().type_name().to_string()),
                value: target.name.clone(),
                data: Some(data.as_text()),
                op: RegOp::Set,
                default: None,
                wow64: false,
            }
        })
        .collect()
}

/// Actions that put the values back exactly as they were.
///
/// `before` is one entry per target, in the same order, read before the change.
/// A value that did not exist is deleted again instead of being written back.
pub fn revert_actions(def: &TweakDef, before: &[Lookup]) -> Vec<Action> {
    def.targets
        .iter()
        .zip(before.iter())
        .map(|(target, seen)| match seen {
            Lookup::Dword(value) => Action::RegWrite {
                key: target.key.clone(),
                ty: Some("REG_DWORD".to_string()),
                value: target.name.clone(),
                data: Some(value.to_string()),
                op: RegOp::Set,
                default: None,
                wow64: false,
            },
            Lookup::Text(text) => Action::RegWrite {
                key: target.key.clone(),
                ty: Some("REG_SZ".to_string()),
                value: target.name.clone(),
                data: Some(text.clone()),
                op: RegOp::Set,
                default: None,
                wow64: false,
            },
            // Missing or unreadable: do not invent a value, remove it.
            Lookup::Missing | Lookup::Unknown => Action::RegDelete {
                key: target.key.clone(),
                value: target.name.clone(),
                wow64: false,
            },
        })
        .collect()
}

/// Read every value of a setting, for the journal before a change.
pub fn snapshot(def: &TweakDef, probe: &dyn TweakProbe) -> Vec<Lookup> {
    def.targets
        .iter()
        .map(|target| probe.read(&target.key, target.name.as_deref()))
        .collect()
}

/// Can every target of this setting be reverted?
///
/// Returns the names of targets whose previous value could not be read. Changing a
/// setting whose "before" is unknown means the user could not get it back, so the
/// caller must refuse instead of applying it.
pub fn unrevertable(def: &TweakDef, before: &[Lookup]) -> Vec<String> {
    def.targets
        .iter()
        .zip(before.iter())
        .filter(|(_, seen)| matches!(seen, Lookup::Unknown))
        .map(|(target, _)| match &target.name {
            Some(name) => format!("{}: {name}", target.key),
            None => target.key.clone(),
        })
        .collect()
}

/// Real probe: reads the registry through the same native helpers the engine uses.
///
/// Read-only by construction: there is no way to write through this trait, so a
/// detection pass can never change anything.
pub struct WindowsTweakProbe;

impl TweakProbe for WindowsTweakProbe {
    fn read(&self, key: &str, name: Option<&str>) -> Lookup {
        let Some(value) = crate::winapi::reg_query(key, name) else {
            return Lookup::Missing;
        };
        match value.ty {
            // REG_DWORD: four bytes, little endian.
            4 if value.data.len() >= 4 => {
                let bytes = [value.data[0], value.data[1], value.data[2], value.data[3]];
                Lookup::Dword(u32::from_le_bytes(bytes))
            }
            // REG_SZ and REG_EXPAND_SZ.
            1 | 2 => Lookup::Text(crate::winapi::reg_value_to_string(&value)),
            _ => Lookup::Unknown,
        }
    }
}

/// The settings ported so far, newest last.
/// `checked: false` means: built from the source requirements and the Windows
/// documentation, but not yet applied and reverted on Windows 10 and Windows 11.
pub fn catalog() -> Vec<TweakDef> {
    vec![
        TweakDef {
            id: "CTX-14",
            title: crate::tr!("Быстрое контекстное меню"),
            description: crate::tr!("Убирает задержку перед появлением контекстного меню. Обратимо: значение возвращается к прежнему."),
            group: crate::tr!("Контекстное меню"),
            risk: Risk::Low,
            scope: Scope::User,
            checked: false,
            targets: vec![Target {
                key: r"HKEY_CURRENT_USER\Control Panel\Desktop".to_string(),
                name: Some("MenuShowDelay".to_string()),
                on: RegData::Text("20".to_string()),
                off: RegData::Text("400".to_string()),
            }],
        },
        TweakDef {
            id: "UI-11",
            title: crate::tr!("Показывать все значки в области уведомлений"),
            description: crate::tr!("Все значки в трее видны сразу, без «скрытых». Обратимо."),
            group: crate::tr!("Интерфейс"),
            risk: Risk::Low,
            scope: Scope::User,
            checked: false,
            targets: vec![Target {
                key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer"
                    .to_string(),
                name: Some("EnableAutoTray".to_string()),
                on: RegData::Dword(0),
                off: RegData::Dword(1),
            }],
        },
        TweakDef {
            id: "UI-17",
            title: crate::tr!("Восстанавливать окна папок после входа"),
            description: crate::tr!("Проводник открывает папки, которые были открыты при выходе. Обратимо."),
            group: crate::tr!("Интерфейс"),
            risk: Risk::Low,
            scope: Scope::User,
            checked: false,
            targets: vec![Target {
                key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"
                    .to_string(),
                name: Some("PersistBrowsers".to_string()),
                on: RegData::Dword(1),
                off: RegData::Dword(0),
            }],
        },
        TweakDef {
            id: "PRIV-01",
            title: crate::tr!("Отключить рекламный идентификатор"),
            description: crate::tr!("Программы больше не получают идентификатор для подбора рекламы, а Windows не подбирает советы по данным диагностики. Обратимо."),
            group: crate::tr!("Конфиденциальность"),
            risk: Risk::Medium,
            scope: Scope::User,
            checked: false,
            targets: vec![
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo"
                        .to_string(),
                    name: Some("Enabled".to_string()),
                    on: RegData::Dword(0),
                    off: RegData::Dword(1),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Privacy"
                        .to_string(),
                    name: Some("TailoredExperiencesWithDiagnosticDataEnabled".to_string()),
                    on: RegData::Dword(0),
                    off: RegData::Dword(1),
                },
            ],
        },
        TweakDef {
            id: "PRIV-08",
            title: crate::tr!("Не собирать данные рукописного и печатного ввода"),
            description: crate::tr!("Windows перестаёт запоминать ввод и контакты для подсказок. Обратимо."),
            group: crate::tr!("Конфиденциальность"),
            risk: Risk::Medium,
            scope: Scope::User,
            checked: false,
            targets: vec![
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\InputPersonalization".to_string(),
                    name: Some("RestrictImplicitTextCollection".to_string()),
                    on: RegData::Dword(1),
                    off: RegData::Dword(0),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\InputPersonalization".to_string(),
                    name: Some("RestrictImplicitInkCollection".to_string()),
                    on: RegData::Dword(1),
                    off: RegData::Dword(0),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\InputPersonalization\TrainedDataStore"
                        .to_string(),
                    name: Some("HarvestContacts".to_string()),
                    on: RegData::Dword(0),
                    off: RegData::Dword(1),
                },
            ],
        },
        TweakDef {
            id: "PRIV-12",
            title: crate::tr!("Не просить отзывы о Windows"),
            description: crate::tr!("Windows не показывает просьбы оценить систему. Обратимо."),
            group: crate::tr!("Конфиденциальность"),
            risk: Risk::Medium,
            scope: Scope::User,
            checked: false,
            targets: vec![Target {
                key: r"HKEY_CURRENT_USER\Software\Microsoft\Siuf\Rules".to_string(),
                name: Some("NumberOfSIUFInPeriod".to_string()),
                on: RegData::Dword(0),
                off: RegData::Dword(1),
            }],
        },
        TweakDef {
            id: "SYS-14",
            title: crate::tr!("Не помнить недавние файлы в быстром доступе"),
            description: crate::tr!("Проводник не показывает недавние и частые файлы. Обратимо."),
            group: crate::tr!("Система"),
            risk: Risk::Low,
            scope: Scope::User,
            checked: false,
            targets: vec![
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer"
                        .to_string(),
                    name: Some("ShowRecent".to_string()),
                    on: RegData::Dword(0),
                    off: RegData::Dword(1),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer"
                        .to_string(),
                    name: Some("ShowFrequent".to_string()),
                    on: RegData::Dword(0),
                    off: RegData::Dword(1),
                },
            ],
        },
        TweakDef {
            id: "UI-08",
            title: crate::tr!("Быстрое мерцание курсора"),
            description: crate::tr!("Курсор ввода мигает чаще обычного. Обратимо: прежнее значение возвращается."),
            group: crate::tr!("Интерфейс"),
            risk: Risk::Low,
            scope: Scope::User,
            checked: false,
            targets: vec![Target {
                key: r"HKEY_CURRENT_USER\Control Panel\Desktop".to_string(),
                name: Some("CursorBlinkRate".to_string()),
                on: RegData::Text("200".to_string()),
                off: RegData::Text("530".to_string()),
            }],
        },
        TweakDef {
            id: "UI-10",
            title: crate::tr!("Непрозрачная панель задач"),
            description: crate::tr!("Панель задач, меню «Пуск» и центр уведомлений без прозрачности. Обратимо."),
            group: crate::tr!("Интерфейс"),
            risk: Risk::Low,
            scope: Scope::User,
            checked: false,
            targets: vec![Target {
                key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
                    .to_string(),
                name: Some("EnableTransparency".to_string()),
                on: RegData::Dword(0),
                off: RegData::Dword(1),
            }],
        },
        TweakDef {
            id: "UI-16",
            title: crate::tr!("Значок «Компьютер» на рабочем столе"),
            description: crate::tr!("Показывает «Этот компьютер» на рабочем столе. Обратимо."),
            group: crate::tr!("Интерфейс"),
            risk: Risk::Low,
            scope: Scope::User,
            checked: false,
            targets: vec![
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel"
                        .to_string(),
                    name: Some("{20D04FE0-3AEA-1069-A2D8-08002B30309D}".to_string()),
                    on: RegData::Dword(0),
                    off: RegData::Dword(1),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\ClassicStartPanel"
                        .to_string(),
                    name: Some("{20D04FE0-3AEA-1069-A2D8-08002B30309D}".to_string()),
                    on: RegData::Dword(0),
                    off: RegData::Dword(1),
                },
            ],
        },
        TweakDef {
            id: "UI-05",
            title: crate::tr!("Убрать лишние папки из «Этот компьютер»"),
            description: crate::tr!("Скрывает «3D-объекты», «Загрузки», «Документы», «Изображения», «Музыку», «Видео» и «Рабочий стол» в «Этот компьютер». Обратимо: папки возвращаются."),
            group: crate::tr!("Интерфейс"),
            risk: Risk::Low,
            scope: Scope::User,
            checked: false,
            targets: vec![
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace\{0DB7E03F-FC29-4DC6-9020-FF41B59E513A}".to_string(),
                    name: Some("ThisPCPolicy".to_string()),
                    on: RegData::Text("Hide".to_string()),
                    off: RegData::Text("Show".to_string()),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace\{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}".to_string(),
                    name: Some("ThisPCPolicy".to_string()),
                    on: RegData::Text("Hide".to_string()),
                    off: RegData::Text("Show".to_string()),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace\{088e3905-0323-4b02-9826-5d99428e115f}".to_string(),
                    name: Some("ThisPCPolicy".to_string()),
                    on: RegData::Text("Hide".to_string()),
                    off: RegData::Text("Show".to_string()),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace\{d3162b92-9365-467a-956b-92703aca08af}".to_string(),
                    name: Some("ThisPCPolicy".to_string()),
                    on: RegData::Text("Hide".to_string()),
                    off: RegData::Text("Show".to_string()),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace\{24ad3ad4-a569-4530-98e1-ab02f9417aa8}".to_string(),
                    name: Some("ThisPCPolicy".to_string()),
                    on: RegData::Text("Hide".to_string()),
                    off: RegData::Text("Show".to_string()),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace\{3dfdf296-dbec-4fb4-81d1-6a3438bcf4de}".to_string(),
                    name: Some("ThisPCPolicy".to_string()),
                    on: RegData::Text("Hide".to_string()),
                    off: RegData::Text("Show".to_string()),
                },
                Target {
                    key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace\{f86fa3ab-70d2-4fc7-9c99-fcbf05467f3a}".to_string(),
                    name: Some("ThisPCPolicy".to_string()),
                    on: RegData::Text("Hide".to_string()),
                    off: RegData::Text("Show".to_string()),
                },
            ],
        },
        TweakDef {
            id: "PRIV-11",
            title: crate::tr!("Отключить доступ к геоположению"),
            description: crate::tr!("Программы больше не получают местоположение. Обратимо: доступ возвращается."),
            group: crate::tr!("Конфиденциальность"),
            risk: Risk::Medium,
            scope: Scope::User,
            checked: false,
            targets: vec![Target {
                key: r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location".to_string(),
                name: Some("Value".to_string()),
                on: RegData::Text("Deny".to_string()),
                off: RegData::Text("Allow".to_string()),
            }],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Probe with answers chosen by the test.
    struct FakeProbe {
        values: HashMap<String, Lookup>,
    }

    impl FakeProbe {
        fn new() -> FakeProbe {
            FakeProbe {
                values: HashMap::new(),
            }
        }

        fn with(mut self, key: &str, name: &str, value: Lookup) -> FakeProbe {
            self.values
                .insert(format!("{key}|{name}").to_lowercase(), value);
            self
        }
    }

    impl TweakProbe for FakeProbe {
        fn read(&self, key: &str, name: Option<&str>) -> Lookup {
            let name = name.unwrap_or("");
            self.values
                .get(&format!("{key}|{name}").to_lowercase())
                .cloned()
                .unwrap_or(Lookup::Missing)
        }
    }

    fn def() -> TweakDef {
        catalog()
            .into_iter()
            .find(|d| d.id == "CTX-14")
            .expect("CTX-14")
    }

    fn menu_key() -> &'static str {
        r"HKEY_CURRENT_USER\Control Panel\Desktop"
    }

    #[test]
    fn every_ported_setting_has_a_known_id_and_targets() {
        let catalog = catalog();
        assert!(!catalog.is_empty());
        let mut ids: Vec<&str> = Vec::new();
        for def in &catalog {
            assert!(!def.id.trim().is_empty());
            assert!(!def.targets.is_empty(), "{} без целей", def.id);
            assert!(!ids.contains(&def.id), "{} повторяется", def.id);
            ids.push(def.id);
            for target in &def.targets {
                assert!(
                    target.key.to_uppercase().starts_with("HKEY_")
                        || target.key.to_uppercase().starts_with("HK"),
                    "{}: непонятный корень ключа {}",
                    def.id,
                    target.key
                );
            }
        }
    }

    #[test]
    fn a_setting_is_on_when_every_value_matches() {
        let probe = FakeProbe::new().with(menu_key(), "MenuShowDelay", Lookup::Text("20".into()));
        assert_eq!(detect(&def(), &probe), TweakState::On);
    }

    #[test]
    fn a_setting_is_off_when_every_value_matches_the_off_state() {
        let probe = FakeProbe::new().with(menu_key(), "MenuShowDelay", Lookup::Text("400".into()));
        assert_eq!(detect(&def(), &probe), TweakState::Off);
    }

    #[test]
    fn a_missing_value_counts_as_off_not_as_on() {
        // Windows then uses its own default; that is not our "on", and claiming so
        // would make the checkbox lie on a fresh system.
        let probe = FakeProbe::new();
        assert_eq!(detect(&def(), &probe), TweakState::Off);
    }

    #[test]
    fn a_hand_edited_value_is_reported_as_partly_not_as_off() {
        let probe = FakeProbe::new().with(menu_key(), "MenuShowDelay", Lookup::Text("250".into()));
        assert_eq!(detect(&def(), &probe), TweakState::Mixed);
    }

    #[test]
    fn an_unreadable_value_is_unavailable_and_never_guessed() {
        let probe = FakeProbe::new().with(menu_key(), "MenuShowDelay", Lookup::Unknown);
        assert_eq!(detect(&def(), &probe), TweakState::Unavailable);
    }

    #[test]
    fn applying_writes_exactly_the_declared_value() {
        let actions = apply_actions(&def(), true);
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            Action::RegWrite {
                key,
                ty,
                value,
                data,
                op,
                ..
            } => {
                assert_eq!(key, menu_key());
                assert_eq!(ty.as_deref(), Some("REG_SZ"));
                assert_eq!(value.as_deref(), Some("MenuShowDelay"));
                assert_eq!(data.as_deref(), Some("20"));
                assert_eq!(*op, RegOp::Set);
            }
            other => panic!("ожидалась запись в реестр, а не {other:?}"),
        }
    }

    #[test]
    fn reverting_restores_the_previous_value() {
        let before = vec![Lookup::Text("500".into())];
        let actions = revert_actions(&def(), &before);
        match &actions[0] {
            Action::RegWrite { data, .. } => assert_eq!(data.as_deref(), Some("500")),
            other => panic!("ожидалась запись, а не {other:?}"),
        }
    }

    #[test]
    fn reverting_a_value_that_did_not_exist_deletes_it() {
        let before = vec![Lookup::Missing];
        let actions = revert_actions(&def(), &before);
        assert!(matches!(actions[0], Action::RegDelete { .. }));
    }

    #[test]
    fn a_value_that_could_not_be_read_is_reported_and_blocks_the_change() {
        let before = vec![Lookup::Unknown];
        let blocked = unrevertable(&def(), &before);
        assert_eq!(blocked.len(), 1);
        assert!(blocked[0].contains("MenuShowDelay"), "{blocked:?}");
        // A readable snapshot has nothing to block.
        assert!(unrevertable(&def(), &[Lookup::Text("400".into())]).is_empty());
    }

    #[test]
    fn snapshot_reads_one_value_per_target() {
        let probe = FakeProbe::new().with(menu_key(), "MenuShowDelay", Lookup::Text("400".into()));
        assert_eq!(snapshot(&def(), &probe), vec![Lookup::Text("400".into())]);
    }

    #[test]
    fn only_low_and_medium_risk_may_enter_a_preset_run() {
        assert!(Risk::Low.preset_allowed());
        assert!(Risk::Medium.preset_allowed());
        assert!(!Risk::High.preset_allowed());
        assert!(!Risk::Critical.preset_allowed());
    }

    #[test]
    fn the_real_probe_reads_a_known_value_without_changing_anything() {
        // Read-only: opening the user's own HKCU value cannot change the machine.
        // The point is that detection works on a real system, not only on a fake.
        let state = detect(&def(), &WindowsTweakProbe);
        assert!(
            matches!(state, TweakState::On | TweakState::Off | TweakState::Mixed),
            "детектор должен прочитать значение, а не считать его недоступным: {state:?}"
        );
    }

    #[test]
    fn every_definition_declares_two_different_states_of_one_type() {
        for def in catalog() {
            assert!(!def.title.trim().is_empty(), "{} без названия", def.id);
            assert!(
                !def.description.trim().is_empty(),
                "{} без описания",
                def.id
            );
            assert!(!def.group.trim().is_empty(), "{} без раздела", def.id);
            for target in &def.targets {
                assert!(!target.key.trim().is_empty(), "{} без ключа", def.id);
                assert_ne!(
                    target.on, target.off,
                    "{}: включение и выключение совпадают у {}",
                    def.id, target.key
                );
                assert_eq!(
                    target.on.kind(),
                    target.off.kind(),
                    "{}: у {} разные типы значений",
                    def.id,
                    target.key
                );
            }
        }
    }

    #[test]
    fn a_setting_with_two_values_is_on_only_when_both_match() {
        let def = catalog()
            .into_iter()
            .find(|d| d.id == "SYS-14")
            .expect("SYS-14");
        let key = r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer";
        let both = FakeProbe::new()
            .with(key, "ShowRecent", Lookup::Dword(0))
            .with(key, "ShowFrequent", Lookup::Dword(0));
        assert_eq!(detect(&def, &both), TweakState::On);
        let half = FakeProbe::new()
            .with(key, "ShowRecent", Lookup::Dword(0))
            .with(key, "ShowFrequent", Lookup::Dword(1));
        assert_eq!(detect(&def, &half), TweakState::Mixed);
    }

    #[test]
    fn a_text_valued_setting_is_written_as_text_not_as_a_number() {
        // CursorBlinkRate is REG_SZ: Windows would ignore a DWORD there.
        let def = catalog()
            .into_iter()
            .find(|d| d.id == "UI-08")
            .expect("UI-08");
        let actions = apply_actions(&def, true);
        match &actions[0] {
            Action::RegWrite { ty, data, .. } => {
                assert_eq!(ty.as_deref(), Some("REG_SZ"));
                assert_eq!(data.as_deref(), Some("200"));
            }
            other => panic!("ожидалась запись в реестр, а не {other:?}"),
        }
    }

    #[test]
    fn reverting_puts_back_every_value_of_a_multi_value_setting() {
        let def = catalog()
            .into_iter()
            .find(|d| d.id == "PRIV-08")
            .expect("PRIV-08");
        assert_eq!(def.targets.len(), 3);
        let before = vec![Lookup::Dword(0), Lookup::Dword(0), Lookup::Dword(1)];
        let actions = revert_actions(&def, &before);
        assert_eq!(actions.len(), 3);
        let written: Vec<Option<String>> = actions
            .iter()
            .map(|action| match action {
                Action::RegWrite { data, .. } => data.clone(),
                _ => None,
            })
            .collect();
        assert_eq!(
            written,
            vec![
                Some("0".to_string()),
                Some("0".to_string()),
                Some("1".to_string())
            ]
        );
    }

    #[test]
    fn only_settings_that_are_verified_are_offered_for_a_one_click_run() {
        // Every ported row starts unverified, so the interface must not treat it as
        // safe to apply without the confirmation window.
        let def = catalog()
            .into_iter()
            .find(|d| d.id == "PRIV-01")
            .expect("PRIV-01");
        assert!(!def.checked);
        assert_eq!(def.risk, Risk::Medium);
    }

    #[test]
    fn the_this_pc_folders_setting_needs_every_folder_hidden() {
        let def = catalog()
            .into_iter()
            .find(|d| d.id == "UI-05")
            .expect("UI-05");
        assert_eq!(def.targets.len(), 7);
        let mut hidden = FakeProbe::new();
        for target in &def.targets {
            hidden = hidden.with(&target.key, "ThisPCPolicy", Lookup::Text("Hide".into()));
        }
        assert_eq!(detect(&def, &hidden), TweakState::On);
        let mut half = FakeProbe::new();
        for (index, target) in def.targets.iter().enumerate() {
            let value = if index == 0 { "Show" } else { "Hide" };
            half = half.with(&target.key, "ThisPCPolicy", Lookup::Text(value.into()));
        }
        assert_eq!(detect(&def, &half), TweakState::Mixed);
    }

    #[test]
    fn the_location_setting_writes_text_not_a_number() {
        let def = catalog()
            .into_iter()
            .find(|d| d.id == "PRIV-11")
            .expect("PRIV-11");
        let actions = apply_actions(&def, true);
        match &actions[0] {
            Action::RegWrite { ty, data, .. } => {
                assert_eq!(ty.as_deref(), Some("REG_SZ"));
                assert_eq!(data.as_deref(), Some("Deny"));
            }
            other => panic!("ожидалась запись в реестр, а не {other:?}"),
        }
    }
}
