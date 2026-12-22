//! Colours, icons and the black-and-white egui style.

use super::*;

// Black and white only: one black ground, three raised greys, white and one muted text tone.
pub(super) const BG: Color32 = Color32::BLACK;

pub(super) const SURFACE: Color32 = Color32::from_gray(0x12);

pub(super) const RAISED: Color32 = Color32::from_gray(0x1F);

pub(super) const HOVER: Color32 = Color32::from_gray(0x2A);

pub(super) const ROW_HOVER: Color32 = Color32::from_gray(0x1A);

pub(super) const POPUP: Color32 = Color32::from_gray(0x28);

pub(super) const RAIL: Color32 = Color32::from_gray(0x4D);

pub(super) const OUTLINE: Color32 = Color32::from_gray(0x72);

pub(super) const TEXT: Color32 = Color32::WHITE;

/// Secondary text: 10:1 on black, 9:1 on the content surface.
pub(super) const MUTED: Color32 = Color32::from_gray(0xB3);

/// Media icons: a Segoe MDL2 Assets glyph and a text fallback.
#[derive(Clone, Copy)]
pub(super) enum Icon {
    Play,
    Pause,
    Previous,
    Next,
    Shuffle,
    RepeatAll,
    RepeatOne,
    Volume,
    Mute,
    More,
    Search,
    Refresh,
    Warning,
    Info,
    Music,
    Heart,
    HeartFill,
    Mini,
    Expand,
}

impl Icon {
    pub(super) fn glyph(self) -> (&'static str, &'static str) {
        match self {
            Icon::Play => ("\u{E768}", "Play"),
            Icon::Pause => ("\u{E769}", "Pause"),
            Icon::Previous => ("\u{E892}", "Prev"),
            Icon::Next => ("\u{E893}", "Next"),
            Icon::Shuffle => ("\u{E8B1}", "Shuffle"),
            Icon::RepeatAll => ("\u{E8EE}", "Repeat"),
            Icon::RepeatOne => ("\u{E8ED}", "Repeat 1"),
            Icon::Volume => ("\u{E767}", "Vol"),
            Icon::Mute => ("\u{E74F}", "Muted"),
            Icon::More => ("\u{E712}", "Menu"),
            Icon::Search => ("\u{E721}", ""),
            Icon::Refresh => ("\u{E72C}", "Refresh"),
            Icon::Warning => ("\u{E7BA}", "!"),
            Icon::Info => ("\u{E946}", "i"),
            Icon::Music => ("\u{E8D6}", ""),
            Icon::Heart => ("\u{EB51}", "Like"),
            Icon::HeartFill => ("\u{EB52}", "Liked"),
            Icon::Mini => ("\u{E73F}", "Mini"),
            Icon::Expand => ("\u{E740}", "Full"),
        }
    }
}

/// NoWave's window icon.
pub fn app_icon() -> egui::IconData {
    let img = image::load_from_memory(include_bytes!("../../assets/nowave.png")).expect("bundled icon").into_rgba8();
    egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() }
}

pub(super) fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// The black-and-white theme, applied regardless of the Windows light/dark setting.
pub fn install_style(ctx: &egui::Context) {
    use egui::TextStyle;
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Heading, semibold(20.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(14.0, 6.0);
        s.interaction.selectable_labels = false;

        let v = &mut s.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = BG;
        v.window_fill = POPUP;
        v.window_stroke = Stroke::NONE;
        v.faint_bg_color = SURFACE;
        v.extreme_bg_color = RAISED;
        v.hyperlink_color = TEXT;
        v.warn_fg_color = TEXT;
        v.error_fg_color = TEXT;
        v.selection.bg_fill = Color32::from_gray(0x5A);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(6);

        let w = &mut v.widgets;
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.bg_stroke = Stroke::new(1.0, HOVER);
        w.noninteractive.bg_fill = SURFACE;
        for (state, fill, fg) in [
            (&mut w.inactive, RAISED, MUTED),
            (&mut w.hovered, Color32::from_gray(0x3E), TEXT),
            (&mut w.active, Color32::from_gray(0x4A), TEXT),
            (&mut w.open, Color32::from_gray(0x3E), TEXT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke = Stroke::new(1.5, fg);
            state.corner_radius = CornerRadius::same(4);
            state.expansion = 0.0;
        }
    });
}
