//! The one confirmation window used by every action that changes the machine.
//!
//! Four tabs used to draw their own `egui::Window` with their own buttons, so
//! Escape closed some of them and not others, a click could reach the list
//! underneath, and the order of the buttons differed. This module is the single
//! place that decides what such a window looks like and when it answers.
//!
//! Two rules make it safe:
//!
//! * the dialog is built from a frozen snapshot ([`Dialog`] owns its text), so
//!   what the user reads is exactly what the confirmed action will do;
//! * closing the window — Escape, the cross, or a click on the dimmed backdrop —
//!   means *cancel*, never "yes". The confirm button is disabled unless the
//!   caller says the action is possible at all.
//!
//! The window is modal: input outside it does not reach the list behind it.

use eframe::egui::{self, Color32, RichText};

/// Everything the window says, already turned into text.
///
/// Owned on purpose: the caller builds it once from a frozen snapshot and is
/// free to change its own state afterwards without changing the question.
#[derive(Clone, Debug, Default)]
pub struct Dialog {
    /// Window caption, e.g. «Подтверждение».
    pub title: String,
    /// The question itself, e.g. «Удалить 3 программы?».
    pub headline: String,
    /// Small factual lines under the question: counts, sizes, disk split.
    pub facts: Vec<String>,
    /// The exact objects the action will touch, one per line.
    pub targets: Vec<String>,
    /// How many more targets exist but are not listed.
    pub hidden_targets: usize,
    /// Lines shown in the colour of warning.
    pub warnings: Vec<String>,
    /// Quiet footnote: what cannot be undone, what happens afterwards.
    pub note: Option<String>,
    /// Text of the confirm button («Очистить», «Удалить (3)», «Показать»).
    pub confirm_label: String,
    /// Is the action possible at all? A disabled button cannot be pressed.
    pub confirm_enabled: bool,
}

impl Dialog {
    /// A dialog with a caption, a question and a confirm button label.
    pub fn new(
        title: impl Into<String>,
        headline: impl Into<String>,
        confirm_label: impl Into<String>,
    ) -> Dialog {
        Dialog {
            title: title.into(),
            headline: headline.into(),
            confirm_label: confirm_label.into(),
            confirm_enabled: true,
            ..Dialog::default()
        }
    }

    pub fn fact(mut self, text: impl Into<String>) -> Dialog {
        self.facts.push(text.into());
        self
    }

    pub fn target(mut self, text: impl Into<String>) -> Dialog {
        self.targets.push(text.into());
        self
    }

    pub fn warning(mut self, text: impl Into<String>) -> Dialog {
        self.warnings.push(text.into());
        self
    }

    pub fn note(mut self, text: impl Into<String>) -> Dialog {
        self.note = Some(text.into());
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Dialog {
        self.confirm_enabled = enabled;
        self
    }

    /// Everything a person reads, for tests and for the log.
    pub fn text(&self) -> String {
        let mut text = format!("{}\n{}", self.title, self.headline);
        for fact in &self.facts {
            text.push('\n');
            text.push_str(fact);
        }
        for target in &self.targets {
            text.push('\n');
            text.push_str(target);
        }
        if self.hidden_targets > 0 {
            text.push_str(&dism_rules::tf!("\n…и ещё {0}", format!("{:}", self.hidden_targets)));
        }
        for warning in &self.warnings {
            text.push('\n');
            text.push_str(warning);
        }
        if let Some(note) = &self.note {
            text.push('\n');
            text.push_str(note);
        }
        text
    }
}

/// How the window was closed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    /// The confirm button was pressed.
    Confirmed,
    /// Escape, the cross, the backdrop, or the cancel button.
    Cancelled,
}

/// Decide the outcome from the three ways the window can end.
///
/// Kept as a plain function so the dangerous case — «the user closed it and we
/// started anyway» — is a test, not a hope. Cancel wins over confirm: two
/// contradictory clicks in one frame must not run the action.
pub fn resolve(
    confirm_clicked: bool,
    cancel_clicked: bool,
    closed: bool,
    confirm_enabled: bool,
) -> Option<Answer> {
    if cancel_clicked || closed {
        return Some(Answer::Cancelled);
    }
    if confirm_clicked {
        return if confirm_enabled {
            Some(Answer::Confirmed)
        } else {
            None
        };
    }
    None
}

/// Show the window. `None` means it is still open.
pub fn ask(ctx: &egui::Context, dialog: &Dialog) -> Option<Answer> {
    ask_with(ctx, dialog, |_| {})
}

/// Show the window with extra caller-drawn content above the buttons.
pub fn ask_with(
    ctx: &egui::Context,
    dialog: &Dialog,
    extra: impl FnOnce(&mut egui::Ui),
) -> Option<Answer> {
    let mut confirmed = false;
    let mut cancelled = false;
    let response = egui::Modal::new(egui::Id::new(("confirm-dialog", &dialog.title))).show(
        ctx,
        |ui| {
            // Long target lists must scroll, not stretch the window off screen.
            ui.set_max_width(560.0);
            // A modal has no title bar, so the caption is drawn as its first line.
            ui.label(RichText::new(&dialog.title).small().color(crate::theme::muted()));
            ui.label(RichText::new(&dialog.headline).strong());
            for fact in &dialog.facts {
                ui.label(RichText::new(fact).small());
            }
            if !dialog.targets.is_empty() {
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("confirm-targets")
                    .max_height(160.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for target in &dialog.targets {
                            ui.label(RichText::new(target).monospace().small());
                        }
                    });
                if dialog.hidden_targets > 0 {
                    ui.label(
                        RichText::new(dism_rules::tf!("…и ещё {0}", format!("{:}", dialog.hidden_targets)))
                            .small()
                            .color(crate::theme::muted()),
                    );
                }
            }
            if !dialog.warnings.is_empty() {
                ui.add_space(6.0);
                for warning in &dialog.warnings {
                    ui.label(RichText::new(warning).color(crate::theme::current().warn));
                }
            }
            extra(ui);
            if let Some(note) = &dialog.note {
                ui.add_space(4.0);
                ui.label(RichText::new(note).small().color(crate::theme::muted()));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                // Cancel comes first and holds the focus while nothing else has
                // it: pressing Enter then cancels, it never starts the action.
                let cancel = ui.button(dism_rules::tr!("Отмена"));
                if ui.memory(|memory| memory.focused().is_none()) {
                    cancel.request_focus();
                }
                if cancel.clicked() {
                    cancelled = true;
                }
                let confirm = ui.add_enabled(
                    dialog.confirm_enabled,
                    egui::Button::new(RichText::new(&dialog.confirm_label).strong()),
                );
                if confirm.clicked() {
                    confirmed = true;
                }
            });
        },
    );
    resolve(
        confirmed,
        cancelled,
        response.should_close(),
        dialog.confirm_enabled,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_window_is_cancel_not_confirm() {
        assert_eq!(resolve(false, false, true, true), Some(Answer::Cancelled));
    }

    #[test]
    fn cancel_wins_over_a_simultaneous_confirm() {
        assert_eq!(resolve(true, true, false, true), Some(Answer::Cancelled));
    }

    #[test]
    fn escape_consumed_by_the_cancel_button_does_not_start_the_action() {
        // Escape closes the modal, which is the same path as the cross.
        assert_eq!(resolve(false, false, true, true), Some(Answer::Cancelled));
    }

    #[test]
    fn a_disabled_confirm_button_never_confirms() {
        assert_eq!(resolve(true, false, false, false), None);
        assert_eq!(resolve(true, false, false, true), Some(Answer::Confirmed));
    }

    #[test]
    fn nothing_happens_while_the_window_is_open() {
        assert_eq!(resolve(false, false, false, true), None);
    }

    #[test]
    fn the_dialog_owns_what_it_shows() {
        // The caller keeps (and may change) its own list; the question must not
        // change with it, otherwise the confirmed action and the shown list
        // could differ.
        let mut source = vec!["Устаревшие файлы".to_string()];
        let dialog = Dialog::new("Подтверждение", "Очистить?", "Очистить")
            .target(source[0].clone());
        source[0] = "Совсем другое правило".to_string();
        source.push("Новое правило".to_string());
        let text = dialog.text();
        assert!(text.contains("Устаревшие файлы"), "{text}");
        assert!(!text.contains("Совсем другое правило"), "{text}");
        assert!(!text.contains("Новое правило"), "{text}");
    }

    #[test]
    fn a_dialog_reports_what_it_hides() {
        let dialog = Dialog::new("Подтверждение", "Удалить?", "Удалить")
            .target("первый")
            .target("второй");
        let mut dialog = dialog;
        dialog.hidden_targets = 3;
        let text = dialog.text();
        assert!(text.contains("первый"));
        assert!(text.contains("…и ещё 3"), "{text}");
    }
}
