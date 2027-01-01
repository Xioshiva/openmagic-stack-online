//! Rooms on the disk. Every room is one text, under its code.

use rules_storage::{FileStorage, Storage};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ROOMS: &str = "rooms";
/// How long a room is kept that nobody came back to.
const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Clone)]
pub struct Store(Arc<Mutex<Box<dyn Storage + Send>>>);

#[derive(Serialize, Deserialize)]
struct Kept<T> {
    /// Seconds since 1970.
    at: u64,
    room: T,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs())
}

/// Takes this folder, and all that is in it from earlier, away from the other users of the computer.
#[cfg(unix)]
fn for_the_owner_alone(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let about = std::fs::symlink_metadata(path)?;
    if about.is_dir() {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
        for entry in std::fs::read_dir(path)? {
            for_the_owner_alone(&entry?.path())?;
        }
    } else if about.is_file() {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

impl Store {
    pub fn in_folder(folder: &Path) -> Result<Store, String> {
        let fail = |e: std::io::Error| format!("{}: {e}", folder.display());
        std::fs::create_dir_all(folder).map_err(fail)?;
        // The files hold what nobody may know during a game.
        #[cfg(unix)]
        {
            for_the_owner_alone(folder).map_err(fail)?;
            // Also what this process makes from now on.
            // Safety: sets one number of the process and cannot fail.
            unsafe { libc::umask(0o077) };
        }
        Ok(Store::new(Box::new(FileStorage::new(folder))))
    }

    pub fn new(storage: Box<dyn Storage + Send>) -> Store {
        Store(Arc::new(Mutex::new(storage)))
    }

    /// Files are slow, so this keeps others from waiting.
    async fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut dyn Storage) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let all = self.0.clone();
        let done = tokio::task::spawn_blocking(move || work(all.lock().unwrap().as_mut()));
        done.await.map_err(|e| e.to_string())?
    }

    /// `text` is JSON already.
    pub async fn save(&self, code: &str, text: String) -> Result<(), String> {
        let code = code.to_string();
        let kept = format!("{{\"at\":{},\"room\":{text}}}", now());
        self.with(move |s| s.save(ROOMS, &code, &kept)).await
    }

    pub async fn load(&self, code: &str) -> Result<Option<String>, String> {
        let name = code.to_string();
        let Some(text) = self.with(move |s| s.load(ROOMS, &name)).await? else {
            return Ok(None);
        };
        let kept: Kept<&serde_json::value::RawValue> = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        Ok(Some(kept.room.get().to_string()))
    }

    pub async fn has(&self, code: &str) -> bool {
        let code = code.to_string();
        self.with(move |s| Ok(s.load(ROOMS, &code)?.is_some()))
            .await
            .unwrap_or(false)
    }

    pub async fn forget(&self, code: &str) -> Result<(), String> {
        let code = code.to_string();
        self.with(move |s| s.delete(ROOMS, &code).map(|_| ())).await
    }

    /// Deletes rooms that are too old. Returns how many are left.
    pub async fn tidy_up(&self) -> Result<usize, String> {
        let old = now().saturating_sub(KEEP.as_secs());
        self.with(move |s| {
            let mut left = 0;
            for code in s.list(ROOMS)? {
                let text = s.load(ROOMS, &code)?.unwrap_or_default();
                let kept: Result<Kept<serde::de::IgnoredAny>, _> = serde_json::from_str(&text);
                match kept {
                    Ok(k) if k.at < old => {
                        s.delete(ROOMS, &code)?;
                    }
                    _ => left += 1,
                }
            }
            Ok(left)
        })
        .await
    }
}
