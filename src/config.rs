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
        Self { image_dir: r"F:\Tools\NoWave\image-cache".into() }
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
            path: r"F:\Tools\soloist\soloist.exe".into(),
            device_name: "Noel Laptop".into(),
            data_dir: r"F:\Tools\NoWave\soloist-data".into(),
            cache_dir: r"F:\Tools\NoWave\soloist-cache".into(),
        }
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
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        return match toml::from_str(&text) {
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
}
