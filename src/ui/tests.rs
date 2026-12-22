use super::*;

type Sent = (tokio::sync::mpsc::UnboundedReceiver<Cmd>, tokio::sync::mpsc::UnboundedReceiver<WebCmd>);

/// A logged-in app with a track playing, and the commands it sends.
fn app(ctx: &egui::Context) -> (App, Sent) {
    let (cmd, cmds) = tokio::sync::mpsc::unbounded_channel();
    let (web, webs) = tokio::sync::mpsc::unbounded_channel();
    let events = std::sync::mpsc::channel().1;
    let mut app = App::new(events, cmd, web, &Config::default(), None, Fonts::new(ctx), false);
    app.socket = true;
    app.logged_in = Some(true);
    app.account = Account::LoggedIn { name: "n".into(), id: "u".into() };
    app.player.track = Some(track("spotify:track:1"));
    app.player.actions = ["play", "seek", "skip_next"].map(String::from).to_vec();
    (app, (cmds, webs))
}

fn track(uri: &str) -> Track {
    Track {
        uri: uri.into(),
        title: "T".into(),
        artists: "A".into(),
        album: "Al".into(),
        duration_ms: 200_000.0,
        ..Default::default()
    }
}

fn item(uri: &str) -> Item {
    Item { uri: uri.into(), name: "I".into(), detail: "D".into(), explicit: false, duration_ms: None }
}

fn error(source: webapi::Source) -> Event {
    Event::Web(WebEvent::Error { source, message: "no".into(), refused: false })
}

#[test]
fn heart_goes_back_when_saving_fails() {
    let ctx = egui::Context::default();
    let (mut app, mut sent) = app(&ctx);
    app.saved = Some(("spotify:track:1".into(), false));
    app.toggle_saved();
    assert!(app.saved.as_ref().unwrap().1);
    assert!(matches!(sent.1.try_recv(), Ok(WebCmd::Save { saved: true, .. })));
    app.apply(error(webapi::Source::Save { uri: "spotify:track:1".into(), saved: true }), &ctx);
    assert!(!app.saved.as_ref().unwrap().1);
    assert_eq!(app.notices().len(), 1); // the Queue tab says why
}

#[test]
fn liked_songs_follow_the_heart_without_reloading() {
    let ctx = egui::Context::default();
    let (mut app, mut sent) = app(&ctx);
    app.liked = vec![item("spotify:track:2")];
    (app.liked_next, app.liked_total) = (1, Some(5));
    app.update_liked("spotify:track:1", true);
    assert_eq!((app.liked[0].uri.as_str(), app.liked_next, app.liked_total), ("spotify:track:1", 2, Some(6)));
    app.update_liked("spotify:track:1", false);
    assert_eq!((app.liked.len(), app.liked_next, app.liked_total), (1, 1, Some(5)));
    assert!(sent.1.try_recv().is_err());
}

#[test]
fn errors_reach_only_their_own_view() {
    let ctx = egui::Context::default();
    let (mut app, _sent) = app(&ctx);
    let open = |tracks| OpenList {
        item: item("spotify:playlist:1"),
        tracks,
        next: 1,
        total: Some(2),
        loading: true,
        failed: None,
    };
    app.open = Some(open(vec![item("spotify:track:2")]));
    app.loading_recent = true;
    app.apply(error(webapi::Source::Recent), &ctx);
    assert!(!app.loading_recent && app.web_error.is_none() && app.open.as_ref().unwrap().loading);
    app.apply(error(webapi::Source::Playlist("spotify:playlist:1".into())), &ctx);
    let o = app.open.as_ref().unwrap();
    assert!(!o.loading && o.failed.is_some() && o.tracks.len() == 1); // listed songs stay
}

/// Runs one frame with these keys pressed.
fn press(ctx: &egui::Context, keys: &[(egui::Modifiers, egui::Key)], mut f: impl FnMut(&mut egui::Ui)) {
    let events = keys
        .iter()
        .map(|&(modifiers, key)| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers })
        .collect();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
        events,
        ..Default::default()
    };
    ctx.run_ui(input, |ui| f(ui)).textures_delta.clear();
}

#[test]
fn enter_plays_a_focused_row() {
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    let (app, _sent) = app(&ctx);
    let items = [item("spotify:track:1"), item("spotify:track:2")];
    let mut action = None;
    let mut rows = |keys: &[(Modifiers, Key)]| {
        press(&ctx, keys, |ui| action = app.item_rows(ui, &items, true, true));
        action.take()
    };
    assert!(rows(&[]).is_none());
    rows(&[(Modifiers::NONE, Key::Tab)]);
    rows(&[]);
    assert!(matches!(rows(&[(Modifiers::NONE, Key::Enter)]), Some(RowAction::Play(u)) if u == "spotify:track:1"));
}

#[test]
fn shortcuts_work_while_a_button_has_focus() {
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    let (mut app, mut sent) = app(&ctx);
    let frame = |app: &mut App, keys: &[(Modifiers, Key)]| {
        press(&ctx, keys, |ui| {
            app.shortcuts(ui.ctx());
            let _ = ui.button("a");
        });
    };
    frame(&mut app, &[(Modifiers::NONE, Key::Space)]);
    assert!(matches!(sent.0.try_recv(), Ok(Cmd::Control(Control::Play))));
    frame(&mut app, &[(Modifiers::NONE, Key::Tab)]);
    frame(&mut app, &[]);
    assert!(ctx.memory(|m| m.focused().is_some()));
    frame(&mut app, &[(Modifiers::COMMAND, Key::ArrowRight)]);
    assert!(matches!(sent.0.try_recv(), Ok(Cmd::Control(Control::Next))));
    // Space belongs to the focused button.
    frame(&mut app, &[(Modifiers::NONE, Key::Space)]);
    assert!(sent.0.try_recv().is_err());
}

#[test]
fn arrow_keys_move_a_focused_slider_and_keep_the_focus() {
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    let mut set = None;
    let mut frame = |keys: &[(Modifiers, Key)]| {
        press(&ctx, keys, |ui| {
            ui.horizontal(|ui| {
                set = scrub(ui, 50.0, 100.0, 100.0, true, "Volume").1;
                let _ = ui.button("next");
            });
        });
        set
    };
    frame(&[]);
    frame(&[(Modifiers::NONE, Key::Tab)]);
    frame(&[]);
    assert_eq!(frame(&[(Modifiers::NONE, Key::ArrowRight)]), Some(55.0));
    assert_eq!(frame(&[(Modifiers::NONE, Key::ArrowLeft)]), Some(45.0));
}

#[test]
fn time_format() {
    assert_eq!(fmt_time(0.0), "0:00");
    assert_eq!(fmt_time(61_500.0), "1:01");
    assert_eq!(fmt_time(3_600_000.0), "60:00");
}
