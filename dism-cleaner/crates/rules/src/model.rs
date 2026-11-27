//! Data model for Dism++ `Data.xml` rules.

use std::fmt;

/// Comparison operator used by `OSVersion` / `FileVersion` conditions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
}

impl Cmp {
    pub fn parse(s: &str) -> Option<Cmp> {
        match s.trim() {
            "<" => Some(Cmp::Lt),
            "<=" => Some(Cmp::Le),
            "=" | "==" => Some(Cmp::Eq),
            ">=" => Some(Cmp::Ge),
            ">" => Some(Cmp::Gt),
            _ => None,
        }
    }

    pub fn test<T: Ord>(self, left: &T, right: &T) -> bool {
        match self {
            Cmp::Lt => left < right,
            Cmp::Le => left <= right,
            Cmp::Eq => left == right,
            Cmp::Ge => left >= right,
            Cmp::Gt => left > right,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Cmp::Lt => "<",
            Cmp::Le => "<=",
            Cmp::Eq => "=",
            Cmp::Ge => ">=",
            Cmp::Gt => ">",
        }
    }
}

/// A dotted version such as `10.0.14393`. Missing components are zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Ver(pub [u32; 4]);

impl Ver {
    pub fn parse(s: &str) -> Ver {
        let mut out = [0u32; 4];
        for (i, part) in s.trim().split('.').take(4).enumerate() {
            // Tolerate trailing garbage, e.g. "10.0.19041.1 (WinBuild...)".
            let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            out[i] = digits.parse().unwrap_or(0);
        }
        Ver(out)
    }

    pub fn major_minor(&self) -> String {
        format!("{}.{}", self.0[0], self.0[1])
    }
}

impl fmt::Display for Ver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}.{}", self.0[0], self.0[1], self.0[2], self.0[3])
    }
}

/// Condition tree (`<Applicable>` content).
#[derive(Debug, Clone)]
pub enum Cond {
    True,
    False,
    OsVersion(Cmp, Ver),
    ImageFlags(u32),
    Arch(u32),
    RegExist {
        key: String,
        value: Option<String>,
        ty: Option<String>,
        data: Option<String>,
    },
    FileExist(String),
    FileVersion {
        path: String,
        cmp: Cmp,
        ver: Ver,
    },
    QueryServiceStart {
        name: String,
        ty: Option<u32>,
    },
    And(Vec<Cond>),
    Or(Vec<Cond>),
    Not(Box<Cond>),
    /// Condition keyword we do not implement. Treated as `false` and reported.
    Unknown(String),
}

/// What `General` is allowed to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneralFlags {
    File,
    Dir,
    Both,
}

impl GeneralFlags {
    pub fn parse(s: Option<&str>) -> GeneralFlags {
        match s.map(|v| v.trim().to_ascii_lowercase()) {
            Some(v) => {
                let file = v.contains("file");
                let dir = v.contains("directory") || v.contains("dir");
                match (file, dir) {
                    (true, true) => GeneralFlags::Both,
                    (true, false) => GeneralFlags::File,
                    (false, true) => GeneralFlags::Dir,
                    // "File|Directory" is the documented default.
                    (false, false) => GeneralFlags::Both,
                }
            }
            None => GeneralFlags::Both,
        }
    }

    pub fn matches_file(&self) -> bool {
        matches!(self, GeneralFlags::File | GeneralFlags::Both)
    }

    pub fn matches_dir(&self) -> bool {
        matches!(self, GeneralFlags::Dir | GeneralFlags::Both)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegOp {
    Set,
    Or,
    And,
    Xor,
}

impl RegOp {
    pub fn parse(s: Option<&str>) -> RegOp {
        match s.map(|v| v.trim()) {
            Some("|") => RegOp::Or,
            Some("&") => RegOp::And,
            Some("^") => RegOp::Xor,
            _ => RegOp::Set,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyKind {
    AssocChanged,
    Cmd,
    Custom,
}

#[derive(Debug, Clone)]
pub struct Notify {
    pub kind: NotifyKind,
    pub is_async: bool,
    pub cmd: Option<String>,
    pub msg: Option<u32>,
    pub wparam: Option<isize>,
    pub lparam: Option<isize>,
    pub explorer_only: bool,
}

/// One action inside `<Activate>`.
#[derive(Debug, Clone)]
pub enum Action {
    General {
        root: String,
        flags: GeneralFlags,
        queries: Vec<String>,
        excluded: Vec<String>,
    },
    RegWrite {
        key: String,
        ty: Option<String>,
        value: Option<String>,
        data: Option<String>,
        op: RegOp,
        default: Option<String>,
        wow64: bool,
    },
    RegDelete {
        key: String,
        value: Option<String>,
        wow64: bool,
    },
    RegMove {
        key: String,
        new_key: String,
        value: Option<String>,
        new_value: Option<String>,
        wow64: bool,
    },
    Notify(Notify),
    SetServiceStart {
        name: String,
        ty: u32,
    },
    /// Native engine (`ProcName`). Not implemented yet — reported to the user.
    Custom {
        proc_name: String,
        flags: Option<String>,
    },
    /// Anything else recognised but not implemented (e.g. `CScript`).
    Unsupported {
        tag: String,
    },
}

impl Action {
    pub fn tag(&self) -> &'static str {
        match self {
            Action::General { .. } => "General",
            Action::RegWrite { .. } => "RegWrite",
            Action::RegDelete { .. } => "RegDelete",
            Action::RegMove { .. } => "RegMove",
            Action::Notify(_) => "ExplorerNotify",
            Action::SetServiceStart { .. } => "SetServiceStart",
            Action::Custom { .. } => "Custom",
            Action::Unsupported { .. } => "Unsupported",
        }
    }
}

/// One `<Scan>` variant of a cleanup item.
#[derive(Debug, Clone)]
pub struct Scan {
    pub work: u32,
    pub name: Option<String>,
    pub description: Option<String>,
    pub warning: Option<String>,
    pub applicable: Option<Cond>,
    pub rescan: bool,
    pub restart: Option<String>,
    pub actions: Vec<Action>,
    /// Raw (untranslated) `<Group>` declared on this scan, if any.
    pub group_raw: Option<String>,
}

/// One `<Item>` of the cleanup collection.
#[derive(Debug, Clone)]
pub struct CleanItem {
    /// Untranslated key (`#` stripped).
    pub name_key: String,
    /// Localized display name.
    pub name: String,
    pub level: u8,
    pub description: Option<String>,
    /// Untranslated group key.
    pub group_key: String,
    /// Localized group name.
    pub group: String,
    pub scans: Vec<Scan>,
}

impl CleanItem {
    /// True when at least one action can actually be executed by this build.
    pub fn is_supported(&self) -> bool {
        crate::engines::is_runnable(self)
    }

    /// Names of native engines used by this rule.
    pub fn custom_engines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for s in &self.scans {
            for a in &s.actions {
                if let Action::Custom { proc_name, .. } = a {
                    if !out.contains(proc_name) {
                        out.push(proc_name.clone());
                    }
                }
            }
        }
        out
    }

    pub fn max_work(&self) -> u32 {
        self.scans.iter().map(|s| s.work.max(1)).max().unwrap_or(1)
    }
}

#[derive(Debug, Clone)]
pub struct WsusEntry {
    pub id: String,
    pub kind: Option<String>,
    pub text: Option<String>,
}

// ------------------------------------------------------- system optimization

/// Kind of one optimization setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OptKind {
    #[default]
    CheckBox,
    Combo,
}

/// One choice of a `Combo` setting.
#[derive(Debug, Clone)]
pub struct OptOption {
    pub name: String,
    /// Condition that is true while this choice is the current one.
    pub applicable: Option<Cond>,
    pub actions: Vec<Action>,
}

/// The `<Current>` (or `<Default>`) block of a setting.
#[derive(Debug, Clone, Default)]
pub struct OptSet {
    /// `CheckBox`: condition that is true when the box is ticked.
    pub state: Option<Cond>,
    /// `CheckBox`: what to run when ticking / unticking.
    pub on: Vec<Action>,
    pub off: Vec<Action>,
    /// `Combo`: the choices with their conditions and actions.
    pub options: Vec<OptOption>,
}

/// One optimization setting from `<SystemOptimization>`.
#[derive(Debug, Clone)]
pub struct OptItem {
    pub name_key: String,
    pub name: String,
    pub kind: OptKind,
    /// Is this setting available on the current system at all.
    pub applicable: Option<Cond>,
    /// Values for the current user / current system.
    pub current: OptSet,
    /// Values for the default user profile (new accounts), when the rule has them.
    pub default: Option<OptSet>,
}

/// One `<Group>` of the optimization collection.
#[derive(Debug, Clone)]
pub struct OptGroup {
    pub name_key: String,
    pub name: String,
    pub items: Vec<OptItem>,
}

#[derive(Debug, Clone, Default)]
pub struct RuleSet {
    pub cleanup: Vec<CleanItem>,
    /// `DefaultFilterList`: paths that must never be touched.
    pub protect: Vec<String>,
    pub wsus: Vec<WsusEntry>,
    /// `<SystemOptimization>`: the settings shown on the "Оптимизация" tab.
    pub optimizations: Vec<OptGroup>,
}

impl RuleSet {
    /// Optimization groups with the number of settings in each.
    pub fn opt_groups(&self) -> Vec<(String, usize)> {
        self.optimizations
            .iter()
            .map(|g| (g.name.clone(), g.items.len()))
            .collect()
    }

    /// Total number of optimization settings.
    pub fn opt_count(&self) -> usize {
        self.optimizations.iter().map(|g| g.items.len()).sum()
    }

    pub fn groups(&self) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        for item in &self.cleanup {
            match out.iter_mut().find(|(g, _)| *g == item.group) {
                Some((_, n)) => *n += 1,
                None => out.push((item.group.clone(), 1)),
            }
        }
        out
    }
}
