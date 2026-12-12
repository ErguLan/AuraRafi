//! Bounded JSON item definitions imported into scene inventory snapshots.
use raf_core::scene::inventory::ItemDefinition;
use std::{
    io::Read,
    path::{Component, Path},
};

pub fn load(project: &Path, reference: &str) -> Result<ItemDefinition, String> {
    const LIMIT: u64 = 128 * 1024;
    let path = reference.replace('\\', "/");
    let relative = Path::new(path.strip_prefix("assets/").unwrap_or(&path));
    if !relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
        || !path.to_ascii_lowercase().ends_with(".rafitem")
    {
        return Err("Invalid item asset path".into());
    }
    let root = project.canonicalize().map_err(|e| e.to_string())?;
    let assets = root
        .join("assets")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let file = assets
        .join(relative)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if assets == root || !assets.starts_with(&root) || !file.starts_with(&assets) || !file.is_file()
    {
        return Err("Item must be a file inside project assets".into());
    }
    let mut data = Vec::new();
    std::fs::File::open(file)
        .map_err(|e| e.to_string())?
        .take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > LIMIT as usize {
        return Err("Item definition exceeds 128 KiB".into());
    }
    let definition: ItemDefinition = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    definition.validate()?;
    Ok(definition)
}

#[cfg(test)]
mod tests {
    #[test]
    fn inventory_item_document_import_validates_bounds_and_id() {
        let root = std::env::temp_dir().join(format!("item-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("assets")).unwrap();
        let path = root.join("assets/cup.rafitem");
        std::fs::write(&path, r#"{"id":"cup","price":3.5}"#).unwrap();
        assert_eq!(super::load(&root, "assets/cup.rafitem").unwrap().price, 3.5);
        assert!(super::load(&root, "../cup.rafitem").is_err());
        std::fs::write(&path, r#"{"id":"cup","max_stack":0}"#).unwrap();
        assert!(super::load(&root, "cup.rafitem").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
