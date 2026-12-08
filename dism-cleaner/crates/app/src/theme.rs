//! Interface theme: a manual dark/light switch and one readable colour palette.
//!
//! egui ships two ready-made visual styles, but the program used neither on
//! purpose: the window followed the Windows theme, so a dark interface could
//! not be turned on while Windows itself was light. The palette below also
//! replaces the faint grey the old screens inherited from egui defaults: the
//! same semantic colour is picked for the dark and the light background, so a
//! status, a hint or a description stays readable in both.
//!
//! The choice is stored in `settings.ini` (`theme=system|light|dark`) and
//! applied at once, unlike the interface language, which needs a restart.

use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{
    self, style::Selection, Color32, Stroke, Style, Theme, ThemePreference, Visuals,
};

/// Which theme the user picked in the settings window.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemeChoice {
    /// Follow the Windows setting (the previous behaviour).
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub fn from_code(code: &str) -> ThemeChoice {
        match code.trim().to_ascii_lowercase().as_str() {
            "light" => ThemeChoice::Light,
            "dark" => ThemeChoice::Dark,
            _ => ThemeChoice::System,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::System => dism_rules::tr!("Как в Windows"),
            ThemeChoice::Light => dism_rules::tr!("Светлая"),
            ThemeChoice::Dark => dism_rules::tr!("Тёмная"),
        }
    }
}

/// Is the dark palette active right now?
///
/// Kept in a process-wide flag because the hand-painted rows and details panes
/// ask for a colour without carrying `Visuals` through every helper. The flag is
/// refreshed once per frame from the active style, so a system theme change is
/// picked up even when the user did not open the settings window.
static DARK: AtomicBool = AtomicBool::new(true);

pub fn refresh(visuals: &Visuals) {
    DARK.store(visuals.dark_mode, Ordering::Relaxed);
}

pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

/// Secondary text: descriptions, hints, «где ищет», group labels.
///
/// This is deliberately brighter than egui's `.weak()` (which mixes the text
/// with the background 50/50 and was the reason grey went unreadable).
pub fn muted() -> Color32 {
    if is_dark() {
        Color32::from_rgb(194, 201, 212)
    } else {
        Color32::from_rgb(63, 71, 84)
    }
}

/// Even quieter text, still above the readable contrast threshold.
pub fn faint() -> Color32 {
    if is_dark() {
        Color32::from_rgb(152, 161, 174)
    } else {
        Color32::from_rgb(94, 102, 116)
    }
}

/// A semantic colour set for one background. `accent` is for text and thin
/// strokes, `accent_fill` is for filled check boxes and selection bands where
/// the mark on top is white.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub danger: Color32,
    /// Fill of a destructive button and the text on it.
    pub danger_fill: Color32,
    pub on_danger: Color32,
    /// Fill of a "different value" marker (amber) and the mark on it.
    pub warn_fill: Color32,
    pub on_warn: Color32,
    pub info: Color32,
    pub accent: Color32,
    pub accent_fill: Color32,
    pub border: Color32,
    pub disabled: Color32,
    /// Colour egui fades disabled widgets towards. It is deliberately not the
    /// panel colour: fading text half-way to the background made disabled
    /// buttons unreadable, so the fade target sits between text and panel.
    pub fade: Color32,
    pub hover_bg: Color32,
    pub selected_bg: Color32,
    pub selected_text: Color32,
    pub panel: Color32,
    pub window: Color32,
    pub field: Color32,
    pub list: Color32,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            dark,
            text: Color32::from_rgb(236, 238, 243),
            muted: Color32::from_rgb(194, 201, 212),
            faint: Color32::from_rgb(152, 161, 174),
            ok: Color32::from_rgb(143, 217, 143),
            warn: Color32::from_rgb(242, 193, 78),
            danger: Color32::from_rgb(255, 138, 138),
            danger_fill: Color32::from_rgb(107, 43, 43),
            on_danger: Color32::from_rgb(255, 255, 255),
            warn_fill: Color32::from_rgb(122, 90, 20),
            on_warn: Color32::from_rgb(255, 255, 255),
            info: Color32::from_rgb(143, 194, 255),
            accent: Color32::from_rgb(121, 184, 245),
            accent_fill: Color32::from_rgb(47, 111, 168),
            border: Color32::from_rgb(90, 98, 112),
            disabled: Color32::from_rgb(110, 118, 131),
            fade: Color32::from_rgb(62, 68, 80),
            hover_bg: Color32::from_rgb(42, 48, 58),
            selected_bg: Color32::from_rgb(46, 95, 138),
            selected_text: Color32::from_rgb(255, 255, 255),
            panel: Color32::from_rgb(27, 31, 38),
            window: Color32::from_rgb(35, 40, 49),
            field: Color32::from_rgb(20, 23, 28),
            list: Color32::from_rgb(23, 27, 33),
        }
    } else {
        Palette {
            dark,
            text: Color32::from_rgb(23, 26, 31),
            muted: Color32::from_rgb(63, 71, 84),
            faint: Color32::from_rgb(94, 102, 116),
            ok: Color32::from_rgb(31, 107, 45),
            warn: Color32::from_rgb(138, 83, 0),
            danger: Color32::from_rgb(165, 37, 37),
            danger_fill: Color32::from_rgb(179, 58, 58),
            on_danger: Color32::from_rgb(255, 255, 255),
            warn_fill: Color32::from_rgb(160, 106, 0),
            on_warn: Color32::from_rgb(255, 255, 255),
            info: Color32::from_rgb(26, 90, 160),
            accent: Color32::from_rgb(31, 95, 168),
            accent_fill: Color32::from_rgb(47, 111, 168),
            border: Color32::from_rgb(154, 163, 176),
            disabled: Color32::from_rgb(122, 130, 143),
            fade: Color32::from_rgb(168, 174, 182),
            hover_bg: Color32::from_rgb(227, 231, 237),
            selected_bg: Color32::from_rgb(201, 221, 242),
            selected_text: Color32::from_rgb(18, 32, 51),
            panel: Color32::from_rgb(244, 246, 248),
            window: Color32::from_rgb(255, 255, 255),
            field: Color32::from_rgb(255, 255, 255),
            list: Color32::from_rgb(237, 240, 244),
        }
    }
}

/// Palette of the style currently in use.
pub fn of(visuals: &Visuals) -> Palette {
    palette(visuals.dark_mode)
}

/// Palette of the current frame (the global flag refreshed by [`refresh`]).
pub fn current() -> Palette {
    palette(is_dark())
}

fn visuals_for(theme: Theme) -> Visuals {
    let dark = theme == Theme::Dark;
    let p = palette(dark);
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.override_text_color = Some(p.text);
    v.selection = Selection {
        bg_fill: p.selected_bg,
        stroke: Stroke::new(1.0_f32, p.accent),
    };
    v.hyperlink_color = p.info;
    v.panel_fill = p.panel;
    v.window_fill = p.window;
    v.faint_bg_color = p.list;
    v.extreme_bg_color = p.field;
    v.code_bg_color = p.list;
    v.window_stroke = Stroke::new(1.0_f32, p.border);

    // Every widget text colour is the high-contrast base text: the old faint
    // variants came from egui's default grey, not from a design decision.
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, p.text);
    v.widgets.active.fg_stroke = Stroke::new(1.5_f32, p.text);

    v.widgets.noninteractive.bg_fill = p.panel;
    // egui fades disabled widgets towards `noninteractive.weak_bg_fill`; keeping
    // that between text and panel is what makes a disabled button readable.
    v.widgets.noninteractive.weak_bg_fill = p.fade;
    v.widgets.inactive.bg_fill = if dark {
        Color32::from_rgb(43, 48, 57)
    } else {
        Color32::from_rgb(232, 235, 240)
    };
    v.widgets.inactive.weak_bg_fill = if dark {
        Color32::from_rgb(38, 43, 51)
    } else {
        Color32::from_rgb(238, 241, 245)
    };
    v.widgets.hovered.bg_fill = p.hover_bg;
    v.widgets.hovered.weak_bg_fill = p.hover_bg;
    v.widgets.active.bg_fill = if dark {
        Color32::from_rgb(52, 59, 70)
    } else {
        Color32::from_rgb(218, 224, 232)
    };
    v.widgets.active.weak_bg_fill = v.widgets.active.bg_fill;
    v
}

/// Build the style used for both themes: one font size floor and the palette.
fn style_for(theme: Theme, base: &Style) -> Style {
    let mut style = base.clone();
    style.visuals = visuals_for(theme);
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.text_styles = [
        (
            egui::TextStyle::Small,
            egui::FontId::new(crate::app::FONT_MIN, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Body,
            egui::FontId::new(crate::app::FONT_MIN, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Button,
            egui::FontId::new(crate::app::FONT_MIN, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Monospace,
            egui::FontId::new(crate::app::FONT_MIN, egui::FontFamily::Monospace),
        ),
        (
            egui::TextStyle::Heading,
            egui::FontId::new(crate::app::FONT_MIN + 5.0, egui::FontFamily::Proportional),
        ),
    ]
    .into();
    style
}

/// Apply the user's choice now and remember the styles for both themes.
pub fn apply(ctx: &egui::Context, choice: ThemeChoice) {
    let base = (*ctx.style()).clone();
    // Both themes get the same fonts, spacing and palette families, so the
    // switch only changes colours, never the layout.
    ctx.set_style_of(Theme::Dark, style_for(Theme::Dark, &base));
    ctx.set_style_of(Theme::Light, style_for(Theme::Light, &base));
    ctx.set_theme(match choice {
        ThemeChoice::System => ThemePreference::System,
        ThemeChoice::Light => ThemePreference::Light,
        ThemeChoice::Dark => ThemePreference::Dark,
    });
    refresh(&ctx.style().visuals);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_codes_round_trip() {
        for choice in [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark] {
            assert_eq!(ThemeChoice::from_code(choice.code()), choice);
        }
        assert_eq!(ThemeChoice::from_code("Dark"), ThemeChoice::Dark);
        assert_eq!(ThemeChoice::from_code("unknown"), ThemeChoice::System);
    }

    #[test]
    fn both_palettes_stay_readable() {
        for dark in [true, false] {
            let p = palette(dark);
            // Secondary text must be clearly separated from the panel behind it.
            assert!(contrast(p.muted, p.panel) >= 6.0, "muted {dark}: {}", contrast(p.muted, p.panel));
            assert!(contrast(p.faint, p.panel) >= 4.5, "faint {dark}: {}", contrast(p.faint, p.panel));
            assert!(contrast(p.ok, p.panel) >= 4.5, "ok {dark}");
            assert!(contrast(p.warn, p.panel) >= 4.5, "warn {dark}");
            assert!(contrast(p.danger, p.panel) >= 4.5, "danger {dark}");
            assert!(contrast(p.info, p.panel) >= 4.5, "info {dark}");
            assert!(contrast(p.text, p.panel) >= 12.0, "text {dark}");
            // A disabled widget's text is the base text faded half-way to the
            // fade colour; it must still be readable, unlike the old grey.
            let faded = mix(p.text, p.fade);
            assert!(
                contrast(faded, p.panel) >= 4.5,
                "disabled text {dark}: {}",
                contrast(faded, p.panel)
            );
        }
    }

    /// Half-way mix, the same way egui fades disabled widgets.
    fn mix(a: Color32, b: Color32) -> Color32 {
        let half = |x: u8, y: u8| ((x as u16 + y as u16) / 2) as u8;
        Color32::from_rgb(half(a.r(), b.r()), half(a.g(), b.g()), half(a.b(), b.b()))
    }

    /// WCAG contrast ratio of two opaque colours.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let la = luminance(a);
        let lb = luminance(b);
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn luminance(c: Color32) -> f32 {
        fn channel(v: u8) -> f32 {
            let v = v as f32 / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    }
}
