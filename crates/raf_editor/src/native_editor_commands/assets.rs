use super::*;

pub(super) fn sanitize_asset_name(value: &str) -> String {
    let value = value.trim();
    let sanitized: String = value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .take(64)
        .collect();
    if sanitized.is_empty() {
        "new_asset".to_string()
    } else {
        sanitized
    }
}

// ---------------------------------------------------------------------------
// Assets rows: one convention shared by the filesystem work and the panel
// expectation the workbench verifies against the next catalog.
// ---------------------------------------------------------------------------

/// Folder and extension a script creation publishes for `language`.
pub(super) fn asset_script_target(language: &str) -> (&'static str, &'static str) {
    match language {
        "rust" => ("scripts", "rs"),
        "cpp" => ("scripts", "cpp"),
        _ => ("scripts", "rhai"),
    }
}

/// Catalog row a script creation would publish.
pub(crate) fn asset_script_row(language: &str, name: &str) -> String {
    let (folder, extension) = asset_script_target(language);
    format!("{folder}/{}.{extension}", sanitize_asset_name(name))
}

/// Catalog row a plain file creation would publish.
pub(crate) fn asset_file_row(name: &str) -> String {
    format!("{}.txt", sanitize_asset_name(name))
}

/// Catalog row a particle asset creation would publish.
pub(crate) fn asset_particle_row(name: &str) -> String {
    format!("particles/{}.rafparticle", sanitize_asset_name(name))
}

/// Catalog row a billboard asset creation would publish.
pub(crate) fn asset_billboard_row(name: &str) -> String {
    format!("billboards/{}.rafbillboard", sanitize_asset_name(name))
}

/// Catalog row a rename would publish, keeping the file in its current folder.
pub(crate) fn asset_rename_row(row: &str, new_name: &str) -> String {
    match row.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{new_name}"),
        None => new_name.to_string(),
    }
}

/// Catalog row a duplication would publish, appending `_copy` to the stem.
pub(crate) fn asset_duplicate_row(row: &str) -> String {
    let (folder, file_name) = match row.rsplit_once('/') {
        Some((folder, file_name)) => (folder, file_name),
        None => ("", row),
    };
    let (stem, extension) = if raf_assets::animation_asset::is_animation_asset(file_name) {
        let suffix = raf_assets::animation_asset::SUFFIX;
        (
            &file_name[..file_name.len() - suffix.len()],
            Some(&suffix[1..]),
        )
    } else {
        match file_name.rsplit_once('.') {
            Some((stem, extension)) => (stem, Some(extension)),
            None => (file_name, None),
        }
    };
    let duplicated = match extension {
        Some(extension) => format!("{stem}_copy.{extension}"),
        None => format!("{stem}_copy"),
    };
    if folder.is_empty() {
        duplicated
    } else {
        format!("{folder}/{duplicated}")
    }
}

pub(super) fn bind_animation_asset(
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    data: &str,
) -> Result<(), String> {
    #[derive(serde::Deserialize)]
    struct Binding {
        target: uuid::Uuid,
        asset: Option<String>,
    }
    let binding: Binding = serde_json::from_str(data).map_err(|error| error.to_string())?;
    let project = project.ok_or("Animation binding requires an open project")?;
    let id = scene
        .iter()
        .find(|(_, node)| !node.name.is_empty() && node.uuid == binding.target)
        .map(|(id, _)| id)
        .ok_or("Animation target was removed")?;
    crate::commands::game::animation::validate_link(
        scene,
        id,
        &project.path,
        binding.asset.as_deref(),
    )?;
    runtime.mutate_scene(scene, |scene| {
        if let Some(node) = scene.get_mut(id) {
            node.animation = None;
            node.animation_asset = binding.asset;
        }
    });
    Ok(())
}

pub(super) fn animation_asset_in_use(scene: &SceneGraph, row: &str) -> bool {
    if !raf_assets::animation_asset::is_animation_asset(row) {
        return false;
    }
    let path = raf_assets::animation_asset::reference(row);
    scene.iter().any(|(_, node)| {
        !node.name.is_empty()
            && node.animation_asset.as_deref().is_some_and(|asset| {
                raf_assets::animation_asset::reference(asset).eq_ignore_ascii_case(&path)
            })
    })
}

/// Absolute path of a catalog row, or `None` for virtual built-in rows.
pub(crate) fn asset_absolute_path_of(
    project_root: &std::path::Path,
    row: &str,
) -> Option<std::path::PathBuf> {
    if row.starts_with("builtin://") {
        return None;
    }
    Some(project_root.join("assets").join(row))
}

/// Renames an asset file to a new name inside its current folder.
pub(crate) fn rename_asset_file(
    project_root: &std::path::Path,
    row: &str,
    new_name: &str,
) -> Result<(), String> {
    let source = asset_absolute_path_of(project_root, row).ok_or("builtin asset has no file")?;
    if !source.is_file() {
        return Err(format!("asset not found: {}", source.display()));
    }
    let sanitized = sanitize_asset_file_name(new_name);
    let target = source.with_file_name(&sanitized);
    if target == source {
        return Err("the new name matches the current name".to_string());
    }
    if target.exists() {
        return Err(format!("asset already exists: {}", target.display()));
    }
    std::fs::rename(&source, &target).map_err(|error| error.to_string())
}

/// Copies an asset file next to itself with a `_copy` suffix.
pub(crate) fn duplicate_asset_file(
    project_root: &std::path::Path,
    row: &str,
) -> Result<(), String> {
    let source = asset_absolute_path_of(project_root, row).ok_or("builtin asset has no file")?;
    if !source.is_file() {
        return Err(format!("asset not found: {}", source.display()));
    }
    let target_row = asset_duplicate_row(row);
    let target = asset_absolute_path_of(project_root, &target_row)
        .ok_or("duplicate target is not a file")?;
    if target.exists() {
        return Err(format!("asset already exists: {}", target.display()));
    }
    std::fs::copy(&source, &target).map_err(|error| error.to_string())?;
    Ok(())
}

/// Deletes an asset file from the project.
pub(crate) fn delete_asset_file(project_root: &std::path::Path, row: &str) -> Result<(), String> {
    let target = asset_absolute_path_of(project_root, row).ok_or("builtin asset has no file")?;
    if !target.is_file() {
        return Err(format!("asset not found: {}", target.display()));
    }
    std::fs::remove_file(&target).map_err(|error| error.to_string())
}

/// Keeps a user-typed file name but rejects separators and reserved characters.
pub(super) fn sanitize_asset_file_name(value: &str) -> String {
    let value = value.trim();
    let sanitized: String = value
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.' | ' ')
        })
        .take(96)
        .collect();
    if sanitized.is_empty() {
        "new_asset".to_string()
    } else {
        sanitized
    }
}

pub(super) fn create_asset_script(
    project_root: &std::path::Path,
    language: &str,
    name: &str,
) -> Result<(), String> {
    let (folder, extension, body) = match language {
        "rust" => (
            "scripts",
            "rs",
            "// AuraRafi script\npub fn on_update(delta_seconds: f32) { let _ = delta_seconds; }\n",
        ),
        "cpp" => (
            "scripts",
            "cpp",
            "// AuraRafi script\nvoid on_update(float delta_seconds) { (void)delta_seconds; }\n",
        ),
        _ => (
            "scripts",
            "rhai",
            "// AuraRafi script\nfn on_update(delta_seconds) { let _ = delta_seconds; }\n",
        ),
    };
    let directory = project_root.join("assets").join(folder);
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let path = directory.join(format!("{name}.{extension}"));
    if path.exists() {
        return Err(format!("asset already exists: {}", path.display()));
    }
    std::fs::write(path, body).map_err(|error| error.to_string())
}

pub(crate) fn parse_primitive_slug(value: &str) -> Option<Primitive> {
    Primitive::from_slug(value)
}
