//! A JSON file of the app's data with a version, kept by one owner: read once, kept in memory, written whole (`write_durable`) at
//! every change. A file that cannot be read, or that a later version wrote, is an error with a sentence for the user and is not
//! overwritten. Reading what is kept never waits for a write to the disk.

use anyhow::Result;
use mango_common::{user_error, Paths};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What a kept file is: its name, its version, and the sentences that tell the user what went wrong with it.
pub trait Kept: Serialize + DeserializeOwned + Default + Clone {
    const FILE: &'static str;
    /// The version of the file's shape: it changes with every change of a field's name, meaning or unit.
    const VERSION: u32;
    /// The sentences for a file of a newer version, one that does not read as what it should be, one the disk does not give,
    /// one that cannot be written.
    fn newer() -> String;
    fn unreadable() -> String;
    fn not_read() -> String;
    fn not_saved() -> String;
}

pub struct JsonFile<F: Kept> {
    file: PathBuf,
    kept: Mutex<Arc<F>>,
    /// One change at a time; held while the file is written, so that the kept value never waits for the disk.
    writing: Mutex<()>,
}

impl<F: Kept> JsonFile<F> {
    /// Reads the file once. A missing one is the default; one that cannot be read, is not what it should be or is of a later
    /// version is an error with a sentence for the user, and the file is not touched.
    pub fn open(paths: &Paths) -> Result<JsonFile<F>> {
        let file = paths.data.join(F::FILE);
        let kept = match std::fs::read_to_string(&file) {
            Ok(text) => {
                let text = text.trim_start_matches('\u{feff}');
                let version = serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| v["version"].as_u64());
                if version.is_some_and(|v| v > u64::from(F::VERSION)) {
                    return Err(user_error(&F::newer(), file.display().to_string()));
                }
                serde_json::from_str::<F>(text).map_err(|e| user_error(&F::unreadable(), format!("{}: {e}", file.display())))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => F::default(),
            Err(e) => return Err(user_error(&F::not_read(), format!("{}: {e}", file.display()))),
        };
        Ok(JsonFile { file, kept: Mutex::new(Arc::new(kept)), writing: Mutex::new(()) })
    }

    pub fn snapshot(&self) -> Arc<F> {
        self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Changes the file and writes it whole; what is kept is what was written, and a write that fails keeps what was there.
    pub fn update(&self, change: impl FnOnce(&mut F)) -> Result<Arc<F>> {
        let _one_at_a_time = self.writing.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut next = (*self.snapshot()).clone();
        change(&mut next);
        let error = |e: &dyn std::fmt::Display| user_error(&F::not_saved(), format!("{}: {e}", self.file.display()));
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| error(&e))?;
        }
        mango_common::write_durable(&self.file, serde_json::to_string_pretty(&next)?).map_err(|e| error(&e))?;
        let next = Arc::new(next);
        *self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = next.clone();
        Ok(next)
    }
}
