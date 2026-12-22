//! The now-playing bar and the mini player.

use super::*;

pub(super) const ART_SIZE: f32 = 56.0;

/// Official white full logo (Spotify design guidelines: monochrome white on dark backgrounds,
/// at least 70 px wide, clear space of half the icon height, never on top of artwork).
pub(super) const LOGO_PNG: &[u8] = include_bytes!("../../assets/spotify-full-logo-white.png");

pub(super) const LOGO_HEIGHT: f32 = 22.0;

pub(super) const MINI_SIZE: Vec2 = vec2(460.0, 164.0);

impl App {
    pub(super) fn logo(&mut self, ctx: &egui::Context) -> Option<TextureHandle> {
        if self.logo.is_none() {
            let rgba = image::load_from_memory(LOGO_PNG).ok()?.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let img = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            self.logo = Some(ctx.load_texture("spotify-logo", img, TextureOptions::LINEAR));
        }
        self.logo.clone()
    }

    pub(super) fn now_playing(&mut self, ui: &mut egui::Ui) {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
        let side = (bar.width() * 0.3).floor();
        let left = Rect::from_min_max(bar.min, pos2(bar.left() + side, bar.bottom()));
        let right = Rect::from_min_max(pos2(bar.right() - side, bar.top()), bar.max);
        let mid = Rect::from_min_max(pos2(left.right(), bar.top()), pos2(right.left(), bar.bottom()));
        ui.scope_builder(UiBuilder::new().max_rect(left).layout(Layout::left_to_right(Align::Center)), |ui| {
            self.track_info(ui)
        });
        let (controls, progress) = ui
            .scope_builder(UiBuilder::new().max_rect(mid).layout(Layout::top_down(Align::Center)), |ui| {
                let c = ui.scope(|ui| self.controls(ui)).response.rect;
                let p = ui.scope(|ui| self.progress(ui)).response.rect;
                (c.center().y, p.center().y)
            })
            .inner;
        self.attribution_and_volume(ui, right, controls, progress);
    }

    pub(super) fn track_info(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = vec2(12.0, 2.0);
        let track = self.player.track.clone();
        match (&track, &self.player.art) {
            (Some(t), Some((url, tex))) if t.art_url.as_ref() == Some(url) => {
                ui.add(egui::Image::from_texture(tex).fit_to_exact_size(vec2(ART_SIZE, ART_SIZE)).corner_radius(4));
            }
            _ => {
                let (rect, _) = ui.allocate_exact_size(vec2(ART_SIZE, ART_SIZE), Sense::hover());
                ui.painter().rect_filled(rect, 4, RAISED);
                self.paint_icon(ui.painter(), rect.center(), Icon::Music, 20.0, MUTED);
            }
        }
        let like =
            self.saved.as_ref().filter(|(uri, _)| track.as_ref().is_some_and(|t| t.uri == *uri)).map(|(_, s)| *s);
        let text_w = ui.available_width() - if like.is_some() { 40.0 } else { 0.0 };
        let mut here = false;
        ui.vertical(|ui| {
            ui.set_max_width(text_w);
            let Some(track) = track else {
                ui.label(RichText::new("Nothing playing").font(semibold(14.0)).color(TEXT));
                if self.ready() {
                    here = ui
                        .add(
                            egui::Button::new(RichText::new("Play here").font(semibold(12.0)).color(TEXT)).frame(false),
                        )
                        .on_hover_text(format!("Move what's playing on your other devices to {}", self.device_name))
                        .clicked();
                } else {
                    ui.add(egui::Label::new(RichText::new("Waiting for Soloist.").small().color(MUTED)).truncate());
                }
                return;
            };
            ui.add(egui::Label::new(RichText::new(&track.title).font(semibold(14.0)).color(TEXT)).truncate())
                .on_hover_text(&track.title);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if track.explicit {
                    explicit_badge(ui);
                }
                ui.add(egui::Label::new(RichText::new(&track.artists).small().color(MUTED)).truncate())
                    .on_hover_text(format!("{} · {}", track.artists, track.album));
            });
            if let Some(url) = track.web_url() {
                ui.hyperlink_to(RichText::new("OPEN SPOTIFY").font(semibold(10.5)).color(MUTED), url)
                    .on_hover_text("Open this track in Spotify");
            }
        });
        if here {
            self.soloist_error = None;
            self.control(Control::Activate);
        }
        if let Some(saved) = like {
            let (icon, tip) =
                if saved { (Icon::HeartFill, "Remove from Liked Songs") } else { (Icon::Heart, "Save to Liked Songs") };
            let color = if saved { TEXT } else { MUTED };
            let b =
                ui.add(egui::Button::new(self.icon(icon, 15.0).color(color)).frame(false).min_size(vec2(32.0, 32.0)));
            focus_ring(ui, &b);
            if b.on_hover_text(tip).clicked() {
                self.toggle_saved();
            }
        }
    }

    pub(super) fn controls(&mut self, ui: &mut egui::Ui) {
        let p = &self.player;
        let button = 32.0;
        let play = 34.0;
        let gap = 10.0;
        let total = 4.0 * button + play + 4.0 * gap;
        let mut send = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
            let shuffle = p.options.shuffle;
            if self
                .toggle_button(
                    ui,
                    Icon::Shuffle,
                    shuffle,
                    p.can("shuffle"),
                    if shuffle { "Shuffle on" } else { "Shuffle off" },
                )
                .clicked()
            {
                send = Some(Control::Shuffle(!shuffle));
            }
            if self.icon_button(ui, Icon::Previous, 16.0, p.can("skip_prev"), "Previous").clicked() {
                send = Some(Control::Previous);
            }
            let (icon, tip, c, action) = if p.playing() {
                (Icon::Pause, "Pause", Control::Pause, "pause")
            } else {
                (Icon::Play, "Play", Control::Play, "play")
            };
            if self.round_button(ui, icon, play, p.can(action), tip).clicked() {
                send = Some(c);
            }
            if self.icon_button(ui, Icon::Next, 16.0, p.can("skip_next"), "Next").clicked() {
                send = Some(Control::Next);
            }
            let repeat = p.options.repeat;
            let (icon, tip) = match repeat {
                Repeat::Off => (Icon::RepeatAll, "Repeat off"),
                Repeat::Context => (Icon::RepeatAll, "Repeat all"),
                Repeat::Track => (Icon::RepeatOne, "Repeat one"),
            };
            if self.toggle_button(ui, icon, repeat != Repeat::Off, p.can("set_repeat"), tip).clicked() {
                send = Some(Control::Repeat(repeat.next()));
            }
        });
        if let Some(c) = send {
            self.control(c);
        }
    }

    pub(super) fn progress(&mut self, ui: &mut egui::Ui) {
        let duration = self.player.track.as_ref().map_or(0.0, |t| t.duration_ms);
        let pos = self.player.position.now_ms(duration);
        let shown = self.player.seek_drag.unwrap_or(pos);
        let can_seek = self.player.track.is_some() && self.player.can("seek");
        let mut commit = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let label_w = 40.0;
            let bar_w = (ui.available_width() - 2.0 * label_w - 16.0).max(60.0);
            time_label(ui, if duration > 0.0 { fmt_time(shown) } else { "-:--".into() }, label_w, Align::Max);
            let (resp, value) = scrub(ui, shown, duration.max(1.0), bar_w, can_seek, "Seek");
            if let Some(v) = value {
                self.player.seek_drag = Some(v);
            }
            if self.player.seek_drag.is_some() && !resp.is_pointer_button_down_on() {
                commit = self.player.seek_drag.take();
            }
            time_label(ui, if duration > 0.0 { fmt_time(duration) } else { "-:--".into() }, label_w, Align::Min);
        });
        if let Some(ms) = commit {
            self.control(Control::Seek(ms as u64));
            // Move locally right away; Soloist's position_sync will confirm.
            self.player.position =
                Position { position_ms: ms, timestamp_ms: now_ms(), speed: self.player.position.speed };
        }

        // Tick once per displayed second while playing; idle otherwise.
        if self.player.playing() && self.player.position.speed > 0.0 {
            let to_next = 1000.0 - (pos % 1000.0);
            ui.ctx().request_repaint_after(Duration::from_millis(to_next.clamp(50.0, 1000.0) as u64));
        }
    }

    /// The Spotify logo on the controls row and volume on the seek row, both flush right.
    pub(super) fn attribution_and_volume(&mut self, ui: &mut egui::Ui, zone: Rect, logo_y: f32, volume_y: f32) {
        // The volume rail is inset by its handle radius; the logo ends where the rail does.
        let edge = zone.right() - 6.0;
        // The logo attributes the content shown, so it appears only with a track.
        if self.player.track.is_some()
            && let Some(logo) = self.logo(ui.ctx())
        {
            let s = logo.resolution_vec2();
            let size = vec2(LOGO_HEIGHT * s.x / s.y, LOGO_HEIGHT);
            let rect = Rect::from_min_size(pos2(edge - size.x, logo_y - size.y / 2.0), size);
            ui.put(rect, egui::Image::from_texture(&logo).fit_to_exact_size(size))
                .on_hover_text("Content provided by Spotify");
        }

        let mut value = self.player.volume_drag.unwrap_or(self.player.volume);
        let mut commit = None;
        let enabled = self.ready();
        let row = Rect::from_min_max(pos2(zone.left(), volume_y - 8.0), pos2(zone.right(), volume_y + 8.0));
        ui.scope_builder(UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let bar_w = (ui.available_width() - 28.0).clamp(48.0, 110.0);
            let (resp, v) = scrub(ui, value as f64, 100.0, bar_w, enabled, "Volume");
            if let Some(v) = v {
                value = v as f32;
                self.player.volume_drag = Some(value);
            }
            if self.player.volume_drag.is_some() && !resp.is_pointer_button_down_on() {
                commit = self.player.volume_drag.take();
            }
            let icon = if value < 0.5 { Icon::Mute } else { Icon::Volume };
            ui.label(self.icon(icon, 14.0).color(MUTED)).on_hover_text(format!("Volume {value:.0}%"));
        });
        if let Some(v) = commit {
            self.player.volume = v;
            self.control(Control::Volume(v.round() as u8));
        }
    }

    /// The mini player is a small always-on-top window with just the player.
    pub(super) fn set_mini(&mut self, ctx: &egui::Context, on: bool) {
        use egui::ViewportCommand as V;
        if self.mini == on {
            return;
        }
        self.mini = on;
        if on {
            self.was_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            if self.was_maximized {
                // A maximized window ignores size changes.
                ctx.send_viewport_cmd(V::Maximized(false));
                self.full_size = None;
            } else {
                self.full_size = ctx.input(|i| i.viewport().inner_rect.map(|r| r.size()));
            }
            ctx.send_viewport_cmd(V::MinInnerSize(MINI_SIZE));
            ctx.send_viewport_cmd(V::InnerSize(MINI_SIZE));
            ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        } else {
            ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::Normal));
            ctx.send_viewport_cmd(V::MinInnerSize(vec2(560.0, 420.0)));
            ctx.send_viewport_cmd(V::InnerSize(self.full_size.unwrap_or(vec2(720.0, 560.0)).max(vec2(560.0, 420.0))));
            if self.was_maximized {
                ctx.send_viewport_cmd(V::Maximized(true));
            }
        }
    }

    /// Track, controls and attribution in a strip.
    pub(super) fn mini_player(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_rect_before_wrap();
        let side = 128.0;
        let top = Rect::from_min_size(full.min, vec2(full.width(), ART_SIZE));
        let info = Rect::from_min_max(top.min, pos2(top.right() - side, top.bottom()));
        ui.scope_builder(UiBuilder::new().max_rect(info).layout(Layout::left_to_right(Align::Center)), |ui| {
            self.track_info(ui)
        });
        // Back to the full window at the top right, the logo under it.
        let expand = Rect::from_min_size(pos2(top.right() - 32.0, top.top() - 4.0), vec2(32.0, 28.0));
        let mut leave = false;
        ui.scope_builder(UiBuilder::new().max_rect(expand), |ui| {
            leave = self.icon_button(ui, Icon::Expand, 13.0, true, "Full window (Ctrl+M)").clicked();
        });
        if self.player.track.is_some()
            && let Some(logo) = self.logo(ui.ctx())
        {
            let s = logo.resolution_vec2();
            let size = vec2(LOGO_HEIGHT * s.x / s.y, LOGO_HEIGHT);
            let rect = Rect::from_min_size(pos2(top.right() - size.x, top.bottom() - size.y), size);
            ui.put(rect, egui::Image::from_texture(&logo).fit_to_exact_size(size))
                .on_hover_text("Content provided by Spotify");
        }
        let rest = Rect::from_min_max(pos2(full.left(), top.bottom() + 8.0), full.max);
        ui.scope_builder(UiBuilder::new().max_rect(rest).layout(Layout::top_down(Align::Center)), |ui| {
            self.controls(ui);
            self.progress(ui);
        });
        if leave {
            self.set_mini(ui.ctx(), false);
        }
    }
}
