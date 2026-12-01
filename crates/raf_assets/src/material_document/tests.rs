use super::*;
use raf_core::scene::{MaterialAsset, MaterialRef, SceneGraph};
use std::path::{Path, PathBuf};

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "raf-material-document-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(root.join("assets/materials")).expect("create temporary project");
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

fn populated_asset() -> MaterialAsset {
    let mut asset = MaterialAsset::default();
    asset.name = "Painted metal".to_string();
    asset.albedo = [0.2, 0.3, 0.4, 0.9];
    asset.base_color_texture = Some("textures/painted/base.png".to_string());
    asset.metallic = 0.25;
    asset.roughness = 0.75;
    asset.metallic_roughness_texture = Some("textures/painted/mr.png".to_string());
    asset.normal_texture = Some("textures/painted/normal.png".to_string());
    asset.normal_scale = 0.5;
    asset.emissive = [1.0, 0.5, 0.25];
    asset.emissive_texture = Some("textures/painted/emissive.png".to_string());
    asset.occlusion_texture = Some("textures/painted/ao.png".to_string());
    asset.occlusion_strength = 0.75;
    asset.alpha_mode = raf_core::scene::MaterialAlphaMode::Mask;
    asset.alpha_cutoff = 0.35;
    asset.double_sided = true;
    asset.texture_tiling = [2.0, 0.5];
    asset
}

fn write_png(project: &TempProject, relative: &str, width: u32, height: u32) {
    let file = project.assets().join(relative);
    std::fs::create_dir_all(file.parent().expect("image parent directory")).unwrap();
    image::RgbaImage::from_pixel(width, height, image::Rgba([12, 34, 56, 255]))
        .save(&file)
        .expect("write test image");
}

fn assert_no_temporary_files(directory: &Path) {
    for entry in std::fs::read_dir(directory).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            !name.ends_with(".tmp"),
            "temporary file '{name}' survived the atomic save"
        );
    }
}

#[test]
fn material_document_roundtrips_ron_and_json_with_normalized_textures() {
    let project = TempProject::new();
    let mut document = MaterialDocument::new(populated_asset());
    document.metadata.notes = "authored in the roundtrip test".to_string();
    document.asset.base_color_texture = Some("assets/textures/painted/base.png".to_string());
    document.asset.normal_texture = Some("./textures\\painted\\normal.png".to_string());

    let saved = save_material_document(project.path(), "materials/paint.rafmat", &document)
        .expect("save RON material document");
    assert_eq!(
        saved.asset.base_color_texture.as_deref(),
        Some("textures/painted/base.png"),
        "the optional assets/ prefix is normalized exactly once"
    );
    assert_eq!(
        saved.asset.normal_texture.as_deref(),
        Some("textures/painted/normal.png")
    );
    assert!(
        saved
            .asset
            .content_hash
            .as_deref()
            .is_some_and(|hash| hash.starts_with("fnv1a64:")),
        "saving refreshes the derived content hash"
    );

    let ron_path = project.assets().join("materials/paint.rafmat");
    let ron_bytes = std::fs::read(&ron_path).unwrap();
    assert_eq!(ron_bytes.first(), Some(&b'('), "RON is the default format");
    let loaded = load_material_document(project.path(), "materials/paint.rafmat")
        .expect("load RON material document");
    assert_eq!(loaded, saved);

    let saved_json = save_material_document_as(
        project.path(),
        "materials/paint.rafmat",
        &document,
        MaterialDocumentFormat::Json,
    )
    .expect("save JSON material document");
    assert_eq!(
        saved_json, saved,
        "the canonical payload is format independent"
    );
    let json_bytes = std::fs::read(&ron_path).unwrap();
    assert_eq!(json_bytes.first(), Some(&b'{'), "JSON object document");
    let loaded_json = load_material_document(project.path(), "materials/paint.rafmat")
        .expect("load JSON material document");
    assert_eq!(loaded_json, saved);

    let mut unknown_version = saved.clone();
    unknown_version.format_version = MATERIAL_DOCUMENT_VERSION + 1;
    assert!(
        save_material_document(project.path(), "materials/future.rafmat", &unknown_version)
            .is_err(),
        "unsupported document versions must not be written"
    );
}

#[test]
fn material_document_save_is_atomic_and_rejects_accidental_overwrite_on_create() {
    let project = TempProject::new();
    let mut first = MaterialDocument::new(populated_asset());
    first.asset.name = "First".to_string();

    let target = "materials/nested/paint.rafmat";
    save_material_document(project.path(), target, &first).expect("atomic first save");
    let file = project.assets().join(target);
    assert!(file.is_file(), "nested parent directories are created");
    assert_no_temporary_files(file.parent().unwrap());

    let mut second = MaterialDocument::new(populated_asset());
    second.asset.name = "Second".to_string();
    save_material_document(project.path(), target, &second).expect("atomic replacement");
    assert_eq!(
        load_material_document(project.path(), target)
            .expect("reload replaced document")
            .asset
            .name,
        "Second"
    );
    assert_no_temporary_files(file.parent().unwrap());

    let error = create_material_document(project.path(), target, &second)
        .expect_err("create must not overwrite an existing document");
    assert!(error.contains("already exists"));
    assert_eq!(
        load_material_document(project.path(), target)
            .expect("existing document survives rejected create")
            .asset
            .name,
        "Second"
    );
}

#[test]
fn material_document_references_reject_escaping_double_prefix_and_wrong_extensions() {
    for invalid in [
        "",
        "../escape.rafmat",
        "materials/../../escape.rafmat",
        "/absolute.rafmat",
        "C:/materials/steel.rafmat",
        "assets/assets/materials/steel.rafmat",
        "materials//steel.rafmat",
        "materials/steel.rafmat/",
        "materials/steel.png",
        "materials/steel",
    ] {
        assert!(
            normalize_material_document_reference(invalid).is_err(),
            "'{invalid}' must be rejected"
        );
    }

    assert_eq!(
        normalize_material_document_reference("assets/materials/steel.rafmat").unwrap(),
        "materials/steel.rafmat"
    );
    assert_eq!(
        normalize_material_document_reference("./materials\\steel.rafmat").unwrap(),
        "materials/steel.rafmat"
    );
    assert_eq!(
        normalize_material_document_reference("materials/steel.RAFMAT").unwrap(),
        "materials/steel.RAFMAT",
        "the extension check is case-insensitive but the path keeps its case"
    );
    assert!(is_material_document_reference("materials/steel.rafmat"));

    let project = TempProject::new();
    let document = MaterialDocument::new(populated_asset());
    assert!(
        save_material_document(project.path(), "../escape.rafmat", &document).is_err(),
        "save must reject traversal before touching disk"
    );
    assert!(
        load_material_document(project.path(), "assets/assets/materials/steel.rafmat").is_err(),
        "load must reject a double assets prefix"
    );
}

#[test]
fn material_texture_normalization_is_single_pass_and_rejects_unsafe_paths() {
    assert_eq!(
        normalize_material_texture_reference("./textures\\Painted\\Base.PNG").unwrap(),
        "textures/Painted/Base.PNG"
    );
    assert_eq!(
        normalize_material_texture_reference("assets/textures/base.png").unwrap(),
        "textures/base.png"
    );
    assert_eq!(
        normalize_material_texture_reference("embedded:image/12").unwrap(),
        "embedded:image/12",
        "embedded markers are portable provenance"
    );

    let once = normalize_material_texture_reference("./assets/textures/base.png").unwrap();
    let twice = normalize_material_texture_reference(&once).unwrap();
    assert_eq!(once, twice, "normalization must be idempotent");

    for invalid in [
        "",
        "../base.png",
        "/absolute/base.png",
        "C:/textures/base.png",
        "assets/assets/textures/base.png",
        "textures//base.png",
        "textures/base.psd",
        "textures/base",
        "embedded:image/not-a-number",
        "embedded:buffer/0",
    ] {
        assert!(
            normalize_material_texture_reference(invalid).is_err(),
            "'{invalid}' must be rejected"
        );
    }

    let mut asset = populated_asset();
    asset.base_color_texture = Some("assets/textures/painted/base.png".to_string());
    normalize_material_asset(&mut asset).expect("normalize material asset");
    assert_eq!(
        asset.base_color_texture.as_deref(),
        Some("textures/painted/base.png")
    );
    assert!(asset
        .content_hash
        .as_deref()
        .is_some_and(|hash| hash.starts_with("fnv1a64:")));

    let stable_hash = asset.content_hash.clone();
    normalize_material_asset(&mut asset).expect("normalizing twice is stable");
    assert_eq!(asset.content_hash, stable_hash);
}

#[test]
fn material_content_hash_is_stable_across_formats_and_ignores_the_stored_hash() {
    let project = TempProject::new();
    let asset = populated_asset();
    let hash = material_asset_content_hash(&asset).expect("hash populated asset");
    assert!(hash.starts_with("fnv1a64:"));
    assert_eq!(hash.len(), "fnv1a64:".len() + 16);

    let mut with_stored_hash = asset.clone();
    with_stored_hash.content_hash = Some("fnv1a64:0000000000000000".to_string());
    assert_eq!(
        material_asset_content_hash(&with_stored_hash).unwrap(),
        hash,
        "the stored hash is derived metadata and is excluded"
    );

    let document = MaterialDocument::new(asset.clone());
    let ron = save_material_document(project.path(), "materials/one.rafmat", &document)
        .expect("save RON");
    let json = save_material_document_as(
        project.path(),
        "materials/two.rafmat",
        &document,
        MaterialDocumentFormat::Json,
    )
    .expect("save JSON");
    assert_eq!(ron.asset.content_hash.as_deref(), Some(hash.as_str()));
    assert_eq!(json.asset.content_hash.as_deref(), Some(hash.as_str()));
    let loaded_ron = load_material_document(project.path(), "materials/one.rafmat").unwrap();
    let loaded_json = load_material_document(project.path(), "materials/two.rafmat").unwrap();
    assert_eq!(
        loaded_ron.asset.content_hash,
        loaded_json.asset.content_hash
    );

    let mut changed = asset;
    changed.roughness = 0.125;
    assert_ne!(
        material_asset_content_hash(&changed).unwrap(),
        hash,
        "changing a material field changes the hash"
    );

    let mut raw_reference = with_stored_hash;
    raw_reference.base_color_texture = Some("assets/textures/painted/base.png".to_string());
    let mut normalized_reference = raw_reference.clone();
    normalize_material_asset(&mut normalized_reference).unwrap();
    assert_eq!(
        material_asset_content_hash(&normalized_reference).unwrap(),
        material_asset_content_hash(&{
            let mut canonical = normalized_reference.clone();
            canonical.base_color_texture = Some("textures/painted/base.png".to_string());
            canonical
        })
        .unwrap(),
        "normalizing a reference before hashing keeps the hash canonical"
    );
}

#[test]
fn material_path_wins_over_inline_and_broken_paths_fall_back_with_diagnostics() {
    let project = TempProject::new();
    let mut document = MaterialDocument::new(populated_asset());
    document.asset.name = "Document paint".to_string();
    save_material_document(project.path(), "materials/paint.rafmat", &document)
        .expect("save shared document");

    let mut inline = MaterialAsset::default();
    inline.name = "Inline paint".to_string();

    let linked = MaterialRef {
        path: Some("materials/paint.rafmat".to_string()),
        asset: inline.clone(),
    };
    let resolved = resolve_material_ref(project.path(), &linked);
    assert_eq!(resolved.source, MaterialResolutionSource::Document);
    assert_eq!(resolved.asset.name, "Document paint");
    assert_eq!(resolved.document.as_deref(), Some("materials/paint.rafmat"));
    assert!(!resolved.has_diagnostic());

    let inline_reference = MaterialRef::inline(inline.clone());
    let resolved = resolve_material_ref(project.path(), &inline_reference);
    assert_eq!(resolved.source, MaterialResolutionSource::Inline);
    assert_eq!(resolved.asset.name, "Inline paint");
    assert!(!resolved.has_diagnostic());

    let missing = MaterialRef {
        path: Some("materials/missing.rafmat".to_string()),
        asset: inline.clone(),
    };
    let resolved = resolve_material_ref(project.path(), &missing);
    assert_eq!(resolved.source, MaterialResolutionSource::InlineFallback);
    assert_eq!(resolved.asset.name, "Inline paint");
    let diagnostic = resolved.diagnostic.expect("missing path must be explicit");
    assert!(diagnostic.contains("could not be loaded"), "{diagnostic}");
    assert!(diagnostic.contains("missing.rafmat"), "{diagnostic}");

    let invalid_path = MaterialRef {
        path: Some("../escape.rafmat".to_string()),
        asset: inline.clone(),
    };
    let resolved = resolve_material_ref(project.path(), &invalid_path);
    assert_eq!(resolved.source, MaterialResolutionSource::InlineFallback);
    assert_eq!(resolved.asset.name, "Inline paint");
    let diagnostic = resolved.diagnostic.expect("invalid path must be explicit");
    assert!(diagnostic.contains("invalid"), "{diagnostic}");

    std::fs::write(
        project.assets().join("materials/broken.rafmat"),
        b"(format_version: 1, asset: (roughness: 9.0))",
    )
    .unwrap();
    let broken_document = MaterialRef {
        path: Some("materials/broken.rafmat".to_string()),
        asset: inline.clone(),
    };
    let resolved = resolve_material_ref(project.path(), &broken_document);
    assert_eq!(resolved.source, MaterialResolutionSource::InlineFallback);
    assert_eq!(resolved.asset.name, "Inline paint");
    assert!(resolved
        .diagnostic
        .as_deref()
        .is_some_and(|diagnostic| diagnostic.contains("could not be loaded")));

    let mut upgraded = linked.clone();
    let resolution = upgrade_material_ref(project.path(), &mut upgraded);
    assert!(resolution.is_document());
    assert_eq!(upgraded.asset.name, "Document paint");

    let mut untouched = broken_document.clone();
    let snapshot = untouched.asset.clone();
    let resolution = upgrade_material_ref(project.path(), &mut untouched);
    assert_eq!(
        resolution.source,
        MaterialResolutionSource::InlineFallback,
        "a broken path must never upgrade the snapshot"
    );
    assert_eq!(untouched.asset, snapshot);
}

#[test]
fn material_document_cache_is_bounded_and_invalidates_on_content_change() {
    let project = TempProject::new();
    let mut cache = MaterialDocumentCache::new(2);
    assert_eq!(cache.capacity(), 2);

    let mut first = MaterialDocument::new(populated_asset());
    first.asset.name = "First".to_string();
    save_material_document(project.path(), "materials/cache.rafmat", &first)
        .expect("save first cache document");
    let loaded = cache
        .load_material_document(project.path(), "materials/cache.rafmat")
        .expect("cache first load");
    assert_eq!(loaded.asset.name, "First");
    assert_eq!(cache.len(), 1);
    assert!(!cache.is_empty());

    let other_project = TempProject::new();
    let mut other = MaterialDocument::new(populated_asset());
    other.asset.name = "Other project".to_string();
    save_material_document(other_project.path(), "materials/cache.rafmat", &other)
        .expect("save same relative path in another project");
    let loaded = cache
        .load_material_document(other_project.path(), "materials/cache.rafmat")
        .expect("cache keeps projects separate");
    assert_eq!(
        loaded.asset.name, "Other project",
        "cache keys must include the project root"
    );
    assert_eq!(cache.len(), 2);

    cache.invalidate(project.path(), "materials/cache.rafmat");
    assert_eq!(
        cache.len(),
        1,
        "invalidate removes only the addressed project"
    );
    assert_eq!(
        cache
            .load_material_document(other_project.path(), "materials/cache.rafmat")
            .expect("the other project stays cached")
            .asset
            .name,
        "Other project"
    );

    let mut second = MaterialDocument::new(populated_asset());
    second.asset.name = "Second".to_string();
    save_material_document(project.path(), "materials/cache.rafmat", &second)
        .expect("replace cache document");
    let loaded = cache
        .load_material_document(project.path(), "materials/cache.rafmat")
        .expect("cache detects changed content");
    assert_eq!(
        loaded.asset.name, "Second",
        "a changed file invalidates the cached bytes even at the same path"
    );
    assert_eq!(cache.len(), 2);

    for index in 0..3 {
        let mut document = MaterialDocument::new(populated_asset());
        document.asset.name = format!("Cache {index}");
        let reference = format!("materials/cache-{index}.rafmat");
        save_material_document(project.path(), &reference, &document)
            .expect("save bounded cache document");
        cache
            .load_material_document(project.path(), &reference)
            .expect("load bounded cache document");
    }
    assert!(
        cache.len() <= 2,
        "the cache must evict entries above its configured capacity"
    );

    cache.clear();
    assert!(cache.is_empty());
}

#[test]
fn material_image_catalog_lists_dimensions_formats_and_validates_slots() {
    let project = TempProject::new();
    write_png(&project, "textures/wall.png", 16, 8);
    write_png(&project, "textures/nested/normal.png", 4, 4);
    std::fs::write(project.assets().join("textures/notes.txt"), b"not an image").unwrap();
    std::fs::write(project.assets().join("textures/broken.png"), b"not a png").unwrap();
    std::fs::write(project.assets().join("textures/unsupported.psd"), b"psd").unwrap();

    let images = list_material_image_assets(project.path()).expect("list images");
    let paths: Vec<&str> = images.iter().map(|image| image.path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["textures/nested/normal.png", "textures/wall.png"],
        "only decodable project images are listed, sorted by path"
    );
    let wall = images
        .iter()
        .find(|image| image.path == "textures/wall.png")
        .expect("wall image row");
    assert_eq!(wall.format, MaterialImageFormat::Png);
    assert_eq!((wall.width, wall.height), (16, 8));
    assert!(wall.bytes > 0);

    let selected = validate_material_texture_for_slot(
        project.path(),
        MaterialTextureSlot::BaseColor,
        "assets/textures/wall.png",
    )
    .expect("valid base-color choice");
    assert_eq!(selected.path, "textures/wall.png");
    assert_eq!((selected.width, selected.height), (16, 8));

    let missing = validate_material_texture_for_slot(
        project.path(),
        MaterialTextureSlot::Normal,
        "textures/missing.png",
    )
    .expect_err("missing texture must be rejected");
    assert!(missing.contains("normal texture"), "{missing}");
    assert!(missing.contains("was not found"), "{missing}");

    let embedded = validate_material_texture_for_slot(
        project.path(),
        MaterialTextureSlot::BaseColor,
        "embedded:image/0",
    )
    .expect_err("embedded markers are not project files");
    assert!(embedded.contains("embedded GLB marker"), "{embedded}");

    let unsupported = validate_material_texture_for_slot(
        project.path(),
        MaterialTextureSlot::Emissive,
        "textures/unsupported.psd",
    )
    .expect_err("unsupported extension must be rejected");
    assert!(
        unsupported.contains("unsupported extension"),
        "{unsupported}"
    );

    let traversal = validate_material_texture_for_slot(
        project.path(),
        MaterialTextureSlot::Occlusion,
        "../wall.png",
    )
    .expect_err("traversal must be rejected");
    assert!(traversal.contains("occlusion texture"), "{traversal}");

    let mut material = MaterialAsset::default();
    MaterialTextureSlot::BaseColor
        .set_reference(&mut material, Some("textures/wall.png".to_string()));
    assert_eq!(
        MaterialTextureSlot::BaseColor.reference(&material),
        Some("textures/wall.png")
    );
    assert_eq!(MaterialTextureSlot::Normal.reference(&material), None);
}

#[test]
fn scene_material_resolution_upgrades_documents_and_reports_fallbacks() {
    let project = TempProject::new();
    let mut document = MaterialDocument::new(populated_asset());
    document.asset.name = "Shared".to_string();
    save_material_document(project.path(), "materials/shared.rafmat", &document)
        .expect("save shared scene document");

    let mut scene = SceneGraph::new();
    let linked = scene.add_root("Linked");
    let broken = scene.add_root("Broken");
    let inline = scene.add_root("Inline");
    scene.get_mut(linked).unwrap().material = Some(MaterialRef {
        path: Some("materials/shared.rafmat".to_string()),
        asset: MaterialAsset::default(),
    });
    scene.get_mut(broken).unwrap().material = Some(MaterialRef {
        path: Some("materials/missing.rafmat".to_string()),
        asset: MaterialAsset::default(),
    });
    scene.get_mut(inline).unwrap().material = Some(MaterialRef::inline(populated_asset()));

    let report = resolve_scene_materials(project.path(), &mut scene);
    assert_eq!(report.upgraded, 1);
    assert_eq!(report.fallbacks, 1);
    assert_eq!(report.diagnostics.len(), 1);
    assert!(report.diagnostics[0].contains("Broken"));
    assert_eq!(
        scene
            .get(linked)
            .unwrap()
            .material
            .as_ref()
            .unwrap()
            .asset
            .name,
        "Shared"
    );
    assert_eq!(
        scene
            .get(broken)
            .unwrap()
            .material
            .as_ref()
            .unwrap()
            .asset
            .name,
        MaterialAsset::default().name
    );
}
