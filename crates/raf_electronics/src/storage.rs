//! Filesystem helpers for Electronics document persistence.
//!
//! Schematic and PCB documents are user-authored data, so writes must never
//! leave a half-written file behind. Everything in this module goes through
//! [`write_atomic`].

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Writes `contents` to `path` atomically: a sibling temporary file is written,
/// flushed and then renamed over the destination so a crash mid-write can never
/// leave a truncated document behind.
///
/// The parent directory is created when missing. Each writer owns a unique
/// temporary file. A failed replacement always preserves the old destination.
pub fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let temporary = temporary_path(path);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let write_result = (|| -> std::io::Result<()> {
        file.write_all(contents.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);

    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }

    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(rename_error) => {
            let _ = fs::remove_file(&temporary);
            Err(rename_error)
        }
    }
}

/// Sibling path used while writing, kept next to the destination so the final
/// rename never crosses a filesystem boundary.
fn temporary_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".to_string());
    name.push_str(&format!(".{}.tmp", uuid::Uuid::new_v4()));
    path.with_file_name(name)
}

/// Result of reading a persisted RON document from disk.
///
/// `Missing` is an ordinary first run. `Corrupt` means the bytes exist but the
/// document could not be parsed, so the original file is preserved and a
/// timestamped backup is written next to it before anything else runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentLoad<T> {
    Missing,
    Loaded(T),
    Corrupt {
        /// Suffix copy written next to the original before anything else ran.
        backup: Option<PathBuf>,
        /// Human-readable cause for diagnostics and logs.
        detail: String,
    },
}

/// Reads and parses a RON document, keeping an unreadable file untouched.
pub fn load_ron_document<T, P>(path: &Path, parse: P) -> DocumentLoad<T>
where
    T: serde::de::DeserializeOwned,
    P: Fn(&str) -> Result<T, String>,
{
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return DocumentLoad::Missing;
        }
        Err(error) => {
            return DocumentLoad::Corrupt {
                backup: None,
                detail: format!("read failed: {error}"),
            };
        }
    };
    match parse(&raw) {
        Ok(value) => DocumentLoad::Loaded(value),
        Err(detail) => DocumentLoad::Corrupt {
            backup: backup_unreadable_document(path, &raw),
            detail: format!("parse failed: {detail}"),
        },
    }
}

/// Copies an unreadable document next to itself so the original bytes survive
/// whatever the caller does next.
pub fn backup_unreadable_document(path: &Path, raw: &str) -> Option<PathBuf> {
    let stem = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("document");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    let backup = path.with_file_name(format!("{stem}.corrupt-{stamp}.bak"));
    fs::write(&backup, raw).ok().map(|()| backup)
}

/// Serializes `value` and replaces `path` in one step through [`write_atomic`].
pub fn write_ron_document<T, S>(path: &Path, value: &T, serialize: S) -> Result<(), String>
where
    T: serde::Serialize,
    S: Fn(&T) -> Result<String, String>,
{
    let serialized = serialize(value)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
    }
    write_atomic(path, &serialized).map_err(|error| error.to_string())
}

/// Refuses to write over a document that exists but cannot be parsed.
pub fn refuse_overwrite_of_unreadable_document<T, P>(path: &Path, parse: P) -> Result<(), String>
where
    T: serde::de::DeserializeOwned,
    P: Fn(&str) -> Result<T, String>,
{
    if !path.exists() {
        return Ok(());
    }
    let raw = fs::read_to_string(path).map_err(|error| error.to_string())?;
    if parse(&raw).is_ok() {
        return Ok(());
    }
    Err(format!(
        "{} exists but could not be read as a document; it was left untouched",
        path.display()
    ))
}

pub fn load_schematic_document(path: &Path) -> DocumentLoad<crate::schematic::Schematic> {
    load_ron_document(path, |raw| {
        ron::from_str::<crate::schematic::Schematic>(raw).map_err(|error| error.to_string())
    })
}

pub fn save_schematic_document(
    path: &Path,
    schematic: &crate::schematic::Schematic,
) -> Result<(), String> {
    refuse_overwrite_of_unreadable_document::<crate::schematic::Schematic, _>(path, |raw| {
        ron::from_str::<crate::schematic::Schematic>(raw).map_err(|error| error.to_string())
    })?;
    write_ron_document(path, schematic, |value| {
        ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default())
            .map_err(|error| error.to_string())
    })
}

pub fn load_pcb_document(path: &Path) -> DocumentLoad<crate::pcb::layout::PcbLayout> {
    load_ron_document(path, |raw| {
        ron::from_str::<crate::pcb::layout::PcbLayout>(raw).map_err(|error| error.to_string())
    })
}

pub fn save_pcb_document(
    path: &Path,
    layout: &crate::pcb::layout::PcbLayout,
) -> Result<(), String> {
    refuse_overwrite_of_unreadable_document::<crate::pcb::layout::PcbLayout, _>(path, |raw| {
        ron::from_str::<crate::pcb::layout::PcbLayout>(raw).map_err(|error| error.to_string())
    })?;
    write_ron_document(path, layout, |value| {
        ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default())
            .map_err(|error| error.to_string())
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn scratch_dir() -> PathBuf {
        std::env::temp_dir().join(format!("raf_electronics_storage_{}", Uuid::new_v4()))
    }

    fn leftover_temp_files(root: &Path) -> Vec<PathBuf> {
        fs::read_dir(root)
            .expect("scratch directory readable")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().map(|ext| ext == "tmp").unwrap_or(false))
            .collect()
    }

    #[test]
    fn write_atomic_creates_parents_replaces_content_and_leaves_no_temp() {
        let root = scratch_dir();
        let document = root.join("nested").join("board.ron");

        write_atomic(&document, "first").expect("first write");
        assert_eq!(fs::read_to_string(&document).expect("first read"), "first");

        // Second write exercises the "destination already exists" path.
        write_atomic(&document, "second").expect("second write");
        assert_eq!(
            fs::read_to_string(&document).expect("second read"),
            "second"
        );

        assert!(
            leftover_temp_files(document.parent().expect("document parent")).is_empty(),
            "the temporary file must not survive a successful write"
        );

        fs::remove_dir_all(&root).expect("scratch cleanup");
    }

    #[test]
    fn concurrent_writers_never_share_or_delete_a_temporary_file() {
        let root = scratch_dir();
        let path = root.join("shared.ron");
        write_atomic(&path, "original").unwrap();
        let writers: Vec<_> = (0..8)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let contents = i.to_string().repeat(65536);
                    write_atomic(&path, &contents).unwrap();
                    contents
                })
            })
            .collect();
        let complete: Vec<_> = writers.into_iter().map(|t| t.join().unwrap()).collect();
        assert!(complete.contains(&fs::read_to_string(path).unwrap()));
        assert!(leftover_temp_files(&root).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_replacement_keeps_destination_and_cleans_own_temporary_file() {
        let root = scratch_dir();
        let path = root.join("existing-directory");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("keep"), "original").unwrap();
        assert!(write_atomic(&path, "replacement").is_err());
        assert_eq!(fs::read_to_string(path.join("keep")).unwrap(), "original");
        assert!(leftover_temp_files(&root).is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
