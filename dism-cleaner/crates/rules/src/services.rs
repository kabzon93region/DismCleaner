//! Windows services with a start type that can be put back.
//!
//! Only a short, curated list is here: services whose start type a person may
//! reasonably change for themselves, taken from the compatibility matrix as
//! medium-risk rows. Critical rows (security centre, Defender, Windows Update) are
//! deliberately absent — disabling them is not a "tweak", and a program that
//! offers it in one click is worse than one that does not.
//!
//! A row is data: a stable identifier, the short service name Windows uses, and
//! the description. The start type is read through [`ServiceProbe`] and written
//! through the same native helper the rest of the program uses; nothing here
//! stops or starts a process, and nothing is changed on import or load.
//!
//! The previous start type is read right before a change and kept in the caller's
//! journal, so «вернуть как было» puts back exactly what was there — including
//! `automatic`, `manual` or a type this program does not recognise.

/// Start type as Windows stores it in `dwStartType`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartMode {
    Boot,
    System,
    Automatic,
    Manual,
    Disabled,
    /// A number Windows returned that this version does not know.
    Unknown(u32),
}

impl StartMode {
    pub fn from_code(code: u32) -> StartMode {
        match code {
            0 => StartMode::Boot,
            1 => StartMode::System,
            2 => StartMode::Automatic,
            3 => StartMode::Manual,
            4 => StartMode::Disabled,
            other => StartMode::Unknown(other),
        }
    }

    pub fn code(self) -> u32 {
        match self {
            StartMode::Boot => 0,
            StartMode::System => 1,
            StartMode::Automatic => 2,
            StartMode::Manual => 3,
            StartMode::Disabled => 4,
            StartMode::Unknown(code) => code,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            StartMode::Boot => crate::tr!("загрузка"),
            StartMode::System => crate::tr!("система"),
            StartMode::Automatic => crate::tr!("автоматически"),
            StartMode::Manual => crate::tr!("вручную"),
            StartMode::Disabled => crate::tr!("отключена"),
            StartMode::Unknown(_) => crate::tr!("неизвестно"),
        }
    }

    pub fn is_disabled(self) -> bool {
        self == StartMode::Disabled
    }
}

/// What the probe saw for one service.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ServiceLookup {
    /// The service exists and its start type was read.
    Start(u32),
    /// There is no such service on this system.
    Missing,
    /// The service exists but Windows did not let the probe read its start type.
    Unknown,
}

/// One service this program may change.
#[derive(Clone, Debug)]
pub struct ServiceDef {
    /// Stable identifier from the compatibility matrix, e.g. `SVC-19`.
    pub id: &'static str,
    pub title: &'static str,
    /// Short name Windows uses (`WSearch`, not «Windows Search»).
    pub service: &'static str,
    pub description: &'static str,
    /// Risk of disabling it, in the words the interface uses.
    pub risk: crate::tweaks::Risk,
    /// Applied and reverted on Windows 10 and Windows 11 by a real run.
    pub checked: bool,
}

/// Read start types. The real implementation asks Windows; tests answer from a
/// table, so detection can be checked without a service manager.
pub trait ServiceProbe {
    fn lookup(&self, service: &str) -> ServiceLookup;
}

/// Real services.
pub struct WindowsServiceProbe;

impl ServiceProbe for WindowsServiceProbe {
    fn lookup(&self, service: &str) -> ServiceLookup {
        let key = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{service}");
        if !crate::winapi::reg_key_exists(&key) {
            return ServiceLookup::Missing;
        }
        match crate::winapi::service_start_type(service) {
            Some(code) => ServiceLookup::Start(code),
            None => ServiceLookup::Unknown,
        }
    }
}

/// State of one row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ServiceState {
    /// The start type is one of the known ones and the service is not disabled.
    Enabled(StartMode),
    /// Start type is `disabled`.
    Disabled,
    /// There is no such service on this system.
    Missing,
    /// Cannot be read: say so instead of guessing.
    Unavailable,
}

impl ServiceState {
    pub fn label(self) -> &'static str {
        match self {
            ServiceState::Enabled(mode) => mode.label(),
            ServiceState::Disabled => crate::tr!("отключена"),
            ServiceState::Missing => crate::tr!("нет на этом ПК"),
            ServiceState::Unavailable => crate::tr!("недоступна"),
        }
    }

    /// Can this row be changed at all?
    pub fn can_change(self) -> bool {
        matches!(self, ServiceState::Enabled(_) | ServiceState::Disabled)
    }

    /// Should the row be shown as already changed (disabled)?
    pub fn is_disabled(self) -> bool {
        matches!(
            self,
            ServiceState::Disabled
                | ServiceState::Enabled(StartMode::Disabled)
        )
    }
}

pub fn detect(def: &ServiceDef, probe: &dyn ServiceProbe) -> ServiceState {
    state(probe.lookup(def.service))
}

/// Turn one lookup answer into the state the interface shows.
pub fn state(lookup: ServiceLookup) -> ServiceState {
    match lookup {
        ServiceLookup::Start(code) => {
            let mode = StartMode::from_code(code);
            if mode.is_disabled() {
                ServiceState::Disabled
            } else {
                ServiceState::Enabled(mode)
            }
        }
        ServiceLookup::Missing => ServiceState::Missing,
        ServiceLookup::Unknown => ServiceState::Unavailable,
    }
}

/// The curated list, in matrix order.
///
/// `checked: false` means: built from the Windows documentation, but not yet
/// applied and reverted on Windows 10 and Windows 11.
pub fn catalog() -> Vec<ServiceDef> {
    use crate::tweaks::Risk;
    vec![
        ServiceDef {
            id: "SVC-03",
            title: crate::tr!("Узел службы диагностики"),
            service: "DiagTrack",
            description: crate::tr!("Служба собирает данные диагностики и отправляет их в Microsoft. Тип запуска меняется на «отключена»; прежний тип возвращается."),
            risk: Risk::Medium,
            checked: false,
        },
        ServiceDef {
            id: "SVC-04",
            title: crate::tr!("Узел системы диагностики"),
            service: "DPS",
            description: crate::tr!("Политика диагностики Windows. Тип запуска меняется на «отключена»; прежний тип возвращается."),
            risk: Risk::Medium,
            checked: false,
        },
        ServiceDef {
            id: "SVC-15",
            title: crate::tr!("Сенсорная клавиатура и рукописный ввод"),
            service: "TabletInputService",
            description: crate::tr!("Панель сенсорной клавиатуры и ввод пером. Тип запуска меняется на «отключена»; прежний тип возвращается."),
            risk: Risk::Medium,
            checked: false,
        },
        ServiceDef {
            id: "SVC-16",
            title: crate::tr!("Адаптер производительности WMI"),
            service: "WmiApSrv",
            description: crate::tr!("Считает производительность по запросу WMI. Тип запуска меняется на «отключена»; прежний тип возвращается."),
            risk: Risk::Medium,
            checked: false,
        },
        ServiceDef {
            id: "SVC-17",
            title: crate::tr!("Регистрация ошибок Windows"),
            service: "WerSvc",
            description: crate::tr!("Собирает отчёты о падениях программ. Тип запуска меняется на «отключена»; прежний тип возвращается."),
            risk: Risk::Medium,
            checked: false,
        },
        ServiceDef {
            id: "SVC-19",
            title: "Windows Search",
            service: "WSearch",
            description: crate::tr!("Поиск и индексация файлов. Тип запуска меняется на «отключена»; прежний тип возвращается."),
            risk: Risk::Medium,
            checked: false,
        },
        ServiceDef {
            id: "SVC-20",
            title: "Superfetch (SysMain)",
            service: "SysMain",
            description: crate::tr!("Предзагрузка часто используемых программ в память. Тип запуска меняется на «отключена»; прежний тип возвращается."),
            risk: Risk::Medium,
            checked: false,
        },
        ServiceDef {
            id: "SVC-22",
            title: crate::tr!("Служба загрузки изображений"),
            service: "StiSvc",
            description: crate::tr!("Передача изображений со сканеров и камер. Тип запуска меняется на «отключена»; прежний тип возвращается."),
            risk: Risk::Medium,
            checked: false,
        },
        ServiceDef {
            id: "SVC-23",
            title: crate::tr!("Службы датчиков"),
            service: "SensorService",
            description: crate::tr!("Датчики устройства (освещённость, положение). Тип запуска меняется на «отключена»; прежний тип возвращается."),
            risk: Risk::Medium,
            checked: false,
        },
        ServiceDef {
            id: "SVC-24",
            title: crate::tr!("Геоположение"),
            service: "lfsvc",
            description: crate::tr!("Определение местоположения для программ. Тип запуска меняется на «отключена»; прежний тип возвращается."),
            risk: Risk::Medium,
            checked: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Probe with answers chosen by the test.
    struct FakeProbe {
        values: HashMap<String, ServiceLookup>,
    }

    impl FakeProbe {
        fn new() -> FakeProbe {
            FakeProbe {
                values: HashMap::new(),
            }
        }

        fn with(mut self, service: &str, answer: ServiceLookup) -> FakeProbe {
            self.values.insert(service.to_string(), answer);
            self
        }
    }

    impl ServiceProbe for FakeProbe {
        fn lookup(&self, service: &str) -> ServiceLookup {
            self.values
                .get(service)
                .copied()
                .unwrap_or(ServiceLookup::Missing)
        }
    }

    fn def() -> ServiceDef {
        catalog()
            .into_iter()
            .find(|def| def.id == "SVC-19")
            .expect("SVC-19")
    }

    #[test]
    fn every_row_has_a_known_id_and_a_real_service_name() {
        let catalog = catalog();
        assert!(!catalog.is_empty());
        let mut ids: Vec<&str> = Vec::new();
        for def in &catalog {
            assert!(def.id.starts_with("SVC-"), "{}", def.id);
            assert!(!def.title.trim().is_empty(), "{}", def.id);
            assert!(!def.description.trim().is_empty(), "{}", def.id);
            assert!(!def.service.trim().is_empty(), "{}", def.id);
            assert!(!ids.contains(&def.id), "{} повторяется", def.id);
            ids.push(def.id);
        }
    }

    #[test]
    fn start_modes_round_trip_and_say_the_right_word() {
        for code in 0..=4u32 {
            assert_eq!(StartMode::from_code(code).code(), code);
        }
        assert_eq!(StartMode::from_code(2).label(), "автоматически");
        assert_eq!(StartMode::from_code(4).label(), "отключена");
        assert!(StartMode::from_code(4).is_disabled());
        assert!(!StartMode::from_code(3).is_disabled());
        // An unknown number is kept, not turned into "disabled".
        assert_eq!(StartMode::from_code(9), StartMode::Unknown(9));
        assert_eq!(StartMode::Unknown(9).code(), 9);
    }

    #[test]
    fn a_disabled_service_reads_as_disabled() {
        let probe = FakeProbe::new().with("WSearch", ServiceLookup::Start(4));
        assert_eq!(detect(&def(), &probe), ServiceState::Disabled);
        assert!(detect(&def(), &probe).is_disabled());
    }

    #[test]
    fn a_running_service_keeps_its_own_mode() {
        let probe = FakeProbe::new().with("WSearch", ServiceLookup::Start(2));
        assert_eq!(
            detect(&def(), &probe),
            ServiceState::Enabled(StartMode::Automatic)
        );
        assert!(detect(&def(), &probe).can_change());
    }

    #[test]
    fn a_missing_service_is_not_offered_for_a_change() {
        let probe = FakeProbe::new();
        assert_eq!(detect(&def(), &probe), ServiceState::Missing);
        assert!(!detect(&def(), &probe).can_change());
    }

    #[test]
    fn an_unreadable_service_is_unavailable_and_never_guessed() {
        let probe = FakeProbe::new().with("WSearch", ServiceLookup::Unknown);
        assert_eq!(detect(&def(), &probe), ServiceState::Unavailable);
        assert!(!detect(&def(), &probe).can_change());
    }

    #[test]
    fn never_offers_critical_services() {
        // Security centre, Defender or Windows Update must not be one click away.
        for def in catalog() {
            assert!(
                def.risk != crate::tweaks::Risk::Critical,
                "{}",
                def.id
            );
            let service = def.service.to_ascii_lowercase();
            assert_ne!(service, "windefend", "{}", def.id);
            assert_ne!(service, "wuauserv", "{}", def.id);
            assert_ne!(service, "wscsvc", "{}", def.id);
        }
    }
}
