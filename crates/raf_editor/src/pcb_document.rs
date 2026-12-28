//! PCB document persistence. Shares the RON load/save primitives owned by
//! `raf_electronics::storage` so every transport reports and preserves
//! unreadable documents the same way.

pub use raf_electronics::storage::{load_pcb_document, save_pcb_document, DocumentLoad};

#[cfg(test)]
use raf_electronics::PcbLayout;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("raf-pcb-{tag}-{stamp}"));
        std::fs::create_dir_all(&dir).expect("temp directory");
        dir
    }

    #[test]
    fn unreadable_pcb_document_is_reported_as_corrupt() {
        let dir = temp_dir("corrupt");
        let path = dir.join("board.ron");
        std::fs::write(&path, "(unterminated").expect("write");

        match load_pcb_document(&path) {
            DocumentLoad::Corrupt { backup, .. } => {
                assert!(backup.is_some_and(|backup| backup.exists()));
            }
            _ => panic!("expected Corrupt"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pcb_round_trip_keeps_the_document() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("board.ron");
        let layout = PcbLayout::new("Board");
        save_pcb_document(&path, &layout).expect("save");

        match load_pcb_document(&path) {
            DocumentLoad::Loaded(loaded) => assert_eq!(loaded.name, "Board"),
            _ => panic!("expected Loaded"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
