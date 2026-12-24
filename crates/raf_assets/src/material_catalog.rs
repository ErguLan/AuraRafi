//! Bounded material document catalog and starter templates.
//!
//! This module is the shared catalog layer for material selectors and
//! previews. It scans `<project>/assets` recursively for `.rafmat` documents
//! with hard depth and file-count limits, skips hidden, `.aura_rafi` and
//! `target*` directories, and loads every candidate through the validated
//! document loader so references, ranges and content hashes follow the same
//! contract as scene material resolution.
//!
//! Invalid documents never abort the scan: they are reported in the returned
//! warning list while valid entries remain available to the UI.

use std::path::{Component, Path, PathBuf};

use raf_core::scene::MaterialAsset;

use crate::material_document::{
    is_material_document_reference, load_material_document, normalize_material_document_reference,
};

/// Hard cap for the number of `.rafmat` documents collected by one scan.
pub const MAX_MATERIAL_CATALOG_FILES: usize = 512;
/// Maximum directory depth walked below the project assets root.
pub const MAX_MATERIAL_CATALOG_SCAN_DEPTH: usize = 16;

/// One selectable material document in the project catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialCatalogEntry {
    /// Normalized reference relative to the project `assets` root, using `/`.
    pub reference: String,
    /// Display name stored in the material asset.
    pub name: String,
    /// Validated and canonicalized material payload.
    pub asset: MaterialAsset,
}

/// Scan the project assets tree for `.rafmat` documents.
///
/// Returns `(entries, warnings)` sorted by `name` then `reference`. The walk
/// stops after [`MAX_MATERIAL_CATALOG_FILES`] documents and reports truncation
/// as a warning. Symlinks, hidden entries, `.aura_rafi` and `target*`
/// directories are ignored. Broken or out-of-range documents are reported as
/// warnings without aborting the scan. A project without an assets directory
/// yields two empty vectors.
pub fn list_material_documents(project_root: &Path) -> (Vec<MaterialCatalogEntry>, Vec<String>) {
    let mut warnings = Vec::new();
    let Ok(assets) = project_root.join("assets").canonicalize() else {
        return (Vec::new(), warnings);
    };
    if !assets.is_dir() {
        return (Vec::new(), warnings);
    }

    let mut references = Vec::new();
    let mut truncated = false;
    collect_document_references(
        &assets,
        &assets,
        0,
        &mut references,
        &mut warnings,
        &mut truncated,
    );
    if truncated {
        warnings.push(format!(
            "Material catalog scan stopped after {MAX_MATERIAL_CATALOG_FILES} documents; remaining .rafmat files were ignored."
        ));
    }
    references.sort();

    let mut entries = Vec::with_capacity(references.len());
    for reference in references {
        let normalized = match normalize_material_document_reference(&reference) {
            Ok(normalized) => normalized,
            Err(error) => {
                warnings.push(format!(
                    "Material document '{reference}' was skipped: {error}"
                ));
                continue;
            }
        };
        match load_material_document(project_root, &normalized) {
            Ok(document) => entries.push(MaterialCatalogEntry {
                reference: normalized,
                name: document.asset.name.clone(),
                asset: document.asset,
            }),
            Err(error) => warnings.push(format!(
                "Material document '{normalized}' was skipped: {error}"
            )),
        }
    }
    entries.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.reference.cmp(&right.reference))
    });
    (entries, warnings)
}

/// Load one material document by its project asset reference.
///
/// The reference follows the same normalization rules as
/// [`crate::material_document::normalize_material_document_reference`], so an
/// optional `assets/` or `./` prefix is accepted and removed. Missing,
/// escaping, malformed or out-of-range documents return an error.
pub fn find_material_document(
    project_root: &Path,
    reference: &str,
) -> Result<MaterialCatalogEntry, String> {
    let normalized = normalize_material_document_reference(reference)?;
    let document = load_material_document(project_root, &normalized)?;
    Ok(MaterialCatalogEntry {
        reference: normalized,
        name: document.asset.name.clone(),
        asset: document.asset,
    })
}

/// Built-in starter materials created from portable scalar fields only.
///
/// Each tuple is a stable template identifier paired with a valid
/// [`MaterialAsset`]. No texture references are invented: every template is
/// fully parametric through the material parameter schema.
pub fn default_material_templates() -> Vec<(&'static str, MaterialAsset)> {
    let mut matte = MaterialAsset::new("Matte");
    matte.albedo = [0.72, 0.70, 0.66, 1.0];
    matte.metallic = 0.0;
    matte.roughness = 0.92;
    matte.occlusion_strength = 1.0;

    let mut plastic = MaterialAsset::new("Plastic");
    plastic.albedo = [0.16, 0.42, 0.74, 1.0];
    plastic.metallic = 0.0;
    plastic.roughness = 0.28;

    let mut brushed_metal = MaterialAsset::new("Brushed Metal");
    brushed_metal.albedo = [0.78, 0.80, 0.84, 1.0];
    brushed_metal.metallic = 1.0;
    brushed_metal.roughness = 0.36;
    brushed_metal.normal_scale = 0.6;

    let mut emissive = MaterialAsset::new("Emissive");
    emissive.albedo = [0.04, 0.05, 0.07, 1.0];
    emissive.metallic = 0.0;
    emissive.roughness = 0.4;
    emissive.emissive = [0.18, 0.85, 1.0];
    emissive.highlight.enabled = true;
    emissive.highlight.color = [0.18, 0.85, 1.0];
    emissive.highlight.intensity = 1.25;
    emissive.highlight.pulse_speed = 1.5;

    let mut cardboard = MaterialAsset::new("Cardboard");
    cardboard.albedo = [0.48, 0.35, 0.21, 1.0];
    cardboard.metallic = 0.0;
    cardboard.roughness = 0.88;
    cardboard.occlusion_strength = 0.8;

    let mut fruit = MaterialAsset::new("Fruit");
    fruit.albedo = [0.55, 0.12, 0.05, 1.0];
    fruit.metallic = 0.0;
    fruit.roughness = 0.34;
    fruit.normal_scale = 0.8;

    vec![
        ("matte", matte),
        ("plastic", plastic),
        ("brushed_metal", brushed_metal),
        ("emissive", emissive),
        ("cardboard", cardboard),
        ("fruit", fruit),
    ]
}

fn collect_document_references(
    assets_root: &Path,
    directory: &Path,
    depth: usize,
    references: &mut Vec<String>,
    warnings: &mut Vec<String>,
    truncated: &mut bool,
) {
    if *truncated {
        return;
    }
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(_) => {
            warnings.push(format!(
                "Material catalog directory '{}' could not be read.",
                directory.display()
            ));
            return;
        }
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if *truncated {
            return;
        }
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if metadata.is_dir() {
            if is_ignored_catalog_directory(name) {
                continue;
            }
            if depth < MAX_MATERIAL_CATALOG_SCAN_DEPTH {
                collect_document_references(
                    assets_root,
                    &path,
                    depth + 1,
                    references,
                    warnings,
                    truncated,
                );
            }
            continue;
        }
        if !metadata.is_file() || !is_material_document_reference(name) {
            continue;
        }
        let Ok(relative) = path.strip_prefix(assets_root) else {
            continue;
        };
        let Some(reference) = relative_reference(relative) else {
            warnings.push(format!(
                "Material document path '{}' is not valid UTF-8 and was skipped.",
                path.display()
            ));
            continue;
        };
        if references.len() >= MAX_MATERIAL_CATALOG_FILES {
            *truncated = true;
            return;
        }
        references.push(reference);
    }
}

fn is_ignored_catalog_directory(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.starts_with('.') || lower == ".aura_rafi" || lower.starts_with("target")
}

fn relative_reference(relative: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?.to_string()),
            _ => return None,
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material_document::{save_material_document, MaterialDocument};

    struct TempProject {
        root: PathBuf,
    }

    impl TempProject {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "raf-material-catalog-{}",
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(root.join("assets")).expect("create temporary project");
            Self { root }
        }

        fn path(&self) -> &Path {
            &self.root
        }

        fn assets(&self) -> PathBuf {
            self.root.join("assets")
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn write_material(project: &TempProject, reference: &str, asset: MaterialAsset) {
        let document = MaterialDocument::new(asset);
        save_material_document(project.path(), reference, &document)
            .expect("save valid material document");
    }

    fn named(name: &str) -> MaterialAsset {
        MaterialAsset::new(name)
    }

    #[test]
    fn catalog_scans_recursively_normalizes_and_skips_ignored_directories() {
        let project = TempProject::new();
        let mut alpha = named("Alpha");
        alpha.base_color_texture = Some("assets/textures/alpha.png".to_string());
        write_material(&project, "materials/a.rafmat", alpha);
        write_material(&project, "props/deep/b.rafmat", named("Beta"));
        write_material(&project, "materials/z.rafmat", named("Zeta"));

        write_material(&project, ".hidden/ignored.rafmat", named("Hidden"));
        write_material(&project, ".aura_rafi/ignored.rafmat", named("Internal"));
        write_material(&project, "target_debug/ignored.rafmat", named("Target"));
        write_material(
            &project,
            "nested/target_assets/ignored.rafmat",
            named("Nested Target"),
        );
        std::fs::write(
            project.assets().join("materials/broken.rafmat"),
            "not a material",
        )
        .expect("write broken document");
        std::fs::write(project.assets().join("materials/notes.txt"), "ignored")
            .expect("write unrelated file");

        let (entries, warnings) = list_material_documents(project.path());
        let references: Vec<&str> = entries
            .iter()
            .map(|entry| entry.reference.as_str())
            .collect();
        assert_eq!(
            references,
            vec![
                "materials/a.rafmat",
                "props/deep/b.rafmat",
                "materials/z.rafmat"
            ]
        );
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "Beta", "Zeta"]);
        assert_eq!(
            entries[0].asset.base_color_texture.as_deref(),
            Some("textures/alpha.png"),
            "loaded entries carry canonicalized texture references"
        );
        assert_eq!(
            warnings.len(),
            1,
            "only the broken document warns: {warnings:?}"
        );
        assert!(warnings[0].contains("materials/broken.rafmat"));
    }

    #[test]
    fn catalog_handles_missing_assets_directory_without_warnings() {
        let root = std::env::temp_dir().join(format!(
            "raf-material-catalog-empty-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).expect("create empty project");
        let (entries, warnings) = list_material_documents(&root);
        assert!(entries.is_empty());
        assert!(warnings.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn find_material_document_normalizes_and_reports_errors() {
        let project = TempProject::new();
        write_material(&project, "materials/paint.rafmat", named("Paint"));

        let entry = find_material_document(project.path(), "assets/materials/paint.rafmat")
            .expect("find material through assets prefix");
        assert_eq!(entry.reference, "materials/paint.rafmat");
        assert_eq!(entry.name, "Paint");
        assert_eq!(entry.asset.name, "Paint");

        assert!(find_material_document(project.path(), "materials/missing.rafmat").is_err());
        assert!(find_material_document(project.path(), "../escape.rafmat").is_err());
        assert!(find_material_document(project.path(), "materials/paint.png").is_err());

        std::fs::write(
            project.assets().join("materials/broken.rafmat"),
            "not a material",
        )
        .expect("write broken document");
        assert!(find_material_document(project.path(), "materials/broken.rafmat").is_err());
    }

    #[test]
    fn default_material_templates_are_valid_distinct_and_parameterized() {
        let templates = default_material_templates();
        assert_eq!(
            templates.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec!["matte", "plastic", "brushed_metal", "emissive", "cardboard", "fruit"]
        );
        for (id, asset) in &templates {
            asset
                .validate()
                .unwrap_or_else(|error| panic!("template {id} must validate: {error}"));
            assert!(
                asset.texture_references().next().is_none(),
                "template {id} must not invent texture references"
            );
            for spec in MaterialAsset::parameter_specs() {
                let value = asset
                    .parameter(spec.name)
                    .unwrap_or_else(|| panic!("template {id} missing parameter {}", spec.name));
                assert!(
                    value >= spec.min && value <= spec.max,
                    "template {id} parameter {} out of range",
                    spec.name
                );
            }
        }
        let matte = &templates[0].1;
        let plastic = &templates[1].1;
        let metal = &templates[2].1;
        let emissive = &templates[3].1;
        let cardboard = &templates[4].1;
        let fruit = &templates[5].1;
        assert!(matte.roughness > 0.8 && matte.metallic == 0.0);
        assert!(plastic.metallic == 0.0 && plastic.roughness < 0.4);
        assert!(metal.metallic == 1.0);
        assert!(emissive.emissive.iter().any(|value| *value > 0.5));
        assert!(cardboard.metallic == 0.0 && cardboard.roughness > 0.8);
        assert!(fruit.metallic == 0.0 && fruit.roughness >= 0.2 && fruit.roughness <= 0.6);
    }
}
