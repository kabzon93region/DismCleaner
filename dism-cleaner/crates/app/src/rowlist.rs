//! Rows for tables, painted by hand in the same style as the cleanup list.
//!
//! Why not `egui::Grid`: inside a `ScrollArea` it (a) reacted only on the small
//! label with the text, so a click on the rest of the row did nothing, and
//! (b) pushed the whole tab into a layout loop that ate a full CPU core and made
//! the window stop responding. Hand-painted rows with an explicit click target
//! work everywhere and look the same on every tab.
//!
//! Style is copied from the cleanup list: 28 px rows (enough for the 14 px
//! text), 16 px blue checkbox at x = 16, name at x = 32, cells to the right.
//!
//! Column widths come from `shares`, and the header and the rows use the very
//! same function, so the titles always sit above their cells.

use eframe::egui;
use egui::{Color32, Stroke};

/// Row height, the same as in the cleanup list.
pub const ROW_H: f32 = 28.0;
/// Height of the header row.
pub const HEADER_H: f32 = 28.0;
const CHECK_W: f32 = 26.0;
const NAME_SHARE: f32 = 0.40;
/// Narrower than this a column stops being readable, so all cells share equally.
const MIN_CELL_W: f32 = 40.0;

/// One cell to the right of the name.
pub struct Cell<'a> {
    pub text: &'a str,
    pub colour: Color32,
    /// Share of the free width; cells are laid out proportionally.
    pub share: f32,
}

/// Everything one row needs.
pub struct RowSpec<'a> {
    /// `None` — the row has no checkbox (selection only), as in «Программы».
    pub checkbox: Option<bool>,
    pub selected: bool,
    pub name: &'a str,
    pub name_colour: Color32,
    pub cells: &'a [Cell<'a>],
    /// Dimmed checkbox for a row that cannot be handled.
    pub enabled: bool,
    /// Override for the width of the name column (`None` — the default 40 %).
    pub name_share: Option<f32>,
}

fn x0_of(has_checkbox: bool) -> f32 {
    if has_checkbox {
        CHECK_W
    } else {
        8.0
    }
}

/// Column geometry: (offset of the name, width of the name, widths of the cells).
///
/// The widths always add up to the free space, so nothing runs over the right
/// edge — that was exactly what happened when cells simply multiplied a share.
pub fn columns(width: f32, has_checkbox: bool, shares: &[f32]) -> (f32, f32, Vec<f32>) {
    columns_with(width, has_checkbox, shares, NAME_SHARE)
}

/// Same, with an explicit share for the name column.
pub fn columns_with(
    width: f32,
    has_checkbox: bool,
    shares: &[f32],
    name_share: f32,
) -> (f32, f32, Vec<f32>) {
    let width = width.max(240.0);
    let x0 = x0_of(has_checkbox);
    let free = (width - x0).max(120.0);
    let n = shares.len().max(1);
    let need = MIN_CELL_W * n as f32;
    let name_w = (free * name_share).clamp(90.0, (free - need).max(90.0));
    let rest = (free - name_w).max(1.0);
    let widths: Vec<f32> = if rest / n as f32 >= MIN_CELL_W {
        let total: f32 = shares.iter().copied().filter(|s| *s > 0.0).sum();
        if total > 0.0 {
            shares.iter().map(|s| rest * s / total).collect()
        } else {
            vec![rest / n as f32; n]
        }
    } else {
        vec![rest / n as f32; n]
    };
    (x0, name_w, widths)
}

/// Header with column titles. Clicking it does nothing.
///
/// Which column the list is sorted by and in which direction.
///
/// A header click walks the same path as an Explorer column: first click sorts
/// upwards, second flips it downwards, third turns sorting off again.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Sort {
    column: Option<usize>,
    desc: bool,
}

impl Sort {
    pub fn column(&self) -> Option<usize> {
        self.column
    }

    pub fn desc(&self) -> bool {
        self.desc
    }

    /// One header click: asc → desc → no sorting.
    pub fn toggle(&mut self, column: usize) {
        if self.column == Some(column) {
            if self.desc {
                self.column = None;
                self.desc = false;
            } else {
                self.desc = true;
            }
        } else {
            self.column = Some(column);
            self.desc = false;
        }
    }

    /// True when `column` is the active one (for the arrow in the header).
    pub fn is_active(&self, column: usize) -> bool {
        self.column == Some(column)
    }

    /// Comparator helper for the active direction.
    pub fn order(&self) -> Order {
        Order { desc: self.desc }
    }
}

/// Compares cells in the direction the user picked.
///
/// A cell without a value always goes to the bottom, in both directions: a list
/// sorted by size should start with the smallest real program, not with a page
/// of «—».
pub struct Order {
    desc: bool,
}

impl Order {
    pub fn text(&self, a: &str, b: &str) -> std::cmp::Ordering {
        let ord = cmp_text(a, b);
        if self.desc {
            ord.reverse()
        } else {
            ord
        }
    }

    pub fn num(&self, a: u64, b: u64) -> std::cmp::Ordering {
        if self.desc {
            b.cmp(&a)
        } else {
            a.cmp(&b)
        }
    }

    pub fn opt_text(&self, a: Option<&str>, b: Option<&str>) -> std::cmp::Ordering {
        match (clean(a), clean(b)) {
            (None, None) => std::cmp::Ordering::Equal,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(x), Some(y)) => self.text(x, y),
        }
    }

    pub fn opt_num(&self, a: Option<u64>, b: Option<u64>) -> std::cmp::Ordering {
        match (a, b) {
            (None, None) => std::cmp::Ordering::Equal,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(x), Some(y)) => self.num(x, y),
        }
    }
}

/// `None` for an empty cell and for the «—» placeholder.
fn clean(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty() && *s != "—")
}

/// Compare text the way a human expects: `7-Zip 9` before `7-Zip 20.00` and
/// `1.3.0` before `10.0.19041`, because runs of digits compare as numbers.
pub fn cmp_text(a: &str, b: &str) -> std::cmp::Ordering {
    chunks(a).cmp(&chunks(b))
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Chunk {
    Num(u64),
    Word(String),
}

fn chunks(s: &str) -> Vec<Chunk> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut num = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            if !word.is_empty() {
                out.push(Chunk::Word(word.to_lowercase()));
                word.clear();
            }
            num.push(ch);
        } else {
            if !num.is_empty() {
                // Very long digit runs would overflow; fall back to text then.
                match num.parse::<u64>() {
                    Ok(n) => out.push(Chunk::Num(n)),
                    Err(_) => out.push(Chunk::Word(num.clone())),
                }
                num.clear();
            }
            word.push(ch);
        }
    }
    if !num.is_empty() {
        match num.parse::<u64>() {
            Ok(n) => out.push(Chunk::Num(n)),
            Err(_) => out.push(Chunk::Word(num.clone())),
        }
    }
    if !word.is_empty() {
        out.push(Chunk::Word(word.to_lowercase()));
    }
    out
}

/// What a click on a row means, the same rules the cleanup tab follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowHit {
    None,
    /// A single click on the row itself: only show the details on the right.
    Select,
    /// A click on the checkbox or a double click anywhere: flip the tick.
    Toggle,
}

/// Turn a row response into an action.
///
/// One click selects and fills the details pane; the tick changes only on a
/// click that lands on the box or on a double click, so a stray click never
/// flips a package the user did not mean to touch.
pub fn hit(ui: &egui::Ui, response: &egui::Response, has_checkbox: bool) -> RowHit {
    if response.double_clicked() && has_checkbox {
        return RowHit::Toggle;
    }
    if !response.clicked() {
        return RowHit::None;
    }
    if has_checkbox {
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            if pos.x < response.rect.min.x + CHECK_W {
                return RowHit::Toggle;
            }
        }
    }
    RowHit::Select
}

/// One «подпись — значение» line in the details pane; empty values are skipped.
pub fn detail(ui: &mut egui::Ui, label: &str, value: &str) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(egui::RichText::new(label).small().color(crate::theme::muted()));
        ui.label(egui::RichText::new(value));
    });
}

/// Same, but for paths and command lines: monospace, so they can be read.
pub fn detail_mono(ui: &mut egui::Ui, label: &str, value: &str) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    ui.label(egui::RichText::new(label).small().color(crate::theme::muted()));
    ui.label(egui::RichText::new(value).small().monospace());
}

/// Shown in the details pane while no row is picked.
pub fn no_selection(ui: &mut egui::Ui, hint: &str) {
    ui.label(egui::RichText::new(hint).color(crate::theme::muted()));
}

/// Header with column titles. Clicking a title sorts the list by that column.
///
/// `titles[0]` sits above the name, `titles[i + 1]` above cell `i`.
/// `sortable` is how many leading columns respond to clicks (the trailing
/// button column of «Программы» does not).
pub fn header_sorted(
    ui: &mut egui::Ui,
    titles: &[&str],
    shares: &[f32],
    has_checkbox: bool,
    sortable: usize,
    sort: &Sort,
) -> Option<usize> {
    let width = ui.available_width().max(240.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, HEADER_H), egui::Sense::hover());
    let visuals = ui.visuals().clone();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let painter = ui.painter().with_clip_rect(rect);
    let (x0, name_w, widths) = columns(width, has_checkbox, shares);

    // Left edge and width of every column, name column included.
    let mut cols: Vec<(f32, f32)> = Vec::with_capacity(titles.len());
    cols.push((rect.min.x + x0, name_w));
    let mut x = rect.min.x + x0 + name_w;
    for i in 1..titles.len() {
        let w = widths.get(i - 1).copied().unwrap_or(60.0);
        cols.push((x, w));
        x += w;
    }

    let mut clicked = None;
    let p = crate::theme::of(&visuals);
    for (i, (cx, cw)) in cols.iter().enumerate() {
        if i >= sortable || i >= titles.len() {
            break;
        }
        let hit = egui::Rect::from_min_size(
            egui::pos2(*cx, rect.min.y),
            egui::vec2(*cw, rect.height()),
        );
        let response = ui.interact(hit, ui.id().with(("col", i)), egui::Sense::click());
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            painter.rect_filled(hit, 3.0, visuals.widgets.hovered.weak_bg_fill);
        }
        if response.clicked() {
            clicked = Some(i);
        }
    }

    for (i, title) in titles.iter().enumerate() {
        let Some(&(x, w)) = cols.get(i) else {
            break;
        };
        let active = sort.is_active(i);
        let colour = if active {
            p.accent
        } else {
            visuals.strong_text_color()
        };
        let galley = painter.layout_no_wrap((*title).to_owned(), font.clone(), colour);
        let text_w = galley.size().x;
        let text_h = galley.size().y;
        painter.galley(egui::pos2(x, rect.center().y - text_h / 2.0), galley, colour);
        if active {
            let ax = x + text_w.min(w - 12.0) + 6.0;
            let cy = rect.center().y;
            let triangle = if sort.desc() {
                vec![
                    egui::pos2(ax, cy - 5.0),
                    egui::pos2(ax + 7.0, cy - 5.0),
                    egui::pos2(ax + 3.5, cy),
                ]
            } else {
                vec![
                    egui::pos2(ax, cy),
                    egui::pos2(ax + 7.0, cy),
                    egui::pos2(ax + 3.5, cy - 5.0),
                ]
            };
            painter.add(egui::Shape::convex_polygon(triangle, p.accent, Stroke::NONE));
        }
    }
    clicked
}

/// Header without sorting, kept for lists that do not need it.
pub fn header(ui: &mut egui::Ui, titles: &[&str], shares: &[f32], has_checkbox: bool) {
    header_sorted(
        ui,
        titles,
        shares,
        has_checkbox,
        0,
        &Sort::default(),
    );
}

/// Where cell `index` of a row starts and how wide it is.
pub fn cell_rect(
    row: egui::Rect,
    has_checkbox: bool,
    shares: &[f32],
    index: usize,
) -> Option<egui::Rect> {
    let (x0, name_w, widths) = columns(row.width(), has_checkbox, shares);
    let w = widths.get(index).copied()?;
    let offset: f32 = widths.iter().take(index).sum();
    let min = egui::pos2(row.min.x + x0 + name_w + offset, row.min.y);
    Some(egui::Rect::from_min_size(min, egui::vec2(w, row.height())))
}

/// A small button painted inside a row. It is drawn and hit-tested by hand so
/// it never changes the row layout (`ui.put` used to push the next row down and
/// left the buttons drifting off their rows).
pub fn inline_button(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    label: &str,
    enabled: bool,
    id: egui::Id,
) -> bool {
    let visuals = ui.visuals().clone();
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let hovered = enabled && response.hovered();
    let fill = if hovered {
        visuals.widgets.hovered.bg_fill
    } else {
        visuals.widgets.inactive.weak_bg_fill
    };
    let stroke = Stroke::new(1.0_f32, visuals.widgets.inactive.bg_stroke.color);
    let painter = ui.painter();
    painter.rect(rect, 3.0, fill, stroke, egui::StrokeKind::Inside);
    let colour = if enabled {
        visuals.text_color()
    } else {
        crate::theme::faint()
    };
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::TextStyle::Small.resolve(ui.style()),
        colour,
    );
    enabled && response.clicked()
}

/// Group heading, the same tinted band the cleanup list uses: `▾ Название  ·  N`.
pub fn group_header(ui: &mut egui::Ui, name: &str, meta: &str, open: bool) -> egui::Response {
    let width = ui.available_width().max(240.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, HEADER_H), egui::Sense::click());
    let visuals = ui.visuals().clone();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 3.0, visuals.widgets.inactive.weak_bg_fill);
    if response.hovered() {
        painter.rect_filled(rect, 3.0, visuals.widgets.hovered.weak_bg_fill);
    }
    let cy = rect.center().y;
    // The arrow is drawn, not typed: the ▾ glyph is missing from the built-in
    // font and showed up as an empty square.
    let ax = rect.min.x + 8.0;
    let triangle = if open {
        vec![
            egui::pos2(ax, cy - 4.0),
            egui::pos2(ax + 8.0, cy - 4.0),
            egui::pos2(ax + 4.0, cy + 3.0),
        ]
    } else {
        vec![
            egui::pos2(ax, cy - 4.5),
            egui::pos2(ax + 6.0, cy),
            egui::pos2(ax, cy + 4.5),
        ]
    };
    painter.add(egui::Shape::convex_polygon(
        triangle,
        visuals.strong_text_color(),
        Stroke::NONE,
    ));
    let label = if meta.is_empty() {
        name.to_string()
    } else {
        format!("{name}  ·  {meta}")
    };
    painter.text(
        egui::pos2(rect.min.x + 22.0, cy),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        visuals.strong_text_color(),
    );
    response
}

/// Row whose value is edited in place: the checkbox and the name are painted
/// here, and the caller puts its own widget into the returned slot.
///
/// `checkbox = None` draws the row without a box (a setting that only picks a
/// value from a list has nothing to tick).
pub fn option_row(
    ui: &mut egui::Ui,
    name: &str,
    checkbox: Option<bool>,
    value: &str,
) -> (egui::Response, egui::Rect) {
    option_row_focused(ui, name, checkbox, value, false)
}

/// Same, with the row marked as the one whose description is open.
pub fn option_row_focused(
    ui: &mut egui::Ui,
    name: &str,
    checkbox: Option<bool>,
    value: &str,
    selected: bool,
) -> (egui::Response, egui::Rect) {
    let shares = [1.0_f32];
    let cells = [Cell {
        text: value,
        colour: crate::theme::muted(),
        share: 1.0,
    }];
    let spec = RowSpec {
        checkbox,
        selected,
        name,
        name_colour: ui.visuals().text_color(),
        cells: &cells,
        enabled: true,
        name_share: Some(0.55),
    };
    let response = row(ui, &spec);
    let (x0, name_w, widths) = columns_with(response.rect.width(), checkbox.is_some(), &shares, 0.55);
    let slot = match widths.first().copied() {
        Some(w) => egui::Rect::from_min_size(
            egui::pos2(response.rect.min.x + x0 + name_w, response.rect.min.y),
            egui::vec2(w, response.rect.height()),
        )
        .shrink2(egui::vec2(2.0, 3.0)),
        None => response.rect,
    };
    (response, slot)
}

/// Paint one row. The response covers the whole row, so any click inside it
/// (not only on the text) counts.
pub fn row(ui: &mut egui::Ui, spec: &RowSpec<'_>) -> egui::Response {
    let width = ui.available_width().max(240.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, ROW_H), egui::Sense::click());
    let visuals = ui.visuals().clone();
    let p = crate::theme::of(&visuals);
    let style = ui.style();
    let body = egui::TextStyle::Body.resolve(style);
    let small = egui::TextStyle::Small.resolve(style);
    let cy = rect.center().y;
    let painter = ui.painter().with_clip_rect(rect);

    let hovered = response.hovered();
    let bg = if spec.selected {
        visuals.selection.bg_fill
    } else if hovered {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, 4.0, bg);
    }

    if let Some(checked) = spec.checkbox {
        let cb = egui::Rect::from_center_size(
            egui::pos2(rect.min.x + 17.0, cy),
            egui::vec2(16.0, 16.0),
        );
        let outline = if spec.enabled {
            p.border
        } else {
            p.disabled
        };
        if checked && spec.enabled {
            painter.rect_filled(cb, 3.0, p.accent_fill);
            painter.line_segment(
                [
                    egui::pos2(cb.center().x - 3.5, cy),
                    egui::pos2(cb.center().x - 1.0, cy + 2.5),
                ],
                Stroke::new(1.6_f32, Color32::WHITE),
            );
            painter.line_segment(
                [
                    egui::pos2(cb.center().x - 1.0, cy + 2.5),
                    egui::pos2(cb.center().x + 3.5, cy - 2.5),
                ],
                Stroke::new(1.6_f32, Color32::WHITE),
            );
        } else {
            painter.rect_stroke(
                cb,
                3.0,
                Stroke::new(1.0_f32, outline),
                egui::StrokeKind::Inside,
            );
        }
    }

    let shares: Vec<f32> = spec.cells.iter().map(|c| c.share).collect();
    let (x0, name_w, widths) = columns_with(
        width,
        spec.checkbox.is_some(),
        &shares,
        spec.name_share.unwrap_or(NAME_SHARE),
    );

    // Name column, clipped so a long package name cannot run over the version.
    let name_x = rect.min.x + x0 + 6.0;
    let name_right = rect.min.x + x0 + name_w - 6.0;
    painter
        .with_clip_rect(egui::Rect::from_min_max(
            egui::pos2(name_x, rect.min.y),
            egui::pos2(name_right.max(name_x + 20.0), rect.max.y),
        ))
        .text(
            egui::pos2(name_x, cy),
            egui::Align2::LEFT_CENTER,
            spec.name,
            body,
            spec.name_colour,
        );

    // Cells to the right, each inside its own clipped column.
    let mut x = rect.min.x + x0 + name_w;
    for (i, cell) in spec.cells.iter().enumerate() {
        let cell_w = widths.get(i).copied().unwrap_or(60.0);
        let right = (x + cell_w - 4.0).min(rect.max.x - 2.0);
        painter
            .with_clip_rect(egui::Rect::from_min_max(
                egui::pos2(x, rect.min.y),
                egui::pos2(right.max(x + 10.0), rect.max.y),
            ))
            .text(
                egui::pos2(x, cy),
                egui::Align2::LEFT_CENTER,
                cell.text,
                small.clone(),
                cell.colour,
            );
        x += cell_w;
    }

    if hovered {
        painter.rect_stroke(
            rect,
            4.0,
            Stroke::new(1.0_f32, visuals.widgets.hovered.bg_stroke.color),
            egui::StrokeKind::Inside,
        );
    }

    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fit_the_row() {
        let shares = [1.0_f32, 1.6, 0.9, 0.55];
        let (x0, name_w, widths) = columns(900.0, false, &shares);
        let sum: f32 = widths.iter().sum();
        assert!(
            (x0 + name_w + sum - 900.0).abs() < 0.5,
            "столбцы должны занимать всю ширину: {x0} + {name_w} + {sum}"
        );
        assert!(widths.iter().all(|w| *w >= MIN_CELL_W * 0.5));
    }

    #[test]
    fn name_column_leaves_room_for_cells() {
        let (x0, name_w, _) = columns(900.0, true, &[1.0]);
        assert!(x0 >= 26.0);
        assert!(name_w < 900.0 - x0, "имя не должно занимать всю строку");
        // Без флажка колонка имени начинается левее.
        let (x0_plain, _, _) = columns(900.0, false, &[1.0]);
        assert!(x0_plain < x0);
    }

    #[test]
    fn narrow_window_keeps_cells_readable() {
        let (_, _, widths) = columns(240.0, true, &[1.0, 1.0, 1.0]);
        assert_eq!(widths.len(), 3);
        assert!(widths.iter().all(|w| *w > 20.0), "на узком окне столбцы не схлопываются");
    }

    #[test]
    fn header_click_walks_asc_desc_off() {
        let mut sort = Sort::default();
        assert_eq!(sort.column(), None);
        sort.toggle(2);
        assert_eq!(sort.column(), Some(2));
        assert!(!sort.desc(), "первый клик — по возрастанию");
        sort.toggle(2);
        assert_eq!(sort.column(), Some(2));
        assert!(sort.desc(), "второй клик — по убыванию");
        sort.toggle(2);
        assert_eq!(sort.column(), None, "третий клик — без сортировки");
        // Другая колонка начинает заново с возрастания.
        sort.toggle(1);
        sort.toggle(1);
        sort.toggle(3);
        assert_eq!(sort.column(), Some(3));
        assert!(!sort.desc());
    }

    #[test]
    fn numbers_compare_as_numbers_not_text() {
        use std::cmp::Ordering;
        assert_eq!(cmp_text("7-Zip 9", "7-Zip 20.00"), Ordering::Less);
        assert_eq!(cmp_text("1.3.0", "10.0.19041"), Ordering::Less);
        assert_eq!(cmp_text("KB5011048", "KB5072653"), Ordering::Less);
        assert_eq!(cmp_text("Blender", "blender"), Ordering::Equal);
    }

    #[test]
    fn missing_values_stay_at_the_bottom_both_ways() {
        use std::cmp::Ordering;
        let asc = Order { desc: false };
        let desc = Order { desc: true };
        // «—» и пустая строка — это отсутствие значения.
        assert_eq!(asc.opt_text(Some("—"), Some("Blender")), Ordering::Greater);
        assert_eq!(desc.opt_text(Some("—"), Some("Blender")), Ordering::Greater);
        assert_eq!(asc.opt_num(None, Some(5)), Ordering::Greater);
        assert_eq!(desc.opt_num(None, Some(5)), Ordering::Greater);
        // Значения между собой сортируются в нужную сторону.
        assert_eq!(asc.opt_num(Some(5), Some(9)), Ordering::Less);
        assert_eq!(desc.opt_num(Some(5), Some(9)), Ordering::Greater);
    }
}
