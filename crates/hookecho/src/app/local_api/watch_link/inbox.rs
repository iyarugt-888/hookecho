//! Phone comparisons wait for the foreground app. Only complete, atomically
//! published files are visible. There is one consumer under the WatchLink mutex.
use std::path::Path;
use std::time::Duration;

pub(super) fn take(legacy: &Path, ttl: Duration) -> Option<String> {
    if legacy.exists() {
        return consume(legacy, ttl);
    }
    let dir = legacy.parent()?.join("watch_requests");
    let next = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .min()?;
    consume(&next, ttl)
}

fn consume(path: &Path, ttl: Duration) -> Option<String> {
    let meta = path.metadata().ok()?;
    let valid = meta.len() <= 4096 && meta.modified().ok()?.elapsed().unwrap_or_default() < ttl;
    let text = valid.then(|| std::fs::read_to_string(path).ok()).flatten();
    std::fs::remove_file(path).ok()?;
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn inbox_drains_once_in_order_ignoring_partial_writes() {
        let dir = std::env::temp_dir().join(format!("hookecho-inbox-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let legacy = dir.join("watch_forecast.txt");
        let inbox = dir.join("watch_requests");
        fs::create_dir(&inbox).unwrap();
        for name in ["02.json", "01.json", "00.tmp"] {
            fs::write(inbox.join(name), name).unwrap();
        }
        fs::write(&legacy, "legacy").unwrap();
        let ttl = Duration::from_secs(900);
        assert_eq!(take(&legacy, ttl).as_deref(), Some("legacy"));
        assert_eq!(take(&legacy, ttl).as_deref(), Some("01.json"));
        assert_eq!(take(&legacy, ttl).as_deref(), Some("02.json"));
        assert!(take(&legacy, ttl).is_none());
        fs::write(&legacy, "x".repeat(4097)).unwrap();
        assert!(take(&legacy, ttl).is_none());
        assert!(!legacy.exists());
        fs::write(&legacy, "expired").unwrap();
        assert!(take(&legacy, Duration::ZERO).is_none());
        assert!(!legacy.exists());
        assert!(inbox.join("00.tmp").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
