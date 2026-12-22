//! List rows, their right-click menu and list headers.

use super::*;

/// What a list row asked for.
pub(super) enum RowAction {
    Play(String),
    Queue(String),
    /// Open the playlist at this index of the user's playlists.
    Open(usize),
}

/// One row of a track or library list.
pub(super) struct Row<'a> {
    pub(super) number: Option<usize>,
    pub(super) title: &'a str,
    pub(super) subtitle: &'a str,
    pub(super) explicit: bool,
    pub(super) duration_ms: Option<f64>,
    /// A click opens it (a playlist) instead of a double-click playing it.
    pub(super) opens: bool,
}

pub(super) fn item_row(item: &Item, number: Option<usize>) -> Row<'_> {
    Row {
        number,
        title: &item.name,
        subtitle: &item.detail,
        explicit: item.explicit,
        duration_ms: item.duration_ms,
        opens: false,
    }
}

impl App {
    /// A list row: number (or play on hover), title over subtitle, duration at the right.
    /// Returns whether the user asked to play it (play glyph, or double-click unless the row
    /// opens on click), and the row's response.
    pub(super) fn row(&self, ui: &mut egui::Ui, r: Row, playable: bool) -> (bool, Response) {
        let height = if r.subtitle.is_empty() { 36.0 } else { 50.0 };
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, playable, format!("{} {}", r.title, r.subtitle)));
        if resp.gained_focus() {
            resp.scroll_to_me(None);
        }
        // Enter and Space play a focused row; one that opens gets them as a click.
        let key = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
        let mut play = playable && !r.opens && (key || resp.double_clicked());
        if !ui.is_rect_visible(rect) {
            return (play, resp); // scrolled out of view: nothing to draw
        }
        let hovered = resp.hovered();
        let painter = ui.painter_at(rect);
        if hovered {
            painter.rect_filled(rect, 4, ROW_HOVER);
        }
        if resp.has_focus() {
            painter.rect_stroke(rect, 4, Stroke::new(1.5, TEXT), egui::StrokeKind::Inside);
        }

        let lead = Rect::from_min_size(rect.min, vec2(40.0, height));
        if playable && hovered {
            self.paint_icon(&painter, lead.center(), Icon::Play, 12.0, TEXT);
            let on_lead = resp.interact_pointer_pos().is_some_and(|p| lead.contains(p));
            play |= resp.clicked() && on_lead;
        } else if let Some(n) = r.number {
            painter.text(lead.center(), Align2::CENTER_CENTER, n.to_string(), FontId::proportional(13.0), MUTED);
        }

        let mut right = rect.right() - 14.0;
        if let Some(ms) = r.duration_ms {
            let g = painter.layout_no_wrap(fmt_time(ms), FontId::proportional(13.0), MUTED);
            let w = g.size().x;
            painter.galley(pos2(right - w, rect.center().y - g.size().y / 2.0), g, MUTED);
            right -= w + 20.0;
        }
        let x = lead.right() + 2.0;
        let width = (right - x).max(40.0);
        let title = one_line(&painter, r.title, FontId::proportional(14.5), TEXT, width);
        if r.subtitle.is_empty() {
            painter.galley(pos2(x, rect.center().y - title.size().y / 2.0), title, TEXT);
        } else {
            painter.galley(pos2(x, rect.top() + 7.0), title, TEXT);
            let mut sx = x;
            let sy = rect.top() + 28.0;
            if r.explicit {
                let badge = Rect::from_min_size(pos2(sx, sy + 1.0), vec2(15.0, 15.0));
                painter.rect_filled(badge, 2, MUTED);
                painter.text(badge.center(), Align2::CENTER_CENTER, "E", semibold(10.0), BG);
                sx += 21.0;
            }
            let sub = one_line(&painter, r.subtitle, FontId::proportional(13.0), MUTED, (width - (sx - x)).max(20.0));
            painter.galley(pos2(sx, sy), sub, MUTED);
        }
        let resp = match (r.opens, playable) {
            (true, _) => resp.on_hover_text("Click to open. Click the play icon to play. Right-click for more."),
            (false, true) => resp.on_hover_text("Double-click, or click the play icon, to play. Right-click for more."),
            (false, false) => resp,
        };
        (play, resp)
    }

    /// Right-click menu for a row: play, add to queue (tracks only) and open in Spotify.
    pub(super) fn row_menu(&self, resp: &Response, uri: &str, can_play: bool) -> Option<RowAction> {
        let mut action = None;
        resp.context_menu(|ui| {
            ui.set_min_width(180.0);
            if ui.add_enabled(can_play, egui::Button::new(RichText::new("Play").color(TEXT))).clicked() {
                action = Some(RowAction::Play(uri.to_owned()));
                ui.close();
            }
            if uri.starts_with("spotify:track:")
                && ui.add_enabled(can_play, egui::Button::new(RichText::new("Add to queue").color(TEXT))).clicked()
            {
                action = Some(RowAction::Queue(uri.to_owned()));
                ui.close();
            }
            if let Some(url) = web_url(uri)
                && ui.button(RichText::new("Open in Spotify").color(TEXT)).clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                ui.close();
            }
        });
        action
    }

    /// Rows for a list of Web API items, numbered or not. Returns what the user asked for.
    pub(super) fn item_rows(
        &self,
        ui: &mut egui::Ui,
        items: &[Item],
        numbered: bool,
        can_play: bool,
    ) -> Option<RowAction> {
        let mut action = None;
        for (i, item) in items.iter().enumerate() {
            // Files on the user's own disk are listed, but Soloist can't stream them.
            let can_play = can_play && !item.uri.starts_with("spotify:local:");
            let (play, resp) = self.row(ui, item_row(item, numbered.then_some(i + 1)), can_play);
            if play {
                action = Some(RowAction::Play(item.uri.clone()));
            }
            if let Some(a) = self.row_menu(&resp, &item.uri, can_play) {
                action = Some(a);
            }
        }
        action
    }

    /// Title, count and a refresh button, with an optional play-all disc (`Some(enabled)`).
    /// Returns (refresh clicked, play-all clicked).
    pub(super) fn list_header(
        &self,
        ui: &mut egui::Ui,
        play_all: Option<bool>,
        title: &str,
        summary: &str,
        loading: bool,
    ) -> (bool, bool) {
        let mut refresh = false;
        let mut all = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if let Some(enabled) = play_all {
                let tip = if enabled { "Play all" } else { "Soloist isn't ready" };
                all = self.round_button(ui, Icon::Play, 40.0, enabled, tip).clicked();
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new(title).font(semibold(18.0)).color(TEXT));
                ui.label(
                    RichText::new(if loading && summary.is_empty() { "Loading…" } else { summary })
                        .small()
                        .color(MUTED),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if loading {
                    ui.spinner();
                } else {
                    refresh = self.icon_button(ui, Icon::Refresh, 14.0, true, "Refresh").clicked();
                }
            });
        });
        ui.add_space(8.0);
        (refresh, all)
    }
}
