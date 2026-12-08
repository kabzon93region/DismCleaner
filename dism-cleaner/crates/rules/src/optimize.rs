//! System optimization settings (`<SystemOptimization>` in `Data.xml`).
//!
//! A setting is either a check box or a combo box. Each stores, for the current
//! user and for the default profile:
//!
//! * a condition that tells whether the box is ticked (`<State><Applicable>`),
//! * the actions for ticking and unticking (`<True>` / `<False>`),
//! * or, for a combo box, one `<Dropdown>` per choice with its own condition and
//!   actions.
//!
//! The engine only reads state and builds action lists; running the actions goes
//! through the same `actions::run` as the cleanup engine, so both share the
//! registry, service and Explorer-notify code paths.

use crate::actions::{self, Ctx, Outcome};
use crate::cond::{self, SysProbe};
use crate::model::{Action, OptItem, OptKind, OptSet};

/// What the program shows as the current value of a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptValue {
    /// Check box: ticked or not.
    Bool(bool),
    /// Combo box: index of the chosen option.
    Choice(usize),
    /// Nothing matched — usually means "not configured / system default".
    Unknown,
}

/// Should this setting be shown at all on this system.
pub fn available(item: &OptItem, probe: &dyn SysProbe) -> bool {
    item.applicable
        .as_ref()
        .map(|c| cond::eval(c, probe))
        .unwrap_or(true)
}

/// Current value of a setting.
pub fn current(item: &OptItem, probe: &dyn SysProbe) -> OptValue {
    read_set(&item.current, item.kind, probe)
}

/// Current value in the default user profile.
pub fn current_default(item: &OptItem, probe: &dyn SysProbe) -> Option<OptValue> {
    item.default.as_ref().map(|s| read_set(s, item.kind, probe))
}

fn read_set(set: &OptSet, kind: OptKind, probe: &dyn SysProbe) -> OptValue {
    match kind {
        OptKind::CheckBox => match &set.state {
            Some(cond) => OptValue::Bool(cond::eval(cond, probe)),
            None => OptValue::Unknown,
        },
        OptKind::Combo => {
            for (index, option) in set.options.iter().enumerate() {
                if option
                    .applicable
                    .as_ref()
                    .map(|c| cond::eval(c, probe))
                    .unwrap_or(false)
                {
                    return OptValue::Choice(index);
                }
            }
            OptValue::Unknown
        }
    }
}

/// Actions that move a setting to `value`.
///
/// `default_profile` applies the `<Default>` block (new user accounts) instead of
/// the current user's values.
pub fn plan(item: &OptItem, value: OptValue, default_profile: bool) -> Vec<Action> {
    let set = if default_profile {
        item.default.as_ref().unwrap_or(&item.current)
    } else {
        &item.current
    };
    match value {
        OptValue::Bool(true) => set.on.clone(),
        OptValue::Bool(false) => set.off.clone(),
        OptValue::Choice(index) => set
            .options
            .get(index)
            .map(|o| o.actions.clone())
            .unwrap_or_default(),
        OptValue::Unknown => Vec::new(),
    }
}

/// Run a list of actions for real.
pub fn apply(actions: &[Action], ctx: &Ctx) -> Outcome {
    let mut out = Outcome::default();
    for action in actions {
        let o = actions::run(action, ctx, false);
        actions::merge(&mut out, o);
    }
    out
}

/// Text from a preset back to the value it describes.
///
/// Presets store what the user saw ("включено", "При заполнении"), and the file
/// may be hand-edited, so the text is parsed strictly: anything not recognised
/// returns `None` and the caller reports it instead of guessing.
pub fn value_from_text(item: &OptItem, text: &str) -> Option<OptValue> {
    let text = text.trim();
    match item.kind {
        OptKind::CheckBox => match text.to_lowercase().as_str() {
            "включено" | "да" | "1" | "on" | "true" => Some(OptValue::Bool(true)),
            "выключено" | "нет" | "0" | "off" | "false" => Some(OptValue::Bool(false)),
            _ => None,
        },
        OptKind::Combo => item
            .current
            .options
            .iter()
            .position(|o| o.name.eq_ignore_ascii_case(text))
            .map(OptValue::Choice),
    }
}

/// Short human description of a value, for logs and the UI.
pub fn describe(item: &OptItem, value: OptValue) -> String {
    match (item.kind, value) {
        (OptKind::CheckBox, OptValue::Bool(true)) => crate::tr!("включено").to_string(),
        (OptKind::CheckBox, OptValue::Bool(false)) => crate::tr!("выключено").to_string(),
        (OptKind::Combo, OptValue::Choice(i)) => item
            .current
            .options
            .get(i)
            .map(|o| o.name.clone())
            .unwrap_or_else(|| crate::tf!("вариант {0}", format!("{:}", i))),
        _ => crate::tr!("не определено").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cond::MockProbe;
    use crate::model::{Cmp, Cond};

    fn probe_with(value: u32) -> MockProbe {
        let mut p = MockProbe::default();
        p.reg.push((
            "HKEY_CURRENT_USER\\SOFTWARE\\Test".to_string(),
            Some("Flag".to_string()),
            4,
            value.to_string(),
        ));
        p
    }

    fn check_box_item() -> OptItem {
        let key = "HKEY_CURRENT_USER\\SOFTWARE\\Test";
        OptItem {
            name_key: "Test".into(),
            name: "Тест".into(),
            kind: OptKind::CheckBox,
            applicable: None,
            current: OptSet {
                state: Some(Cond::RegExist {
                    key: key.into(),
                    value: Some("Flag".into()),
                    ty: Some("REG_DWORD".into()),
                    data: Some("1".into()),
                }),
                on: vec![Action::RegWrite {
                    key: key.into(),
                    ty: None,
                    value: Some("Flag".into()),
                    data: Some("1".into()),
                    op: crate::model::RegOp::Set,
                    default: None,
                    wow64: false,
                }],
                off: vec![Action::RegWrite {
                    key: key.into(),
                    ty: None,
                    value: Some("Flag".into()),
                    data: Some("0".into()),
                    op: crate::model::RegOp::Set,
                    default: None,
                    wow64: false,
                }],
                options: Vec::new(),
            },
            default: None,
        }
    }

    fn combo_item() -> OptItem {
        let key = "HKEY_CURRENT_USER\\SOFTWARE\\Test";
        OptItem {
            name_key: "Mode".into(),
            name: "Режим".into(),
            kind: OptKind::Combo,
            applicable: Some(Cond::OsVersion(Cmp::Ge, crate::model::Ver([10, 0, 0, 0]))),
            current: OptSet {
                state: None,
                on: Vec::new(),
                off: Vec::new(),
                options: vec![
                    crate::model::OptOption {
                        name: "Первый".into(),
                        applicable: Some(Cond::RegExist {
                            key: key.into(),
                            value: Some("Mode".into()),
                            ty: Some("REG_DWORD".into()),
                            data: Some("0".into()),
                        }),
                        actions: Vec::new(),
                    },
                    crate::model::OptOption {
                        name: "Второй".into(),
                        applicable: Some(Cond::RegExist {
                            key: key.into(),
                            value: Some("Mode".into()),
                            ty: Some("REG_DWORD".into()),
                            data: Some("1".into()),
                        }),
                        actions: Vec::new(),
                    },
                ],
            },
            default: None,
        }
    }

    #[test]
    fn reads_checkbox_state() {
        let item = check_box_item();
        assert_eq!(current(&item, &probe_with(0)), OptValue::Bool(false));
        assert_eq!(current(&item, &probe_with(1)), OptValue::Bool(true));
    }

    #[test]
    fn reads_combo_choice() {
        let item = combo_item();
        let mut p = MockProbe::default();
        p.version = crate::model::Ver([10, 0, 19045, 0]);
        assert_eq!(current(&item, &p), OptValue::Unknown);
        p.reg.push((
            "HKEY_CURRENT_USER\\SOFTWARE\\Test".to_string(),
            Some("Mode".to_string()),
            4,
            "1".to_string(),
        ));
        assert_eq!(current(&item, &p), OptValue::Choice(1));
    }

    #[test]
    fn plans_on_and_off_actions() {
        let item = check_box_item();
        assert_eq!(plan(&item, OptValue::Bool(true), false).len(), 1);
        assert_eq!(plan(&item, OptValue::Bool(false), false).len(), 1);
        assert!(plan(&item, OptValue::Unknown, false).is_empty());
        // A combo without a default block falls back to the current one.
        assert!(plan(&combo_item(), OptValue::Choice(0), true).is_empty());
    }

    #[test]
    fn respects_applicability() {
        let item = combo_item();
        let mut old = MockProbe::default();
        old.version = crate::model::Ver([6, 1, 7601, 0]);
        assert!(!available(&item, &old));
        let mut modern = MockProbe::default();
        modern.version = crate::model::Ver([10, 0, 19045, 0]);
        assert!(available(&item, &modern));
    }

    #[test]
    fn describes_values() {
        let item = check_box_item();
        assert_eq!(describe(&item, OptValue::Bool(true)), "включено");
        assert_eq!(describe(&item, OptValue::Bool(false)), "выключено");
        assert_eq!(describe(&item, OptValue::Unknown), "не определено");
        let combo = combo_item();
        assert_eq!(describe(&combo, OptValue::Choice(0)), "Первый");
    }
}
