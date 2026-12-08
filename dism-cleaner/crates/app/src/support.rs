//! Voluntary support of the project: the window, its plaque and the countdown.
//!
//! The program is free and stays free: nothing here unlocks a feature, nothing is
//! checked or sent, and skipping the window changes nothing. The window exists
//! because people asked how to say thank you, so it is a thank-you, not a gate.
//!
//! Two entry points:
//!
//! * [`show`] draws the window; used directly from the top bar, with no countdown.
//! * [`Gate`] holds a change that the user confirmed but that must not start
//!   until the window has been shown for [`COUNTDOWN_SECS`] and «ОК» pressed.
//!   Every tab that changes the machine calls [`drive`] once per frame and starts
//!   its job only on [`GateResult::Allowed`]; closing the window means "not now",
//!   never "yes".
//!
//! The plaque is drawn by this program itself (rounded card, heart, two lines of
//! text), so there is no third-party artwork to license and nothing to download.

use eframe::egui::{self, Align2, Color32, FontId, RichText, Stroke, StrokeKind};

/// Fixed support address. Only this constant reaches the browser.
pub const URL: &str = "https://www.donationalerts.com/r/kabzon93region";

/// How long «ОК» stays unavailable, in seconds. Long enough to read the text,
/// short enough not to be in the way.
pub const COUNTDOWN_SECS: f64 = 5.0;

/// How many whole seconds of the countdown are left (0 when it is over).
pub fn remaining_seconds(elapsed: f64) -> u32 {
    let left = COUNTDOWN_SECS - elapsed.max(0.0);
    if left <= 0.0 {
        0
    } else {
        left.ceil() as u32
    }
}

/// May «ОК» be pressed yet?
pub fn ready(elapsed: f64) -> bool {
    elapsed.max(0.0) >= COUNTDOWN_SECS
}

/// A change waiting behind the support window.
#[derive(Clone, Copy, Debug, Default)]
pub struct Gate {
    started: Option<f64>,
}

impl Gate {
    /// Start waiting: remember when the window appeared.
    pub fn begin(&mut self, now: f64) {
        self.started = Some(now);
    }

    /// Is a change waiting right now?
    pub fn active(&self) -> bool {
        self.started.is_some()
    }

    /// Forget the waiting change.
    pub fn clear(&mut self) {
        self.started = None;
    }

    #[cfg(test)]
    fn started_at(&self) -> Option<f64> {
        self.started
    }
}

/// What the caller should do with its waiting change.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GateResult {
    /// Window is open; keep drawing.
    Pending,
    /// «ОК» pressed after the countdown: run the change once.
    Allowed,
    /// Closed, cancelled or never started: do nothing.
    Cancelled,
}

/// Draw the support window for a waiting change.
pub fn drive(ctx: &egui::Context, gate: &mut Gate) -> GateResult {
    let Some(started) = gate.started else {
        return GateResult::Cancelled;
    };
    let now = ctx.input(|i| i.time);
    match show(ctx, Some(started), now) {
        Some(true) => {
            gate.started = None;
            GateResult::Allowed
        }
        Some(false) => {
            gate.started = None;
            GateResult::Cancelled
        }
        None => GateResult::Pending,
    }
}

/// Outcome of one frame of a gate holding a confirmed action.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GateStep<T> {
    /// The window is open; keep drawing and do nothing.
    Pending,
    /// «ОК» after the countdown: run this action now, exactly once.
    Allowed(T),
    /// Closed or cancelled: forget the action.
    Cancelled,
}

/// One frame of a gate: draw the window and report what to do with `pending`.
///
/// The value is taken out of `pending` only on [`GateStep::Allowed`], so a second
/// frame cannot start the same action twice.
pub fn step_gate<T>(
    ctx: &egui::Context,
    gate: &mut Gate,
    pending: &mut Option<T>,
) -> GateStep<T> {
    if !gate.active() {
        return GateStep::Pending;
    }
    match drive(ctx, gate) {
        GateResult::Allowed => match pending.take() {
            Some(value) => GateStep::Allowed(value),
            None => GateStep::Cancelled,
        },
        GateResult::Cancelled => {
            *pending = None;
            GateStep::Cancelled
        }
        GateResult::Pending => GateStep::Pending,
    }
}

/// Draw the support window.
///
/// `started` is the moment the window appeared; `None` means "no countdown" (the
/// window opened from the menu and may be closed at any time). Returns `Some(true)`
/// when «ОК» was pressed, `Some(false)` when it was closed, `None` while it is open.
pub fn show(ctx: &egui::Context, started: Option<f64>, now: f64) -> Option<bool> {
    let elapsed = started.map(|at| (now - at).max(0.0));
    let ready = elapsed.map(ready).unwrap_or(true);
    if elapsed.is_some() && !ready {
        // egui redraws only on input by default: without this the counter would
        // freeze at «5» and the button would look locked forever.
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    let mut answer: Option<bool> = None;
    let mut open_url = false;
    let mut copy = false;

    let response = egui::Modal::new(egui::Id::new("support-window")).show(ctx, |ui| {
        ui.set_max_width(430.0);
        ui.label(RichText::new(dism_rules::tr!("Поддержать проект")).small().color(crate::theme::muted()));
        ui.label(
            RichText::new(
                dism_rules::tr!("Если программа вам понравилась, можете поддержать её развитие. Это добровольно: все функции бесплатны."),
            ),
        );
        ui.add_space(8.0);
        if plaque(ui).clicked() {
            open_url = true;
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.link(dism_rules::tr!("Открыть страницу поддержки")).clicked() {
                open_url = true;
            }
            if ui.button(dism_rules::tr!("Скопировать ссылку")).clicked() {
                copy = true;
            }
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            // Cancel first and focused while nothing else is: Enter must not
            // launch the action, and closing always means "not now".
            let cancel = ui.button(dism_rules::tr!("Отмена"));
            if ui.memory(|memory| memory.focused().is_none()) {
                cancel.request_focus();
            }
            if cancel.clicked() {
                answer = Some(false);
            }
            let label = match elapsed {
                Some(elapsed) if !ready => {
                    dism_rules::tf!("ОК ({0})", format!("{:}", remaining_seconds(elapsed)))
                }
                _ => dism_rules::tr!("ОК").to_string(),
            };
            if ui
                .add_enabled(ready, egui::Button::new(RichText::new(label).strong()))
                .clicked()
            {
                answer = Some(true);
            }
        });
        if let Some(elapsed) = elapsed {
            if !ready {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(dism_rules::tf!("Кнопка «ОК» станет доступна через {0} с.", format!("{:}", remaining_seconds(elapsed))))
                    .small()
                    .color(crate::theme::muted()),
                );
            }
        }
    });
    if copy {
        ctx.copy_text(URL.to_string());
    }
    if open_url {
        // A browser failure must not block «ОК»: the address is also in the text.
        let _ = dism_rules::winapi::open_web_page(URL);
    }
    if answer.is_some() {
        return answer;
    }
    if response.should_close() {
        return Some(false);
    }
    None
}

/// The clickable support plaque: a rounded card with a heart and two lines.
///
/// Drawn with the painter on purpose — an original picture made by the program,
/// nothing to download and nothing to license.
fn plaque(ui: &mut egui::Ui) -> egui::Response {
    let size = egui::vec2(310.0, 84.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hovered = response.hovered();
    let background = if hovered {
        Color32::from_rgb(150, 42, 62)
    } else {
        Color32::from_rgb(116, 30, 48)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 12.0, background);
    painter.rect_stroke(
        rect,
        12.0,
        Stroke::new(1.5_f32, Color32::from_rgb(232, 128, 146)),
        StrokeKind::Inside,
    );
    // A heart: two circles and a triangle. Small enough not to look like a logo.
    let colour = Color32::from_rgb(245, 130, 150);
    let center = egui::pos2(rect.left() + 44.0, rect.center().y - 2.0);
    let radius = 8.0;
    painter.circle_filled(egui::pos2(center.x - radius, center.y - radius * 0.35), radius, colour);
    painter.circle_filled(egui::pos2(center.x + radius, center.y - radius * 0.35), radius, colour);
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(center.x - radius * 2.0 + 1.0, center.y - radius * 0.15),
            egui::pos2(center.x + radius * 2.0 - 1.0, center.y - radius * 0.15),
            egui::pos2(center.x, center.y + radius * 2.1),
        ],
        colour,
        Stroke::NONE,
    ));
    painter.text(
        egui::pos2(rect.left() + 96.0, rect.center().y - 11.0),
        Align2::LEFT_CENTER,
        dism_rules::tr!("Поддержать проект"),
        FontId::proportional(17.0),
        Color32::WHITE,
    );
    painter.text(
        egui::pos2(rect.left() + 96.0, rect.center().y + 12.0),
        Align2::LEFT_CENTER,
        dism_rules::tr!("DonationAlerts · откроется браузер"),
        FontId::proportional(crate::app::FONT_MIN),
        Color32::from_rgb(238, 200, 210),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_is_locked_for_the_whole_five_seconds() {
        assert!(!ready(0.0));
        assert!(!ready(4.999));
        assert_eq!(remaining_seconds(0.0), 5);
        assert_eq!(remaining_seconds(0.999), 5);
        assert_eq!(remaining_seconds(4.2), 1);
    }

    #[test]
    fn the_button_unlocks_exactly_at_five_seconds() {
        assert!(ready(COUNTDOWN_SECS));
        assert!(ready(6.5));
        assert_eq!(remaining_seconds(5.0), 0);
        assert_eq!(remaining_seconds(9.0), 0);
    }

    #[test]
    fn a_clock_that_jumps_backwards_does_not_unlock_early() {
        // The window appeared "in the future" (clock change): treat as just opened.
        assert!(!ready(-3.0));
        assert_eq!(remaining_seconds(-3.0), 5);
    }

    #[test]
    fn a_gate_waits_only_after_it_was_started() {
        let mut gate = Gate::default();
        assert!(!gate.active());
        assert_eq!(gate.started_at(), None);
        gate.begin(100.0);
        assert!(gate.active());
        gate.clear();
        assert!(!gate.active());
    }

    #[test]
    fn the_support_address_is_fixed_and_secure() {
        assert!(URL.starts_with("https://"));
        assert!(URL.contains("donationalerts.com"));
    }
}
