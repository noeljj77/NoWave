use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub spotify: SpotifyConfig,
    pub soloist: SoloistConfig,
    pub cache: CacheConfig,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SpotifyConfig {
    pub client_id: String,
}

impl SpotifyConfig {
    /// The Client ID, unless it is missing or still the example placeholder.
    pub fn client_id(&self) -> Option<String> {
        let id = self.client_id.trim();
        (!id.is_empty() && id != "your-client-id-here").then(|| id.to_owned())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CacheConfig {
    pub image_dir: PathBuf,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self { image_dir: app_data("image-cache") }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct SoloistConfig {
    pub path: PathBuf,
    pub device_name: String,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl Default for SoloistConfig {
    fn default() -> Self {
        Self {
            path: app_data("soloist.exe"),
            device_name: "NoWave".into(),
            data_dir: app_data("soloist-data"),
            cache_dir: app_data("soloist-cache"),
        }
    }
}

/// A path in NoWave's own folder, %LOCALAPPDATA%\NoWave.
fn app_data(name: &str) -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("NoWave").join(name)
}

/// Text from a file saved as UTF-8 or UTF-16, with or without a byte-order mark (Notepad and
/// PowerShell can write any of these).
fn decode(bytes: &[u8]) -> Result<String, String> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks().0.iter().map(|&b| unit(b)).collect();
        String::from_utf16(&units).map_err(|e| e.to_string())
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).map_err(|e| e.to_string()),
        _ => String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string()),
    }
}

/// Loads config.toml from next to the executable, falling back to the working directory.
/// Returns the defaults plus a warning when the file exists but cannot be parsed.
pub fn load() -> (Config, Option<String>) {
    let candidates = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("config.toml")))
        .into_iter()
        .chain(std::iter::once(PathBuf::from("config.toml")));

    for path in candidates {
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return (Config::default(), Some(format!("Can't read {}, using defaults: {e}", path.display()))),
        };
        return match decode(&bytes).and_then(|text| toml::from_str(&text).map_err(|e| e.to_string())) {
            Ok(cfg) => {
                tracing::info!(path = %path.display(), "loaded config");
                (cfg, None)
            }
            Err(e) => (
                Config::default(),
                Some(format!("{} is invalid, using defaults: {e}", path.display())),
            ),
        };
    }
    (Config::default(), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_keeps_defaults() {
        let cfg: Config = toml::from_str(
            "[spotify]\nclient_id = \"x\"\n[soloist]\ndevice_name = \"Desk\"\n",
        )
        .unwrap();
        assert_eq!(cfg.soloist.device_name, "Desk");
        assert_eq!(cfg.soloist.path, SoloistConfig::default().path);
        assert_eq!(cfg.spotify.client_id().as_deref(), Some("x"));
        assert_eq!(Config::default().spotify.client_id(), None);
    }

    #[test]
    fn example_config_is_valid_and_matches_the_defaults() {
        let cfg: Config = toml::from_str(include_str!("../config.example.toml")).unwrap();
        assert_eq!(cfg.spotify.client_id(), None);
        assert_eq!(cfg.soloist.device_name, SoloistConfig::default().device_name);
        assert_eq!(cfg.soloist.path, SoloistConfig::default().path);
    }

    #[test]
    fn decodes_what_windows_editors_save() {
        let utf16: Vec<u8> = "\u{FEFF}a = 1".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&utf16).unwrap(), "a = 1");
        assert_eq!(decode(b"\xEF\xBB\xBFa = 1").unwrap(), "a = 1");
        assert_eq!(decode(b"a = 1").unwrap(), "a = 1");
        assert!(decode(b"\xFF").is_err());
    }
}
