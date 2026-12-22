//! Windows fonts: Segoe UI and icons at startup, fallbacks when a title needs them.

use super::*;

pub(super) const ICON_FONTS: [&str; 2] = [r"C:\Windows\Fonts\segmdl2.ttf", r"C:\Windows\Fonts\SegoeIcons.ttf"];

pub(super) const UI_FONT: &str = r"C:\Windows\Fonts\segoeui.ttf";

pub(super) const UI_SEMIBOLD_FONT: &str = r"C:\Windows\Fonts\seguisb.ttf";

/// egui fonts plus Windows fonts: Segoe UI for text and the media icon font at startup, and a
/// fallback font only when a title first needs a character the loaded fonts lack
/// (CJK fonts are 13+ MB each).
pub struct Fonts {
    defs: egui::FontDefinitions,
    /// The text font and the fallback files added so far, in lookup order.
    loaded: Vec<&'static str>,
    /// Fonts read for coverage checks, by file; None when the file is missing. The bytes are
    /// shared with `defs`, and only fonts in use are kept.
    files: HashMap<&'static str, Option<egui::FontData>>,
    /// Characters already looked up.
    seen: HashSet<char>,
    pub icons: bool,
}

/// Windows fonts tried, in order, for a character Segoe UI lacks: (file, collection index).
pub(super) const FALLBACKS: [(&str, u32); 10] = [
    ("seguisym.ttf", 0), // symbols, arrows, dingbats, many emoji in outline
    ("seguiemj.ttf", 0), // emoji, drawn in one colour
    ("Nirmala.ttc", 0),  // Indic scripts, incl. Malayalam, Tamil, Devanagari
    ("LeelawUI.ttf", 0), // Thai, Lao
    ("YuGothR.ttc", 0),  // Japanese and CJK ideographs
    ("malgun.ttf", 0),   // Korean
    ("ebrima.ttf", 0),   // African scripts
    ("seguihis.ttf", 0), // historic scripts
    ("cambria.ttc", 1),  // Cambria Math: styled letters such as bold or script maths letters
    ("micross.ttf", 0),  // broad last resort
];

impl Fonts {
    pub fn new(ctx: &egui::Context) -> Self {
        let mut defs = egui::FontDefinitions::default();
        let add = |defs: &mut egui::FontDefinitions, name: &str, path: &str| {
            let bytes = std::fs::read(path).ok()?;
            defs.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
            Some(())
        };
        let ui = add(&mut defs, "ui", UI_FONT).is_some();
        let semi = add(&mut defs, "ui-semibold", UI_SEMIBOLD_FONT).is_some();
        let icons = ICON_FONTS.iter().any(|p| add(&mut defs, "icons", p).is_some());

        let proportional = defs.families.entry(FontFamily::Proportional).or_default();
        if ui {
            proportional.insert(0, "ui".into());
        }
        let mut strong = proportional.clone();
        if semi {
            strong.insert(0, "ui-semibold".into());
        }
        defs.families.insert(FontFamily::Name("semibold".into()), strong);
        if icons {
            defs.families.insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
        }
        ctx.set_fonts(defs.clone());
        Fonts { defs, loaded: vec!["segoeui.ttf"], files: HashMap::new(), seen: HashSet::new(), icons }
    }

    /// Loads a fallback font for any character in `text` that the loaded fonts lack.
    pub(super) fn cover(&mut self, ctx: &egui::Context, text: &str) {
        let mut changed = false;
        for c in text.chars() {
            // Latin, Greek and Cyrillic are in Segoe UI; zero-width characters and selectors draw nothing.
            let invisible = matches!(c, '\u{200B}'..='\u{200F}' | '\u{FE00}'..='\u{FE0F}');
            if (c as u32) < 0x0500 || invisible || !self.seen.insert(c) {
                continue;
            }
            let loaded = self.loaded.clone();
            if loaded.into_iter().any(|f| self.has_glyph(f, index_of(f), c)) {
                continue;
            }
            let Some(&(file, index)) = FALLBACKS.iter().find(|(f, i)| self.has_glyph(f, *i, c)) else {
                continue;
            };
            let Some(Some(data)) = self.files.get(file) else { continue };
            let mut data = data.clone();
            data.index = index;
            self.defs.font_data.insert(file.into(), Arc::new(data));
            let icons = FontFamily::Name("icons".into());
            for (family, fonts) in self.defs.families.iter_mut() {
                if *family != icons {
                    fonts.push(file.into());
                }
            }
            self.loaded.push(file);
            tracing::info!(file, "loaded fallback font");
            changed = true;
        }
        let loaded = &self.loaded;
        self.files.retain(|f, _| loaded.contains(f));
        if changed {
            ctx.set_fonts(self.defs.clone());
        }
    }

    pub(super) fn has_glyph(&mut self, file: &'static str, index: u32, c: char) -> bool {
        use skrifa::MetadataProvider;
        let font = self
            .files
            .entry(file)
            .or_insert_with(|| std::fs::read(format!(r"C:\Windows\Fonts\{file}")).ok().map(egui::FontData::from_owned));
        font.as_ref()
            .and_then(|d| skrifa::FontRef::from_index((*d.font).as_ref(), index).ok())
            .is_some_and(|f| f.charmap().map(c).is_some())
    }
}

pub(super) fn index_of(file: &str) -> u32 {
    FALLBACKS.iter().find(|(f, _)| *f == file).map_or(0, |(_, i)| *i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_fonts_cover_scripts_and_symbols() {
        let ctx = egui::Context::default();
        let mut f = Fonts::new(&ctx);
        // Malayalam, Korean, Japanese, an emoji, a control-knobs emoji with its selector, a script S.
        f.cover(&ctx, "Kiliye \u{0D05} \u{D55C} \u{65E5}\u{3042} \u{1F525} \u{1F39B}\u{FE0F} \u{1D4E2}");
        for c in ['\u{0D05}', '\u{D55C}', '\u{65E5}', '\u{3042}', '\u{1F525}', '\u{1F39B}', '\u{1D4E2}'] {
            // Build machines may lack some fonts; only characters some installed font has must be covered.
            if !FALLBACKS.iter().any(|(file, i)| f.has_glyph(file, *i, c)) {
                continue;
            }
            let loaded = f.loaded.clone();
            assert!(loaded.into_iter().any(|l| f.has_glyph(l, index_of(l), c)), "{c:?} not covered by {:?}", f.loaded);
        }
        // Plain Latin text loads nothing new.
        let before = f.loaded.len();
        f.cover(&ctx, "Plain title");
        assert_eq!(f.loaded.len(), before);
    }
}
