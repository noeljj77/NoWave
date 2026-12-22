//! The Queue, Search, Playlists, Liked Songs and Recent views.

use super::*;

impl App {
    /// Shared by the Web API views. Returns true when logged in.
    pub(super) fn require_login(&mut self, ui: &mut egui::Ui) -> bool {
        if let Some(e) = self.web_error.clone() {
            self.notice(ui, &Notice { alert: true, text: e, link: None });
            ui.add_space(8.0);
        }
        match &self.account {
            Account::LoggedIn { .. } => return true,
            Account::NotConfigured => self.empty(
                ui,
                "Add your Spotify Client ID",
                "Put it in config.toml under [spotify] client_id, then restart NoWave.",
            ),
            Account::Connecting(error) => {
                let body = match error {
                    Some(e) => format!("{e} NoWave keeps trying."),
                    None => "Restoring your login.".to_owned(),
                };
                self.empty(ui, "Connecting to Spotify", &body);
            }
            Account::LoggingIn => {
                self.empty(ui, "Finish logging in", "Approve NoWave in the browser window that just opened.");
                let mut cancel = false;
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    cancel = pill(ui, "Cancel", false).clicked();
                });
                if cancel {
                    let _ = self.web.send(WebCmd::CancelLogin);
                }
            }
            Account::LoggedOut => {
                self.empty(ui, "Log in to search and see your library", "Spotify's login page opens in your browser.");
                let mut clicked = false;
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    clicked = pill(ui, "Log in to Spotify", true).clicked();
                });
                if clicked {
                    self.login();
                }
            }
        }
        false
    }

    pub(super) fn queue(&mut self, ui: &mut egui::Ui) {
        if !self.ready() {
            self.empty(
                ui,
                "Your queue appears here",
                &format!("Once Soloist is ready, play something on {} to see what's next.", self.device_name),
            );
            return;
        }
        let queue = &self.player.queue;
        if queue.is_empty() {
            self.empty(ui, "Nothing queued", "Play an album or playlist, or add songs to the queue in Spotify.");
            return;
        }
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut section = None;
            for (i, item) in queue.iter().enumerate() {
                if section != Some(item.source) {
                    section = Some(item.source);
                    let title = match item.source {
                        Source::Queue => "Next in queue",
                        Source::Autoplay => "Autoplay",
                        Source::Context | Source::Unknown => "Next up",
                    };
                    self.section(ui, title);
                }
                let t = &item.track;
                let row = Row {
                    number: Some(i + 1),
                    title: &t.title,
                    subtitle: &t.artists,
                    explicit: t.explicit,
                    duration_ms: Some(t.duration_ms),
                    opens: false,
                };
                let (_, resp) = self.row(ui, row, false);
                if let Some(a) = self.row_menu(&resp, &t.uri, true) {
                    action = Some(a);
                }
            }
        });
        if let Some(a) = action {
            self.act(a);
        }
    }

    pub(super) fn search(&mut self, ui: &mut egui::Ui) {
        if !self.require_login(ui) {
            return;
        }
        let id = ui.make_persistent_id("search-box");
        let focused = ui.memory(|m| m.has_focus(id));
        let mut submit = false;
        Frame::new()
            .fill(RAISED)
            .stroke(Stroke::new(1.0, if focused { TEXT } else { RAISED }))
            .corner_radius(20)
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(self.icon(Icon::Search, 15.0).color(MUTED));
                    let w = ui.available_width() - if self.searching { 28.0 } else { 0.0 };
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .id(id)
                            .frame(Frame::new())
                            .hint_text(RichText::new("Search songs, albums, artists and playlists").color(MUTED))
                            .text_color(TEXT)
                            .desired_width(w),
                    );
                    if edit.changed() {
                        self.fonts.cover(ui.ctx(), &self.query);
                    }
                    submit = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if std::mem::take(&mut self.focus_search) {
                        edit.request_focus();
                    }
                    if self.searching {
                        ui.spinner();
                    }
                });
            });
        let query = self.query.trim().to_owned();
        if submit && !query.is_empty() {
            self.searching = true;
            self.web_error = None;
            self.last_search = query.clone();
            let _ = self.web.send(WebCmd::Search(query));
        }

        let Some((q, results)) = &self.results else {
            self.empty(ui, "Find something to play", "Type a search and press Enter. Results play on this device.");
            return;
        };
        let can_play = self.ready();
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if [&results.tracks, &results.albums, &results.artists, &results.playlists].iter().all(|v| v.is_empty()) {
                self.empty(
                    ui,
                    &format!("No results for \u{201C}{q}\u{201D}"),
                    "Check the spelling, or try fewer words.",
                );
            }
            for (title, items, numbered) in [
                ("Songs", &results.tracks, true),
                ("Albums", &results.albums, false),
                ("Artists", &results.artists, false),
                ("Playlists", &results.playlists, false),
            ] {
                if items.is_empty() {
                    continue;
                }
                self.section(ui, title);
                if let Some(a) = self.item_rows(ui, items, numbered, can_play) {
                    action = Some(a);
                }
            }
        });
        if let Some(a) = action {
            self.act(a);
        }
    }

    pub(super) fn playlists_tab(&mut self, ui: &mut egui::Ui) {
        if !self.require_login(ui) {
            return;
        }
        if self.open.is_some() {
            self.playlist_page(ui);
            return;
        }
        if self.playlists.is_none() && !self.loading_playlists && self.web_error.is_none() {
            self.loading_playlists = true;
            let _ = self.web.send(WebCmd::LoadPlaylists);
        }
        let summary = match &self.playlists {
            Some(p) if p.len() == 1 => "1 playlist".to_owned(),
            Some(p) => format!("{} playlists", p.len()),
            None => String::new(),
        };
        if self.list_header(ui, None, "Your playlists", &summary, self.loading_playlists).0 {
            self.web_error = None;
            self.loading_playlists = true;
            let _ = self.web.send(WebCmd::LoadPlaylists);
        }
        let Some(items) = &self.playlists else { return };
        if items.is_empty() {
            self.empty(ui, "No playlists yet", "Playlists you make or save in Spotify show up here.");
            return;
        }
        let can_play = self.ready();
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (i, item) in items.iter().enumerate() {
                let (play, resp) = self.row(ui, Row { opens: true, ..item_row(item, None) }, can_play);
                if play {
                    action = Some(RowAction::Play(item.uri.clone()));
                } else if resp.clicked() {
                    action = Some(RowAction::Open(i));
                }
                if let Some(a) = self.row_menu(&resp, &item.uri, can_play) {
                    action = Some(a);
                }
            }
        });
        if let Some(a) = action {
            self.act(a);
        }
    }

    /// One playlist's songs, opened from the Playlists tab.
    pub(super) fn playlist_page(&mut self, ui: &mut egui::Ui) {
        let Some(open) = &self.open else { return };
        let back = ui
            .add(egui::Button::new(RichText::new("\u{2190}  Your playlists").small().color(MUTED)).frame(false))
            .on_hover_text("Back (Esc)")
            .clicked();
        ui.add_space(4.0);
        let can_play = self.ready();
        let summary = match open.total {
            Some(n) => format!("{} · {n} songs", open.item.detail.split(" · ").next().unwrap_or_default()),
            None => open.item.detail.clone(),
        };
        let (refresh, all) = self.list_header(ui, Some(can_play), &open.item.name, &summary, open.loading);
        let mut action = all.then(|| RowAction::Play(open.item.uri.clone()));
        let mut more = false;
        // Songs already listed stay when a refresh or "Load more" fails.
        if let Some((e, _)) = open.failed.as_ref().filter(|_| !open.tracks.is_empty()) {
            self.notice(ui, &Notice { alert: true, text: e.clone(), link: None });
            ui.add_space(8.0);
        }
        if let Some((e, refused)) = open.failed.as_ref().filter(|_| open.tracks.is_empty()) {
            let (title, body) = if *refused {
                (
                    "Spotify won't list these songs",
                    "It shares the songs of playlists you own. You can still play this one with the play button.",
                )
            } else {
                ("Couldn't load this playlist", "Use the refresh button to try again.")
            };
            self.empty(ui, title, body);
            ui.vertical_centered(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new(e).small().color(MUTED));
            });
        } else if open.total == Some(0) {
            self.empty(ui, "This playlist is empty", "Songs added in Spotify show up here.");
        } else {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if let Some(a) = self.item_rows(ui, &open.tracks, true, can_play) {
                    action = Some(a);
                }
                if open.total.is_some_and(|t| open.next < t) {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        more = ui.add_enabled_ui(!open.loading, |ui| pill(ui, "Load more", false)).inner.clicked();
                    });
                    ui.add_space(12.0);
                }
            });
        }
        if back {
            self.open = None;
            return;
        }
        if let Some(o) = self.open.as_mut()
            && (refresh || more)
        {
            o.loading = true;
            o.failed = None;
            let offset = if refresh { 0 } else { o.next };
            let _ = self.web.send(WebCmd::LoadPlaylist { uri: o.item.uri.clone(), offset });
        }
        if let Some(a) = action {
            self.act(a);
        }
    }

    pub(super) fn recent_tab(&mut self, ui: &mut egui::Ui) {
        if !self.require_login(ui) {
            return;
        }
        if self.recent.is_none() && !self.loading_recent && self.web_error.is_none() {
            self.loading_recent = true;
            let _ = self.web.send(WebCmd::LoadRecent);
        }
        let summary = match &self.recent {
            Some(r) if !r.is_empty() => "Your last 50 plays, newest first".to_owned(),
            _ => String::new(),
        };
        if self.list_header(ui, None, "Recently played", &summary, self.loading_recent).0 {
            self.web_error = None;
            self.loading_recent = true;
            let _ = self.web.send(WebCmd::LoadRecent);
        }
        let Some(items) = &self.recent else { return };
        if items.is_empty() {
            self.empty(ui, "Nothing played yet", "Songs you play on any device show up here.");
            return;
        }
        let can_play = self.ready();
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            action = self.item_rows(ui, items, true, can_play);
        });
        if let Some(a) = action {
            self.act(a);
        }
    }

    pub(super) fn liked_tab(&mut self, ui: &mut egui::Ui) {
        if !self.require_login(ui) {
            return;
        }
        if self.liked_total.is_none() && !self.loading_liked && self.web_error.is_none() {
            self.loading_liked = true;
            let _ = self.web.send(WebCmd::LoadLiked(0));
        }
        let can_play = self.ready();
        let collection = match &self.account {
            Account::LoggedIn { id, .. } if !id.is_empty() => Some(format!("spotify:user:{id}:collection")),
            _ => None,
        };
        let summary = match self.liked_total {
            Some(1) => "1 song".to_owned(),
            Some(n) => format!("{n} songs"),
            None => String::new(),
        };
        let mut play = None;
        let (refresh, all) =
            self.list_header(ui, collection.as_ref().map(|_| can_play), "Liked Songs", &summary, self.loading_liked);
        if refresh {
            self.web_error = None;
            self.loading_liked = true;
            let _ = self.web.send(WebCmd::LoadLiked(0));
        }
        if all {
            play = collection;
        }
        if self.liked_total == Some(0) {
            self.empty(ui, "No liked songs yet", "Songs you like in Spotify show up here.");
        }
        let mut more = false;
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            action = self.item_rows(ui, &self.liked, true, can_play);
            if self.liked_total.is_some_and(|t| self.liked_next < t) {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    more = ui.add_enabled_ui(!self.loading_liked, |ui| pill(ui, "Load more", false)).inner.clicked();
                });
                ui.add_space(12.0);
            }
        });
        if more {
            self.loading_liked = true;
            let _ = self.web.send(WebCmd::LoadLiked(self.liked_next));
        }
        if let Some(uri) = play {
            self.play(uri);
        }
        if let Some(a) = action {
            self.act(a);
        }
    }
}
