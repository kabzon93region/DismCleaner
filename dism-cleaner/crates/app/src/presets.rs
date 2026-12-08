//! Saved selections ("presets"): named lists of items that can be stored to a
//! plain text file and applied again later.
//!
//! Format v2 is still human editable, and v1 files keep working:
//!
//! ```text
//! Dism+++ preset v2
//! # вкладка: global
//! # сохранён 2026-11-26 22:41
//!
//! [cleanup]
//! + Устаревшие файлы
//!
//! [updates]
//! # режим: белый
//! - KB5011048
//! + KB5072653
//!
//! [optimization]
//! + Скрыть кнопку "Представление задач" = включено
//! ```
//!
//! - `+ имя` — отметить: галочка в списке, включить компонент, выбрать настройку.
//! - `- имя` — не отмечать: «оставить как есть».
//! - `# режим: белый` — всё, чего нет в списке `-`, отмечается. Так получается
//!   «белый список»: текущие обновления разрешены, всё новое пойдёт под удаление.
//! - `# режим: чёрный` (по умолчанию) — отмечается только перечисленное.
//!
//! Файл без секций (`[cleanup]` и т. п.) считается набором для одной вкладки —
//! именно так писали пресеты предыдущие версии программы.

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui;
use egui::RichText;

/// First line of a preset file written by this version.
///
/// v3 differs from v2 in one way: programs and Appx packages are named by a
/// stable key (see [`crate::preset_keys`]) instead of a display name. Sections,
/// modes and `+`/`-` lines are unchanged, so a v3 file that only names items
/// still reads like v2, and v1/v2 files keep loading without migration.
pub const HEADER: &str = "Dism+++ preset v3";
/// Header of the previous format, kept so old files are recognised as such.
pub const HEADER_V2: &str = "Dism+++ preset v2";
/// Largest preset we agree to read: a hand-edited list is small, and a huge file
/// is either a mistake or an attempt to make loading hang.
pub const MAX_BYTES: u64 = 1024 * 1024;
/// Largest number of lines we agree to read (one item per line).
pub const MAX_LINES: usize = 10_000;

/// Which tab a preset section belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Tab {
    #[default]
    Cleanup,
    Optimization,
    Tweaks,
    Features,
    Updates,
    Appx,
    Programs,
}

impl Tab {
    /// Stable identifier written into the file.
    pub fn slug(self) -> &'static str {
        match self {
            Tab::Cleanup => "cleanup",
            Tab::Optimization => "optimization",
            Tab::Tweaks => "tweaks",
            Tab::Features => "features",
            Tab::Updates => "updates",
            Tab::Appx => "appx",
            Tab::Programs => "programs",
        }
    }

    /// Human name, used in messages and as a part of the default file name.
    pub fn title(self) -> &'static str {
        match self {
            Tab::Cleanup => dism_rules::tr!("очистка"),
            Tab::Optimization => dism_rules::tr!("оптимизация"),
            Tab::Tweaks => dism_rules::tr!("настройки Windows"),
            Tab::Features => dism_rules::tr!("компоненты"),
            Tab::Updates => dism_rules::tr!("обновления"),
            Tab::Appx => "appx",
            Tab::Programs => dism_rules::tr!("программы"),
        }
    }

    pub fn from_slug(text: &str) -> Option<Tab> {
        // `to_lowercase`, not `to_ascii_lowercase`: the Russian slugs must work in
        // any case too, and ASCII-only lowering leaves «Настройки» unchanged.
        let text = text.trim().to_lowercase();
        match text.as_str() {
            "cleanup" | "очистка" => Some(Tab::Cleanup),
            "optimization" | "оптимизация" => Some(Tab::Optimization),
            "tweaks" | "настройки" | "настройки windows" => Some(Tab::Tweaks),
            "features" | "компоненты" => Some(Tab::Features),
            "updates" | "обновления" => Some(Tab::Updates),
            "appx" | "приложения" | "приложения appx" => Some(Tab::Appx),
            "programs" | "программы" => Some(Tab::Programs),
            _ => None,
        }
    }
}

/// How unknown items are treated when a preset is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Tick only what is listed (`+`), leave everything else alone.
    #[default]
    Black,
    /// Tick everything that is *not* in the list (`-`), i.e. an allow list.
    White,
}

impl Mode {
    pub fn slug(self) -> &'static str {
        match self {
            Mode::Black => dism_rules::tr!("черный"),
            Mode::White => dism_rules::tr!("белый"),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Mode::Black => dism_rules::tr!("чёрный список"),
            Mode::White => dism_rules::tr!("белый список"),
        }
    }

    fn from_text(text: &str) -> Mode {
        let text = text.trim().to_ascii_lowercase();
        if text.starts_with(dism_rules::tr!("бел")) || text.contains("white") || text.contains("allow") {
            Mode::White
        } else {
            Mode::Black
        }
    }
}

/// One item stored by a stable key instead of a display name.
///
/// The label is what the user sees; it is written as a trailing comment so the
/// file can be read without a lookup table, and it is never used for matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyedEntry {
    pub key: String,
    pub ticked: bool,
    pub label: String,
}

/// One tab inside a preset.
#[derive(Debug, Clone, Default)]
pub struct Section {
    pub tab: Tab,
    pub mode: Mode,
    /// `+` lines: tick / enable / remove.
    pub ticks: Vec<String>,
    /// `-` lines: leave as is, «разрешено».
    pub keeps: Vec<String>,
    /// Optimization only: setting name → value text («включено», «При заполнении»).
    pub values: Vec<(String, String)>,
    /// v3: items identified by a stable key (`program:` / `appx:` …).
    pub keyed: Vec<KeyedEntry>,
}

impl Section {
    pub fn new(tab: Tab) -> Section {
        Section {
            tab,
            ..Section::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ticks.is_empty()
            && self.keeps.is_empty()
            && self.values.is_empty()
            && self.keyed.is_empty()
    }

    /// Does this section identify at least one item by a stable key?
    ///
    /// Used to explain in the report why a v3 file matched by key while an old
    /// file still matches by name.
    pub fn has_keys(&self) -> bool {
        !self.keyed.is_empty()
    }

    /// Should the item with this stable key be ticked? `None` — the preset says
    /// nothing about it and the caller may still try the old name.
    pub fn decides_key(&self, key: &str) -> Option<bool> {
        let wanted = key.trim();
        self.keyed
            .iter()
            .find(|entry| entry.key.trim().eq_ignore_ascii_case(wanted))
            .map(|entry| entry.ticked)
    }

    /// First explicit decision among `keys` if any is listed, else `None`.
    ///
    /// [`Section::decides_key`] answers for one key; this is for an item that has
    /// several possible ones (an Appx build and its family). The caller passes
    /// the most specific first and decides the fallback itself.
    pub fn matching_key(&self, keys: &[String]) -> Option<bool> {
        keys.iter().find_map(|key| self.decides_key(key))
    }

    /// Should `name` be ticked? `None` — the preset says nothing about it.
    ///
    /// Names are compared without case: a hand-written `- kb5011048` has to keep
    /// `KB5011048`, and the same comparison decides what the report calls
    /// "не найдено" — otherwise a file could tick the very row it says it keeps.
    pub fn decides(&self, name: &str) -> Option<bool> {
        let wanted = name.trim();
        if self.ticks.iter().any(|n| n.trim().eq_ignore_ascii_case(wanted)) {
            return Some(true);
        }
        if self.keeps.iter().any(|n| n.trim().eq_ignore_ascii_case(wanted)) {
            return Some(false);
        }
        match self.mode {
            Mode::White => Some(true),
            Mode::Black => None,
        }
    }

    /// Value for an optimization setting, if the preset knows it.
    pub fn value_of(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// A preset file: one section per tab, one or many tabs inside.
#[derive(Debug, Clone, Default)]
pub struct Preset {
    pub sections: Vec<Section>,
    /// Section headers this version does not know (`[updatse]`). Their lines are
    /// ignored; the list is shown to the user instead of being swallowed.
    pub unknown_sections: Vec<String>,
}

impl Preset {
    pub fn single(section: Section) -> Preset {
        Preset {
            sections: vec![section],
            unknown_sections: Vec::new(),
        }
    }

    /// True when the preset touches more than one tab.
    pub fn is_global(&self) -> bool {
        self.sections.len() > 1
    }

    pub fn section(&self, tab: Tab) -> Option<&Section> {
        self.sections.iter().find(|s| s.tab == tab)
    }

    pub fn section_mut(&mut self, tab: Tab) -> &mut Section {
        if let Some(index) = self.sections.iter().position(|s| s.tab == tab) {
            return &mut self.sections[index];
        }
        self.sections.push(Section::new(tab));
        self.sections.last_mut().expect(dism_rules::tr!("только что добавили"))
    }

    /// Tabs this preset has anything for.
    pub fn tabs(&self) -> Vec<Tab> {
        self.sections
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.tab)
            .collect()
    }
}

/// Folder that holds preset files.
///
/// Prefers `presets` next to the executable (portable, easy to copy), and falls
/// back to `%LOCALAPPDATA%\DismCleaner\presets` when the program folder is not
/// writable (installed under Program Files, for example).
pub fn dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let portable = exe_dir.join("presets");
    if fs::create_dir_all(&portable).is_ok() && !portable.as_os_str().is_empty() {
        return portable;
    }
    let fallback = dism_rules::winapi::writable_dir().join("presets");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

/// File name for a preset title. Anything that is not a letter, digit, space,
/// dash or underscore is replaced, so the name is always a safe file name.
pub fn file_name(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    for ch in title.trim().chars() {
        let keep = ch.is_alphanumeric() || ch == ' ' || ch == '-' || ch == '_' || ch == '.';
        out.push(if keep { ch } else { '_' });
    }
    let out = out.trim().trim_matches('.').trim().to_string();
    if out.is_empty() {
        dism_rules::tr!("пресет").to_string()
    } else {
        out
    }
}

/// Write a preset to `<dir>/<title>.txt`, replacing an existing file.
pub fn save(title: &str, preset: &Preset) -> std::io::Result<PathBuf> {
    let dir = dir();
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.txt", file_name(title)));
    // Write beside the target and rename over it: a crash or a full disk leaves
    // the previous file intact instead of a half-written one.
    let temp = path.with_extension("txt.part");
    fs::write(&temp, render(preset))?;
    match fs::rename(&temp, &path) {
        Ok(()) => Ok(path),
        Err(e) => {
            let _ = fs::remove_file(&temp);
            Err(e)
        }
    }
}

/// Text of a preset file.
pub fn render(preset: &Preset) -> String {
    let mut text = String::new();
    text.push_str(HEADER);
    text.push('\n');
    text.push_str(dism_rules::tr!("# вкладка: "));
    text.push_str(if preset.is_global() {
        "global"
    } else {
        preset
            .sections
            .first()
            .map(|s| s.tab.slug())
            .unwrap_or("cleanup")
    });
    text.push('\n');
    text.push_str(dism_rules::tr!("# сохранён "));
    text.push_str(&now_text());
    text.push('\n');
    for section in &preset.sections {
        if section.is_empty() {
            continue;
        }
        text.push('\n');
        text.push('[');
        text.push_str(section.tab.slug());
        text.push_str("]\n");
        text.push_str(dism_rules::tr!("# режим: "));
        text.push_str(section.mode.slug());
        text.push('\n');
        for entry in &section.keyed {
            text.push(if entry.ticked { '+' } else { '-' });
            text.push(' ');
            text.push_str(&clean(&entry.key));
            let label = clean(&entry.label);
            if !label.is_empty() {
                // Readable for a person, ignored when the file is loaded again.
                text.push_str("  # ");
                text.push_str(&label);
            }
            text.push('\n');
        }
        for (name, value) in &section.values {
            text.push_str("+ ");
            text.push_str(&clean(name));
            text.push_str(" = ");
            text.push_str(&clean(value));
            text.push('\n');
        }
        for name in &section.ticks {
            if section.values.iter().any(|(n, _)| n == name) {
                continue;
            }
            text.push_str("+ ");
            text.push_str(&clean(name));
            text.push('\n');
        }
        for name in &section.keeps {
            text.push_str("- ");
            text.push_str(&clean(name));
            text.push('\n');
        }
    }
    text
}

fn clean(text: &str) -> String {
    text.replace(['\r', '\n'], " ").trim().to_string()
}

/// Read a preset file. v1, v2 and v3 all work; a newer version is refused with a
/// readable reason instead of being half-applied.
pub fn load_preset(path: &Path) -> std::io::Result<Preset> {
    let size = fs::metadata(path)?.len();
    if size > MAX_BYTES {
        return Err(invalid(dism_rules::tf!("набор больше {0} КиБ — такой файл не читается", format!("{:}", MAX_BYTES / 1024))));
    }
    let text = fs::read_to_string(path)?;
    check_version(&text)?;
    let lines = text.lines().count();
    if lines > MAX_LINES {
        return Err(invalid(dism_rules::tf!("в наборе {0} строк — больше допустимых {1}", format!("{:}", lines), format!("{:}", MAX_LINES))));
    }
    Ok(parse(&text))
}

fn invalid(message: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message)
}

/// Accept the three known versions, refuse anything newer.
///
/// Without this a file written by a future version would load "successfully" and
/// silently skip every line this version does not understand — the user would
/// think the whole preset was applied.
fn check_version(text: &str) -> std::io::Result<()> {
    let Some(first) = text.lines().next() else {
        return Ok(());
    };
    let first = first.trim().trim_start_matches('\u{feff}').trim();
    let Some(rest) = first.strip_prefix("Dism+++") else {
        return Ok(());
    };
    // «Dism+++» alone is the v1 header: no version to check.
    let rest = rest.trim().trim_start_matches("preset").trim();
    if rest.is_empty() {
        return Ok(());
    }
    match rest.to_ascii_lowercase().as_str() {
        "v1" | "v2" | "v3" => Ok(()),
        other => Err(invalid(dism_rules::tf!("набор версии {0} не поддерживается — обновите программу", format!("{:}", other)))),
    }
}

/// Parse preset text. Unknown lines are ignored, so hand edits cannot break it.
pub fn parse(text: &str) -> Preset {
    let mut preset = Preset::default();
    // v1 files have no sections: everything lands into this tab.
    let mut fallback_tab = Tab::Cleanup;
    // Индекс секции, в которую пишем строки (а не ссылка: borrow checker).
    let mut current: Option<usize> = None;
    let mut unknown_sections: Vec<String> = Vec::new();

    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("Dism+++") {
            continue;
        }
        if let Some(rest) = line.strip_prefix('#') {
            let rest = rest.trim();
            let lower = rest.to_ascii_lowercase();
            if let Some(value) = lower
                .strip_prefix(dism_rules::tr!("вкладка:"))
                .or_else(|| lower.strip_prefix("tab:"))
            {
                let value = value.trim();
                if value.starts_with("global") || value.starts_with(dism_rules::tr!("все")) {
                    continue;
                }
                if let Some(tab) = Tab::from_slug(value) {
                    fallback_tab = tab;
                }
            } else if let Some(value) = lower
                .strip_prefix(dism_rules::tr!("режим:"))
                .or_else(|| lower.strip_prefix("mode:"))
            {
                let mode = Mode::from_text(value);
                match current {
                    Some(index) => {
                        if let Some(section) = preset.sections.get_mut(index) {
                            section.mode = mode;
                        }
                    }
                    // No section yet: a v1 file names its mode before the first
                    // row. Inside an unknown section the comment is skipped,
                    // otherwise it would create a cleanup set out of nothing.
                    None if unknown_sections.is_empty() => {
                        preset.section_mut(fallback_tab).mode = mode
                    }
                    None => {}
                }
            }
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let inner = &line[1..line.len() - 1];
            match Tab::from_slug(inner) {
                Some(tab) => {
                    preset.sections.push(Section::new(tab));
                    current = Some(preset.sections.len() - 1);
                }
                None => {
                    // A typo in a section name used to fall through to the
                    // cleanup tab, so `[updatse]` with a white list marked every
                    // cleanup rule. Unknown sections are skipped, and the file
                    // reports that something was not understood.
                    current = None;
                    unknown_sections.push(inner.trim().to_string());
                }
            }
            continue;
        }
        let (keep, rest) = match line.chars().next() {
            Some('+') => (false, line[1..].trim()),
            Some('-') => (true, line[1..].trim()),
            _ => {
                // v1 line without a marker: a ticked name.
                (false, line)
            }
        };
        if rest.is_empty() {
            continue;
        }
        if current.is_none() {
            if !unknown_sections.is_empty() {
                // Inside a section this version does not know: ignore its lines
                // instead of applying them to another tab.
                continue;
            }
            // v1 file: create the section on the first name.
            preset.sections.push(Section::new(fallback_tab));
            current = Some(preset.sections.len() - 1);
        }
        let Some(index) = current else {
            continue;
        };
        let Some(section) = preset.sections.get_mut(index) else {
            continue;
        };
        // A trailing `#` is the human name of a keyed line ("program:…  # 7-Zip").
        // It is a comment, never part of the identity.
        let (body, label) = match rest.split_once('#') {
            Some((body, label)) => (body.trim(), label.trim()),
            None => (rest, ""),
        };
        if body.is_empty() {
            continue;
        }
        if crate::preset_keys::is_key(body) {
            section.keyed.push(KeyedEntry {
                key: body.to_string(),
                ticked: !keep,
                label: label.to_string(),
            });
        } else if keep {
            section.keeps.push(body.to_string());
        } else if let Some((name, value)) = body.split_once('=') {
            section
                .values
                .push((name.trim().to_string(), value.trim().to_string()));
            section.ticks.push(name.trim().to_string());
        } else {
            section.ticks.push(body.to_string());
        }
    }
    preset.unknown_sections = unknown_sections;
    preset
}

/// All preset files, sorted by name.
pub fn list() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir())
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// Preset files with a single section for `tab`.
pub fn list_for(tab: Tab) -> Vec<PathBuf> {
    list()
        .into_iter()
        .filter(|p| {
            load_preset(p)
                .map(|preset| {
                    !preset.is_global()
                        && preset.sections.first().map(|s| s.tab) == Some(tab)
                })
                .unwrap_or(false)
        })
        .collect()
}

/// Preset files that cover several tabs at once.
pub fn list_global() -> Vec<PathBuf> {
    list()
        .into_iter()
        .filter(|p| load_preset(p).map(|preset| preset.is_global()).unwrap_or(false))
        .collect()
}

/// What the menu button asked the caller to do.
#[derive(Debug, Clone)]
pub enum MenuAction {
    /// Save the current tab as a preset (`Mode` decides how new items behave).
    SaveLocal(Mode),
    /// Save every tab into one file (handled by the window, not by a tab).
    SaveGlobal,
    /// Load a file — a single tab or the whole machine.
    Load(PathBuf),
    /// A message for the status line.
    Message(String),
}

/// Draw the «Пресеты ▾» menu of a tab.
///
/// The caller owns the data: it saves what `SaveLocal`/`SaveGlobal` asks for and
/// applies what `Load` points at.
pub fn menu_button(ui: &mut egui::Ui, tab: Tab) -> Option<MenuAction> {
    let mut action: Option<MenuAction> = None;
    ui.menu_button(dism_rules::tr!("Пресеты"), |ui| {
        if ui
            .button(dism_rules::tr!("Сохранить этот набор"))
            .on_hover_text(dism_rules::tr!("отметки этой вкладки; новые пункты останутся как есть"))
            .clicked()
        {
            action = Some(MenuAction::SaveLocal(Mode::Black));
            ui.close_menu();
        }
        if tab != Tab::Tweaks {
            if ui
                .button(dism_rules::tr!("Сохранить как белый список"))
                .on_hover_text(
                    dism_rules::tr!("отметки этой вкладки; то, что появится позже и не входит в список, будет отмечено к удалению"),
                )
                .clicked()
            {
                action = Some(MenuAction::SaveLocal(Mode::White));
                ui.close_menu();
            }
        }
        ui.separator();

        let files = list_for(tab);
        if files.is_empty() {
            ui.label(RichText::new(dism_rules::tr!("наборов для этой вкладки пока нет")).small().color(crate::theme::muted()));
        } else {
            ui.label(RichText::new(dism_rules::tr!("эта вкладка")).small().color(crate::theme::muted()));
            for path in files {
                if ui.button(title_of(&path)).clicked() {
                    action = Some(MenuAction::Load(path));
                    ui.close_menu();
                }
            }
        }
        ui.separator();
        if ui.button(dism_rules::tr!("Открыть папку с наборами")).clicked() {
            let dir = dir();
            let _ = std::process::Command::new("explorer").arg(&dir).spawn();
            ui.close_menu();
        }
    });
    action
}

/// Result of resolving a menu action for one tab.
pub enum Resolved {
    /// A section to apply to the tab.
    Apply(Section),
    /// Something to show in the status line.
    Say(String),
}

/// Turn a menu action into either a section to apply or a message.
///
/// Saving is done here because every tab produces the same kind of section:
/// ticks for what is marked, keeps for what must stay, values for settings.
pub fn resolve(action: MenuAction, tab: Tab, current: Section) -> Resolved {
    match action {
        MenuAction::SaveLocal(mode) => {
            let mut section = current;
            section.mode = mode;
            // A v3 section names its items by key, not by display name, so the
            // count has to include both: "(0 пунктов)" for a file with 151 keys
            // looked like the save had failed.
            let count = section.ticks.len() + section.keyed.len();
            let suffix = match mode {
                Mode::White => dism_rules::tr!(" белый"),
                Mode::Black => "",
            };
            let title = format!(
                "{} {}{}",
                tab.title(),
                now_text().replace([':', ' '], "-"),
                suffix
            );
            match save(&title, &Preset::single(section)) {
                Ok(path) => Resolved::Say(dism_rules::tf!("набор сохранён: {0} ({1} пунктов, {2})", format!("{:}", path.display()), format!("{:}", count), format!("{:}", mode.title()))),
                Err(e) => Resolved::Say(dism_rules::tf!("набор не сохранён: {0}", format!("{:}", e))),
            }
        }
        MenuAction::SaveGlobal => {
            Resolved::Say(dism_rules::tr!("набор для всего ПК сохраняется кнопкой «Пресеты ПК» сверху").to_string())
        }
        MenuAction::Load(path) => match load_preset(&path) {
            Ok(preset) => match preset.section(tab) {
                Some(section) => Resolved::Apply(section.clone()),
                None => Resolved::Say(dism_rules::tf!("в наборе «{0}» нет раздела для вкладки «{1}»", format!("{:}", title_of(&path)), format!("{:}", tab.title()))),
            },
            Err(e) => Resolved::Say(dism_rules::tf!("не удалось прочитать {0}: {1}", format!("{:}", path.display()), format!("{:}", e))),
        },
        MenuAction::Message(text) => Resolved::Say(text),
    }
}

/// What the global menu asked for.
#[derive(Debug, Clone)]
pub enum GlobalAction {
    Save,
    Load(PathBuf),
    /// Show what the preset would do and, after confirmation, run it.
    Execute(PathBuf),
    /// Open the picker with the sets that can be run.
    PickExecute,
    /// Open the picker of settings profiles saved by the second project.
    ImportProfile,
    Message(String),
}

/// «Пресеты ПК ▾»: the whole machine in one file, saved or applied from the top
/// bar where every tab is reachable.
pub fn global_menu_button(ui: &mut egui::Ui) -> Option<GlobalAction> {
    let mut action: Option<GlobalAction> = None;
    ui.menu_button(dism_rules::tr!("Наборы ПК"), |ui| {
        if ui
            .button(dism_rules::tr!("Сохранить весь ПК"))
            .on_hover_text(dism_rules::tr!("один файл: очистка, приложения, обновления, компоненты, программы и настройки"))
            .clicked()
        {
            action = Some(GlobalAction::Save);
            ui.close_menu();
        }
        ui.separator();
        let files = list_global();
        if files.is_empty() {
            ui.label(
                RichText::new(dism_rules::tr!("наборов для всего ПК пока нет"))
                    .small()
                    .color(crate::theme::muted()),
            );
        } else {
            for path in &files {
                if ui
                    .button(dism_rules::tf!("Загрузить: {0}", format!("{:}", title_of(path))))
                    .on_hover_text(dism_rules::tr!("только расставить отметки, ничего не запускать"))
                    .clicked()
                {
                    action = Some(GlobalAction::Load(path.clone()));
                    ui.close_menu();
                }
            }
            ui.separator();
            // A separate action on purpose: loading a set never starts work, and
            // running one is always an explicit choice with a preview. The list is
            // shown in its own window — a nested menu is hard to reach with a
            // keyboard and easy to miss with a mouse.
            if ui
                .button(dism_rules::tr!("Выполнить пресет ПК…"))
                .on_hover_text(dism_rules::tr!("показать шаги и запустить после подтверждения"))
                .clicked()
            {
                action = Some(GlobalAction::PickExecute);
                ui.close_menu();
            }
        }
        ui.separator();
        if ui
            .button(dism_rules::tr!("Импорт профиля Win-10-Tweaker…"))
            .on_hover_text(dism_rules::tr!("профиль .json: знакомые настройки станут набором, незнакомые — в отчёте"))
            .clicked()
        {
            action = Some(GlobalAction::ImportProfile);
            ui.close_menu();
        }
        if ui.button(dism_rules::tr!("Открыть папку с наборами")).clicked() {
            let dir = dir();
            let _ = std::process::Command::new("explorer").arg(&dir).spawn();
            ui.close_menu();
        }
    });
    action
}

/// Title shown in the menu: the file name without extension.
pub fn title_of(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(dism_rules::tr!("пресет"))
        .to_string()
}

/// Timestamp used in the file header and as the default preset name.
pub fn now_text() -> String {
    dism_rules::winapi::local_time_text()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_is_safe() {
        assert_eq!(file_name("Мой набор"), "Мой набор");
        assert_eq!(file_name("a/b:c*d"), "a_b_c_d");
        assert_eq!(file_name("   "), "пресет");
        assert_eq!(file_name("..."), "пресет");
    }

    #[test]
    fn v1_file_is_one_tab_of_ticks() {
        let text = format!("{HEADER}\n# вкладка: optimization\nСкрыть кнопку\nЧасы\n");
        let preset = parse(&text);
        assert_eq!(preset.sections.len(), 1);
        assert_eq!(preset.sections[0].tab, Tab::Optimization);
        assert_eq!(preset.sections[0].ticks.len(), 2);
        assert!(!preset.is_global());
    }

    #[test]
    fn v2_keeps_modes_values_and_global() {
        let text = "\
Dism+++ preset v2
# вкладка: global

[updates]
# режим: белый
- KB5011048
+ KB5072653

[optimization]
+ Группировка = При заполнении
";
        let preset = parse(text);
        assert!(preset.is_global());
        let updates = preset.section(Tab::Updates).expect("есть обновления");
        assert_eq!(updates.mode, Mode::White);
        assert_eq!(updates.keeps, vec!["KB5011048".to_string()]);
        assert_eq!(updates.ticks, vec!["KB5072653".to_string()]);
        // Белый список: неизвестное имя отмечается, известное «оставить» — нет.
        assert_eq!(updates.decides("KB5011048"), Some(false));
        assert_eq!(updates.decides("KB9999999"), Some(true));
        let opt = preset.section(Tab::Optimization).expect("есть настройки");
        assert_eq!(opt.value_of("Группировка"), Some("При заполнении"));
    }

    #[test]
    fn windows_settings_are_saved_by_their_stable_identifier() {
        let mut preset = Preset::default();
        {
            let section = preset.section_mut(Tab::Tweaks);
            section.ticks.push("PRIV-01".to_string());
            section.ticks.push("UI-11".to_string());
        }
        let text = render(&preset);
        assert!(text.contains("[tweaks]"), "{text}");
        assert!(text.contains("+ PRIV-01"), "{text}");
        let again = parse(&text);
        let section = again.section(Tab::Tweaks).expect("раздел настроек");
        assert_eq!(section.decides("PRIV-01"), Some(true));
        assert_eq!(section.decides("priv-01"), Some(true));
        assert_eq!(section.decides("UI-16"), None, "неотмеченное не трогается");
    }

    #[test]
    fn the_tweaks_tab_has_a_stable_slug() {
        assert_eq!(Tab::Tweaks.slug(), "tweaks");
        assert_eq!(Tab::from_slug("tweaks"), Some(Tab::Tweaks));
        assert_eq!(Tab::from_slug("Настройки Windows"), Some(Tab::Tweaks));
    }

    #[test]
    fn names_are_compared_without_case() {
        // A hand-written file usually has the wrong case for KB numbers.
        let text = "Dism+++ preset v2\n[updates]\n# режим: белый\n- kb5011048\n";
        let preset = parse(text);
        let section = preset.section(Tab::Updates).expect("раздел обновлений");
        assert_eq!(section.decides("KB5011048"), Some(false));
        assert_eq!(section.decides("kb5011048"), Some(false));
        // Unknown rows are still decided by the white list itself.
        assert_eq!(section.decides("KB9999999"), Some(true));
    }

    #[test]
    fn unknown_section_is_ignored_not_applied_to_cleanup() {
        let text = "Dism+++ preset v2\n[updatse]\n# режим: белый\n- KB5011048\n";
        let preset = parse(text);
        assert!(preset.sections.is_empty(), "чужая вкладка: {:?}", preset.sections);
        assert_eq!(preset.unknown_sections, vec!["updatse".to_string()]);
    }

    #[test]
    fn a_known_section_after_an_unknown_one_still_loads() {
        let text = "Dism+++ preset v2\n[updatse]\n- KB1\n[updates]\n+ KB2\n";
        let preset = parse(text);
        let section = preset.section(Tab::Updates).expect("второй раздел должен читаться");
        assert_eq!(section.ticks, vec!["KB2".to_string()]);
        assert_eq!(preset.unknown_sections, vec!["updatse".to_string()]);
    }
    #[test]
    fn black_list_leaves_unknown_items_alone() {
        let mut section = Section::new(Tab::Programs);
        section.ticks.push("A".into());
        assert_eq!(section.decides("A"), Some(true));
        assert_eq!(section.decides("B"), None);
    }

    #[test]
    fn v3_round_trip_keeps_keys_labels_and_modes() {
        let mut preset = Preset::default();
        {
            let section = preset.section_mut(Tab::Programs);
            section.keyed.push(KeyedEntry {
                key: r"program:HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{6F32}".into(),
                ticked: true,
                label: "7-Zip 20.00 alpha (x64)".into(),
            });
            section.keyed.push(KeyedEntry {
                key: r"program:HKCU\Software\Vendor\Uninstall\X".into(),
                ticked: false,
                label: "Лишняя программа".into(),
            });
        }
        {
            let section = preset.section_mut(Tab::Appx);
            section.keyed.push(KeyedEntry {
                key: "appx:Microsoft.SkypeApp_kzf8qxf38zg5c".into(),
                ticked: true,
                label: "Skype".into(),
            });
        }
        let text = render(&preset);
        assert!(text.starts_with(HEADER), "{text}");
        // The human name travels as a comment, not as the identity.
        assert!(text.contains("# 7-Zip 20.00 alpha (x64)"), "{text}");
        let back = parse(&text);
        let programs = back.section(Tab::Programs).expect("программы");
        assert_eq!(programs.keyed.len(), 2);
        assert!(programs.keyed[0].ticked);
        assert_eq!(programs.keyed[0].label, "7-Zip 20.00 alpha (x64)");
        assert!(!programs.keyed[1].ticked);
        assert_eq!(programs.keyed[1].label, "Лишняя программа");
        assert_eq!(programs.decides_key(&programs.keyed[0].key), Some(true));
        assert_eq!(programs.decides_key(&programs.keyed[1].key), Some(false));
        // A black list says nothing about a target it does not mention.
        assert_eq!(programs.decides_key(r"program:HKLM\Other"), None);
        let appx = back.section(Tab::Appx).expect("appx");
        assert_eq!(appx.keyed[0].label, "Skype");
        // Keys are compared without case, like names.
        assert_eq!(
            appx.decides_key("APPX:Microsoft.SkypeApp_kzf8qxf38zg5c"),
            Some(true)
        );
        // A provisioned package is a different kind of target.
        assert_eq!(appx.decides_key("appx-prov:Microsoft.SkypeApp"), None);
    }

    #[test]
    fn keyed_and_legacy_lines_live_together() {
        let text = "Dism+++ preset v3\n[programs]\n+ program:HKLM\\X  # Имя\n+ Старое имя\n";
        let preset = parse(text);
        let section = preset.section(Tab::Programs).expect("программы");
        assert_eq!(section.keyed.len(), 1);
        assert_eq!(section.keyed[0].label, "Имя");
        assert_eq!(section.ticks, vec!["Старое имя".to_string()]);
    }

    #[test]
    fn a_v2_file_is_read_and_left_untouched() {
        let text = "Dism+++ preset v2\n[programs]\n# режим: черный\n+ 7-Zip\n- Arduino\n";
        let path = temp_file("v2", text);
        let preset = load_preset(&path).expect("v2 читается");
        let section = preset.section(Tab::Programs).expect("программы");
        assert_eq!(section.ticks, vec!["7-Zip".to_string()]);
        assert_eq!(section.keeps, vec!["Arduino".to_string()]);
        assert!(!section.has_keys(), "у старого файла ключей быть не может");
        assert_eq!(
            fs::read_to_string(&path).expect("прочитать"),
            text,
            "загрузка не переписывает файл"
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn a_newer_preset_version_is_refused() {
        let path = temp_file("v9", "Dism+++ preset v9\n[programs]\n+ X\n");
        let error = load_preset(&path)
            .expect_err("v9 не поддерживается")
            .to_string();
        assert!(error.contains("v9"), "{error}");
        assert!(error.contains("обновите"), "{error}");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn an_oversized_preset_is_refused() {
        let mut text = String::from("Dism+++ preset v3\n[programs]\n");
        while text.len() as u64 <= MAX_BYTES {
            text.push_str("+ программа с длинным названием\n");
        }
        let path = temp_file("big", &text);
        let error = load_preset(&path)
            .expect_err("большой файл не читается")
            .to_string();
        assert!(error.contains("КиБ"), "{error}");
        let _ = fs::remove_file(&path);
    }

    fn temp_file(name: &str, text: &str) -> PathBuf {
        // Inside the build folder: %TEMP% on this machine can be on a drive the
        // test process may not write to.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
        fs::create_dir_all(&dir).expect("папка для временных файлов");
        let path = dir.join(format!("preset-{}-{name}.txt", std::process::id()));
        fs::write(&path, text).expect("временный файл");
        path
    }

    #[test]
    fn rendered_file_reads_back() {
        let mut preset = Preset::default();
        {
            let section = preset.section_mut(Tab::Updates);
            section.mode = Mode::White;
            section.keeps.push("KB5011048".into());
            section.ticks.push("KB5072653".into());
        }
        {
            let section = preset.section_mut(Tab::Optimization);
            section
                .values
                .push(("Скрыть кнопку".into(), "включено".into()));
            section.ticks.push("Скрыть кнопку".into());
        }
        let text = render(&preset);
        let back = parse(&text);
        assert!(back.is_global());
        let updates = back.section(Tab::Updates).expect("обновления");
        assert_eq!(updates.mode, Mode::White);
        assert_eq!(updates.keeps, vec!["KB5011048".to_string()]);
        assert_eq!(updates.ticks, vec!["KB5072653".to_string()]);
        let opt = back.section(Tab::Optimization).expect("оптимизация");
        assert_eq!(opt.values.len(), 1);
        assert_eq!(opt.value_of("Скрыть кнопку"), Some("включено"));
    }
}
