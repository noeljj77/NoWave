//! App-wide keyboard shortcuts.

use super::*;

impl App {
    /// App-wide keys, skipped while typing in a text field.
    pub(super) fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        if ctx.text_edit_focused() {
            return;
        }
        // Space and arrows belong to a focused button or slider.
        let free = ctx.memory(|m| m.focused().is_none());
        let ctrl = Modifiers::COMMAND;
        // Esc closes an open menu before it leaves a page.
        let on_page = self.tab == Tab::Playlists && self.open.is_some() && !self.mini && !egui::Popup::is_any_open(ctx);
        let mut tab = None;
        let (mut play, mut next, mut prev, mut seek, mut volume) = (false, false, false, 0.0, 0.0);
        let (mut search, mut mini, mut back) = (false, false, false);
        ctx.input_mut(|i| {
            for (n, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5].into_iter().enumerate() {
                if i.consume_key(ctrl, key) {
                    tab = Some(TABS[n].0);
                }
            }
            search = i.consume_key(ctrl, Key::F);
            mini = i.consume_key(ctrl, Key::M);
            next = i.consume_key(ctrl, Key::ArrowRight);
            prev = i.consume_key(ctrl, Key::ArrowLeft);
            if i.consume_key(ctrl, Key::ArrowUp) {
                volume = 5.0;
            }
            if i.consume_key(ctrl, Key::ArrowDown) {
                volume = -5.0;
            }
            back = on_page && i.consume_key(Modifiers::NONE, Key::Escape);
            if free {
                play = i.consume_key(Modifiers::NONE, Key::Space);
                if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                    seek = 5000.0;
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                    seek = -5000.0;
                }
            }
        });
        if let Some(t) = tab {
            self.set_mini(ctx, false);
            self.select_tab(t);
        }
        if search {
            self.set_mini(ctx, false);
            self.select_tab(Tab::Search);
            self.focus_search = true;
        }
        if mini {
            self.set_mini(ctx, !self.mini);
        }
        if back {
            self.open = None;
        }
        let p = &self.player;
        if play && p.can(if p.playing() { "pause" } else { "play" }) {
            self.control(if p.playing() { Control::Pause } else { Control::Play });
        }
        if next && p.can("skip_next") {
            self.control(Control::Next);
        }
        if prev && p.can("skip_prev") {
            self.control(Control::Previous);
        }
        if volume != 0.0 && self.ready() {
            let v = (p.volume + volume).clamp(0.0, 100.0);
            self.player.volume = v;
            self.control(Control::Volume(v.round() as u8));
        }
        let p = &self.player;
        if seek != 0.0 && p.can("seek") {
            let duration = p.track.as_ref().map_or(0.0, |t| t.duration_ms);
            let ms = (p.position.now_ms(duration) + seek).clamp(0.0, duration);
            self.control(Control::Seek(ms as u64));
            self.player.position =
                Position { position_ms: ms, timestamp_ms: now_ms(), speed: self.player.position.speed };
        }
    }
}
