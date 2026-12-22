//! Buttons, sliders and other small pieces shared by the views.

use super::*;

/// A pill tab: white with black text when selected, dark grey otherwise.
pub(super) fn chip(ui: &mut egui::Ui, selected: bool, text: &str) -> Response {
    let fg = if selected { BG } else { TEXT };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(13.0), fg);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 30.0), Sense::click());
    let fill = if selected {
        TEXT
    } else if resp.hovered() {
        HOVER
    } else {
        RAISED
    };
    ui.painter().rect_filled(rect, 15, fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), 17, Stroke::new(1.5, TEXT), egui::StrokeKind::Outside);
    }
    resp.widget_info(|| WidgetInfo::selected(egui::Role::Tab, true, selected, text));
    resp
}

/// An outline around a frameless button that has the keyboard focus.
pub(super) fn focus_ring(ui: &egui::Ui, resp: &Response) {
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect, 6, Stroke::new(1.5, TEXT), egui::StrokeKind::Inside);
    }
}

/// Primary: white with black text. Secondary: outlined.
pub(super) fn pill(ui: &mut egui::Ui, text: &str, primary: bool) -> Response {
    let (fill, fg, stroke) =
        if primary { (TEXT, BG, Stroke::NONE) } else { (Color32::TRANSPARENT, TEXT, Stroke::new(1.0, OUTLINE)) };
    let resp = ui.add(
        egui::Button::new(RichText::new(text).font(semibold(13.5)).color(fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(18)
            .min_size(vec2(0.0, 36.0)),
    );
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.expand(2.0), 20, Stroke::new(1.5, TEXT), egui::StrokeKind::Outside);
    }
    resp
}

pub(super) fn explicit_badge(ui: &mut egui::Ui) {
    ui.label(RichText::new(" E ").font(semibold(9.5)).background_color(MUTED).color(BG)).on_hover_text("Explicit");
}

pub(super) fn time_label(ui: &mut egui::Ui, text: String, width: f32, align: Align) {
    ui.allocate_ui_with_layout(vec2(width, 16.0), Layout::top_down(align), |ui| {
        ui.label(RichText::new(text).font(FontId::proportional(11.5)).color(MUTED));
    });
}

/// A thin bar for seeking and volume: white fill on a grey rail, with a handle while hovered.
/// Returns the value the pointer or arrow keys set, if any.
pub(super) fn scrub(
    ui: &mut egui::Ui,
    value: f64,
    max: f64,
    width: f32,
    enabled: bool,
    label: &str,
) -> (Response, Option<f64>) {
    let sense = if enabled { Sense::click_and_drag() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 16.0), sense);
    let rail = Rect::from_center_size(rect.center(), vec2(width - 12.0, 4.0));
    let mut out = None;
    if enabled {
        if resp.is_pointer_button_down_on()
            && let Some(p) = resp.interact_pointer_pos()
        {
            out = Some(((p.x - rail.left()) / rail.width()).clamp(0.0, 1.0) as f64 * max);
        }
        if resp.has_focus() {
            // Keep left and right for the slider; egui would move the focus with them.
            let keys = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, keys));
            let step = max / 20.0;
            ui.input(|i| {
                if i.key_pressed(egui::Key::ArrowRight) {
                    out = Some((value + step).min(max));
                }
                if i.key_pressed(egui::Key::ArrowLeft) {
                    out = Some((value - step).max(0.0));
                }
            });
        }
    }
    let frac = (out.unwrap_or(value) / max).clamp(0.0, 1.0) as f32;
    let painter = ui.painter();
    let color = |c: Color32| if enabled { c } else { c.gamma_multiply(0.5) };
    painter.rect_filled(rail, 2, color(RAIL));
    let filled = Rect::from_min_max(rail.min, pos2(rail.left() + rail.width() * frac, rail.max.y));
    painter.rect_filled(filled, 2, color(TEXT));
    if enabled && (resp.hovered() || resp.dragged() || resp.has_focus()) {
        painter.circle_filled(pos2(filled.right(), rail.center().y), 6.0, TEXT);
    }
    resp.widget_info(|| WidgetInfo::slider(enabled, value, label));
    (resp, out)
}

/// One line of text, cut with an ellipsis at `width`.
pub(super) fn one_line(painter: &egui::Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

pub(super) fn fmt_time(ms: f64) -> String {
    let s = (ms / 1000.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

impl App {
    pub(super) fn icon(&self, icon: Icon, size: f32) -> RichText {
        let (glyph, word) = icon.glyph();
        if self.fonts.icons {
            RichText::new(glyph).family(FontFamily::Name("icons".into())).size(size)
        } else {
            RichText::new(word).size(size.min(13.0))
        }
    }

    /// Paints an icon centred on `at`.
    pub(super) fn paint_icon(&self, painter: &egui::Painter, at: egui::Pos2, icon: Icon, size: f32, color: Color32) {
        let (glyph, word) = icon.glyph();
        if self.fonts.icons {
            painter.text(at, Align2::CENTER_CENTER, glyph, FontId::new(size, FontFamily::Name("icons".into())), color);
        } else {
            painter.text(at, Align2::CENTER_CENTER, word, FontId::proportional(11.0), color);
        }
    }

    pub(super) fn icon_button(&self, ui: &mut egui::Ui, icon: Icon, size: f32, enabled: bool, tip: &str) -> Response {
        let resp = ui
            .add_enabled(enabled, egui::Button::new(self.icon(icon, size)).frame(false).min_size(vec2(32.0, 32.0)))
            .on_hover_text(tip)
            .on_disabled_hover_text(tip);
        focus_ring(ui, &resp);
        resp
    }

    /// Shuffle and repeat: white with a dot underneath when on, grey when off.
    pub(super) fn toggle_button(&self, ui: &mut egui::Ui, icon: Icon, on: bool, enabled: bool, tip: &str) -> Response {
        let text = if on { self.icon(icon, 15.0).color(TEXT) } else { self.icon(icon, 15.0) };
        let resp = ui
            .add_enabled(enabled, egui::Button::new(text).frame(false).min_size(vec2(32.0, 32.0)))
            .on_hover_text(tip)
            .on_disabled_hover_text(tip);
        if on && enabled {
            ui.painter().circle_filled(pos2(resp.rect.center().x, resp.rect.bottom() - 2.0), 2.0, TEXT);
        }
        focus_ring(ui, &resp);
        resp
    }

    /// The main play/pause button: a white disc with a black glyph.
    pub(super) fn round_button(&self, ui: &mut egui::Ui, icon: Icon, size: f32, enabled: bool, tip: &str) -> Response {
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(vec2(size, size), sense);
        let grow = if enabled && resp.hovered() { 1.0 } else { 0.0 };
        let fill = if enabled { TEXT } else { Color32::from_gray(0x5A) };
        ui.painter().circle_filled(rect.center(), size / 2.0 + grow, fill);
        // The play triangle's visual centre sits right of its box.
        let nudge = if matches!(icon, Icon::Play) { vec2(1.0, 0.0) } else { Vec2::ZERO };
        self.paint_icon(ui.painter(), rect.center() + nudge, icon, size * 0.42, BG);
        if resp.has_focus() {
            ui.painter().circle_stroke(rect.center(), size / 2.0 + 3.0, Stroke::new(1.5, TEXT));
        }
        resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, tip));
        resp.on_hover_text(tip).on_disabled_hover_text(tip)
    }

    pub(super) fn section(&self, ui: &mut egui::Ui, title: &str) {
        ui.add_space(14.0);
        ui.label(RichText::new(title).font(semibold(16.0)).color(TEXT));
        ui.add_space(4.0);
    }

    /// A centred message for a view that has nothing to show yet.
    pub(super) fn empty(&self, ui: &mut egui::Ui, title: &str, body: &str) {
        ui.add_space((ui.available_height() * 0.22).max(16.0));
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(title).font(semibold(17.0)).color(TEXT));
            ui.add_space(4.0);
            ui.label(RichText::new(body).color(MUTED));
        });
    }

    pub(super) fn notice(&self, ui: &mut egui::Ui, n: &Notice) {
        let (fill, fg, icon) = if n.alert { (TEXT, BG, Icon::Warning) } else { (RAISED, TEXT, Icon::Info) };
        Frame::new().fill(fill).corner_radius(6).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(self.icon(icon, 13.0).color(fg));
                ui.label(RichText::new(&n.text).color(fg));
                if let Some((label, url)) = n.link {
                    ui.hyperlink_to(RichText::new(label).font(semibold(14.0)).color(fg).underline(), url);
                }
            });
        });
    }
}
