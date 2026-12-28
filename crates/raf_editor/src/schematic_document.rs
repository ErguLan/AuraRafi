//! Schematic document persistence. The shared RON load/save primitives live in
//! `raf_electronics::storage` so CLI, MCP, agents and the native editor agree on
//! corrupt-file preservation, backups and atomic replacement.

pub use raf_electronics::storage::{
    load_schematic_document, save_schematic_document, DocumentLoad,
};

#[cfg(test)]
use raf_electronics::schematic::Schematic;
#[cfg(test)]
use std::path::PathBuf;
#[cfg(test)]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("raf-schematic-{tag}-{stamp}"));
        std::fs::create_dir_all(&dir).expect("temp directory");
        dir
    }

    #[test]
    fn missing_document_is_not_a_corruption() {
        let dir = temp_dir("missing");
        let path = dir.join("absent.ron");
        assert!(matches!(
            load_schematic_document(&path),
            DocumentLoad::Missing
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncated_document_is_backed_up_instead_of_discarded() {
        let dir = temp_dir("truncated");
        let path = dir.join("schematic.ron");
        let mut schematic = Schematic::new("Truncated");
        schematic.add_component(raf_electronics::component::ElectronicComponent::resistor(
            "10k",
        ));
        save_schematic_document(&path, &schematic).expect("save");
        let good = std::fs::read_to_string(&path).expect("read");
        std::fs::write(&path, &good[..good.len() / 2]).expect("truncate");

        match load_schematic_document(&path) {
            DocumentLoad::Corrupt { backup, detail } => {
                assert!(!detail.is_empty());
                let backup = backup.expect("corrupt document must be backed up");
                assert!(backup.exists());
                assert!(backup.to_string_lossy().contains("corrupt"));
                assert!(path.exists(), "the original file must survive");
            }
            _ => panic!("expected Corrupt"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_refuses_to_overwrite_an_unreadable_document() {
        let dir = temp_dir("overwrite");
        let path = dir.join("schematic.ron");
        std::fs::write(&path, "( this is not a schematic").expect("write");

        let error = save_schematic_document(&path, &Schematic::new("Empty"))
            .expect_err("unreadable document must not be overwritten");
        assert!(error.to_string().contains("left untouched"));
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "( this is not a schematic"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_leaves_no_temporary_file_behind() {
        let dir = temp_dir("temp");
        let path = dir.join("schematic.ron");
        save_schematic_document(&path, &Schematic::new("Clean")).expect("save");

        let entries = std::fs::read_dir(&dir)
            .expect("read dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .to_string()
            })
            .collect::<Vec<_>>();
        assert_eq!(entries, vec!["schematic.ron".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
