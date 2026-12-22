//! On-disk album-art cache with a size cap; least recently used files are evicted first.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub struct ImageCache {
    dir: PathBuf,
    cap_bytes: u64,
    http: reqwest::Client,
}

impl ImageCache {
    pub fn new(dir: PathBuf, cap_bytes: u64) -> Self {
        Self { dir, cap_bytes, http: crate::webapi::http_client() }
    }

    /// Image bytes for `url`, from disk when cached, otherwise downloaded and stored.
    pub async fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        let path = self.path(url);
        if let Ok(bytes) = std::fs::read(&path) {
            // Bump mtime so eviction keeps recently shown art.
            let _ = std::fs::File::options().write(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
            return Ok(bytes);
        }

        let resp = self.http.get(url).send().await.map_err(|e| e.to_string())?;
        let bytes = resp.error_for_status().map_err(|e| e.to_string())?.bytes().await.map_err(|e| e.to_string())?;
        // Write beside it and rename, so a crash can't leave half an image under the real name.
        let part = path.with_extension("part");
        if std::fs::create_dir_all(&self.dir).is_ok()
            && std::fs::write(&part, &bytes).is_ok()
            && std::fs::rename(&part, &path).is_ok()
        {
            prune(&self.dir, self.cap_bytes);
        }
        Ok(bytes.to_vec())
    }

    /// Drops a cached file that turned out not to be an image, so it's downloaded again.
    pub fn forget(&self, url: &str) {
        let _ = std::fs::remove_file(self.path(url));
    }

    fn path(&self, url: &str) -> PathBuf {
        let mut h = DefaultHasher::new();
        url.hash(&mut h);
        self.dir.join(format!("{:016x}.img", h.finish()))
    }
}

fn prune(dir: &Path, cap_bytes: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            let m = e.metadata().ok()?;
            m.is_file().then(|| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= cap_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn prune_removes_oldest_until_under_cap() {
        let dir = std::env::temp_dir().join(format!("nowave-cache-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let base = SystemTime::now() - Duration::from_secs(100);
        for (i, name) in ["old", "mid", "new"].iter().enumerate() {
            let p = dir.join(name);
            std::fs::write(&p, [0u8; 10]).unwrap();
            let f = std::fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(base + Duration::from_secs(i as u64 * 10)).unwrap();
        }
        prune(&dir, 20);
        assert!(!dir.join("old").exists());
        assert!(dir.join("mid").exists() && dir.join("new").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
