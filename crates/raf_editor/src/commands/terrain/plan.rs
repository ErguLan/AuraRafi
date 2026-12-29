use super::*;
use std::collections::BTreeMap;

struct PlanOp {
    name: String,
    params: Value,
}

struct ShadowGuard {
    path: PathBuf,
    cleaned: bool,
}

impl ShadowGuard {
    fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("raf-terrain-plan-{}", Uuid::new_v4()));
        std::fs::create_dir_all(path.join("assets"))
            .map_err(|error| format!("Cannot create terrain plan shadow directory: {error}"))?;
        Ok(Self {
            path,
            cleaned: false,
        })
    }

    fn cleanup(mut self) -> Result<(), String> {
        self.cleaned = true;
        if self.path.exists() {
            std::fs::remove_dir_all(&self.path).map_err(|error| {
                format!(
                    "Cannot remove terrain plan shadow directory '{}': {error}",
                    self.path.display()
                )
            })?;
        }
        Ok(())
    }
}

impl Drop for ShadowGuard {
    fn drop(&mut self) {
        if !self.cleaned && self.path.exists() {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

fn parse_plan_operations(command: &ParsedCommand) -> Result<Vec<PlanOp>, String> {
    let structured = ["operations", "ops", "plan", "steps"]
        .iter()
        .find_map(|name| command.structured_arg(name))
        .cloned();
    let parsed = if let Some(value) = structured {
        value
    } else {
        let raw = ["operations", "ops", "plan", "steps"]
            .iter()
            .find_map(|name| command.arg(name))
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| {
                "terrain.apply_plan requires operations=[{name, params}, ...] (or ops/plan/steps)."
                    .to_string()
            })?;
        serde_json::from_str::<Value>(raw)
            .map_err(|error| format!("operations must be a valid JSON array: {error}"))?
    };
    let array = parsed
        .as_array()
        .ok_or_else(|| "operations must be a JSON array of {name, params} objects.".to_string())?;
    let mut operations = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let object = item
            .as_object()
            .ok_or_else(|| format!("operations[{index}] must be an object."))?;
        let raw_name = object
            .get("name")
            .or_else(|| object.get("command"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| format!("operations[{index}].name is required."))?;
        let name = raw_name.trim_start_matches('/').to_string();
        if !name.starts_with("terrain.") {
            return Err(format!(
                "operations[{index}] '{}' is not a terrain command.",
                name
            ));
        }
        if matches!(
            name.as_str(),
            "terrain.apply_plan" | "terrain.undo" | "terrain.redo"
        ) {
            return Err(format!(
                "operations[{index}] '{}' cannot be nested inside terrain.apply_plan.",
                name
            ));
        }
        let params = match object.get("params") {
            None | Some(Value::Null) => Value::Object(Default::default()),
            Some(Value::String(text)) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    Value::Object(Default::default())
                } else {
                    let parsed: Value = serde_json::from_str(trimmed).map_err(|error| {
                        format!("operations[{index}].params must be a JSON object: {error}")
                    })?;
                    if !parsed.is_object() {
                        return Err(format!(
                            "operations[{index}].params must be a JSON object."
                        ));
                    }
                    parsed
                }
            }
            Some(value) if value.is_object() => value.clone(),
            Some(_) => {
                return Err(format!(
                    "operations[{index}].params must be an object or a JSON object string."
                ))
            }
        };
        operations.push(PlanOp { name, params });
    }
    Ok(operations)
}

fn json_value_to_arg(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null => String::new(),
        Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}

fn build_child_command(op: &PlanOp, plan_path: Option<&str>) -> ParsedCommand {
    let mut params = op
        .params
        .as_object()
        .cloned()
        .unwrap_or_default();
    if let Some(path) = plan_path {
        let has_reference = params.contains_key("path")
            || params.contains_key("asset")
            || params.contains_key("terrain");
        if !has_reference {
            params.insert("path".to_string(), Value::String(path.to_string()));
        }
    }
    let value = Value::Object(params.clone());
    let mut args = BTreeMap::new();
    for (key, param) in &params {
        args.insert(key.clone(), json_value_to_arg(param));
    }
    ParsedCommand {
        raw: format!("/{}{}", op.name, value),
        name: op.name.clone(),
        args,
        positional: Vec::new(),
        structured_args: Some(value),
    }
}

fn copy_file_relative(
    source_base: &Path,
    destination_base: &Path,
    relative: &Path,
    baseline: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    let source = source_base.join(relative);
    let destination = destination_base.join(relative);
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Cannot create shadow directory: {error}"))?;
    }
    std::fs::copy(&source, &destination).map_err(|error| {
        format!(
            "Cannot copy terrain asset '{}' into plan shadow: {error}",
            source.display()
        )
    })?;
    baseline.insert(relative.to_path_buf());
    Ok(())
}

fn copy_tree_files(
    source_dir: &Path,
    source_base: &Path,
    destination_base: &Path,
    baseline: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    if !source_dir.is_dir() {
        return Ok(());
    }
    let mut pending = vec![source_dir.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = std::fs::read_dir(&directory).map_err(|error| {
            format!(
                "Cannot read terrain asset directory '{}': {error}",
                directory.display()
            )
        })?;
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                pending.push(path);
            } else if file_type.is_file() {
                let Ok(relative) = path.strip_prefix(source_base) else {
                    continue;
                };
                copy_file_relative(source_base, destination_base, relative, baseline)?;
            }
        }
    }
    Ok(())
}

fn collect_shadow_inputs(
    real_assets: &Path,
    shadow_assets: &Path,
) -> Result<(BTreeSet<PathBuf>, BTreeSet<PathBuf>), String> {
    let mut baseline = BTreeSet::new();
    let mut chunk_dirs = BTreeSet::new();
    let mut rterrain_files = Vec::new();
    if real_assets.is_dir() {
        let mut pending = vec![real_assets.to_path_buf()];
        while let Some(directory) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_dir() {
                    if entry.file_name().to_string_lossy().eq_ignore_ascii_case("chunks") {
                        if let Ok(relative) = path.strip_prefix(real_assets) {
                            if relative
                                .components()
                                .all(|component| matches!(component, std::path::Component::Normal(_)))
                            {
                                chunk_dirs.insert(relative.to_path_buf());
                            }
                        }
                        copy_tree_files(&path, real_assets, shadow_assets, &mut baseline)?;
                    } else {
                        pending.push(path);
                    }
                } else if file_type.is_file()
                    && path
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("rterrain"))
                {
                    if let Ok(relative) = path.strip_prefix(real_assets) {
                        rterrain_files.push(relative.to_path_buf());
                    }
                }
            }
        }
    }
    rterrain_files.sort();
    for relative in &rterrain_files {
        copy_file_relative(real_assets, shadow_assets, relative, &mut baseline)?;
        if let Some(parent) = relative.parent() {
            let chunks_relative = if parent.as_os_str().is_empty() {
                PathBuf::from("chunks")
            } else {
                parent.join("chunks")
            };
            chunk_dirs.insert(chunks_relative.clone());
            copy_tree_files(
                &real_assets.join(&chunks_relative),
                real_assets,
                shadow_assets,
                &mut baseline,
            )?;
        } else {
            chunk_dirs.insert(PathBuf::from("chunks"));
            copy_tree_files(
                &real_assets.join("chunks"),
                real_assets,
                shadow_assets,
                &mut baseline,
            )?;
        }
    }
    for special in ["terrain/recipes", "terrain-surface-v1"] {
        let relative = PathBuf::from(special);
        copy_tree_files(
            &real_assets.join(&relative),
            real_assets,
            shadow_assets,
            &mut baseline,
        )?;
    }
    Ok((baseline, chunk_dirs))
}

fn collect_relative_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    if !root.is_dir() {
        return Ok(files);
    }
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = std::fs::read_dir(&directory)
            .map_err(|error| format!("Cannot read shadow directory: {error}"))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                pending.push(path);
            } else if file_type.is_file() {
                let Ok(relative) = path.strip_prefix(root) else {
                    continue;
                };
                if relative
                    .components()
                    .all(|component| matches!(component, std::path::Component::Normal(_)))
                {
                    files.push(relative.to_path_buf());
                }
            }
        }
    }
    files.sort();
    Ok(files)
}

fn chunks_dir_for_manifest(relative: &Path) -> PathBuf {
    match relative.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("chunks"),
        _ => PathBuf::from("chunks"),
    }
}

fn operation_path_hint(op: &PlanOp) -> Option<String> {
    let object = op.params.as_object()?;
    for key in ["path", "asset", "terrain"] {
        if let Some(Value::String(text)) = object.get(key) {
            let trimmed = text.trim();
            if trimmed
                .to_ascii_lowercase()
                .ends_with(raf_core::terrain::TERRAIN_MANIFEST_EXTENSION)
            {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

struct PrimaryAsset {
    reference: String,
    real_path: PathBuf,
    shadow_path: PathBuf,
}

fn find_primary_asset(
    root: &Path,
    plan_path: Option<&str>,
    operations: &[PlanOp],
    shadow_rel_files: &[PathBuf],
) -> Result<Option<PrimaryAsset>, String> {
    let real_assets = root.join("assets");
    let shadow_assets = std::env::temp_dir();
    let _ = shadow_assets;
    for candidate in plan_path
        .map(str::to_string)
        .into_iter()
        .chain(operations.iter().filter_map(operation_path_hint))
    {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok((reference, path)) = resolve_terrain_reference(root, trimmed) {
            return Ok(Some(PrimaryAsset {
                reference: reference.clone(),
                real_path: path,
                shadow_path: PathBuf::new(),
            }));
        }
    }
    let _ = real_assets;
    if let Some(relative) = shadow_rel_files.iter().find(|relative| {
        relative
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rterrain"))
    }) {
        let reference = relative.to_string_lossy().replace('\\', "/");
        return Ok(Some(PrimaryAsset {
            reference,
            real_path: root.join("assets").join(relative),
            shadow_path: PathBuf::new(),
        }));
    }
    Ok(None)
}

fn operation_row(index: usize, op: &PlanOp, output: &CommandOutput) -> Value {
    json!({
        "index": index,
        "name": op.name,
        "ok": true,
        "changed": output.changed,
        "level": "info",
        "data": output.json,
    })
}

fn operation_error_message(output: &CommandOutput) -> String {
    output
        .lines
        .first()
        .cloned()
        .filter(|line| !line.trim().is_empty())
        .unwrap_or_else(|| output.json.to_string())
}

fn execute_plan_operations(
    shadow_root: &Path,
    scene: &mut Option<&mut SceneGraph>,
    operations: &[PlanOp],
    plan_path: Option<&str>,
) -> Result<(Vec<Value>, Option<SceneGraph>), String> {
    let _suppression = history::suppress_history();
    let mut rows = Vec::with_capacity(operations.len());
    if let Some(caller_scene) = scene.as_deref() {
        let mut shadow_scene = caller_scene.clone();
        for (index, op) in operations.iter().enumerate() {
            let child = build_child_command(op, plan_path);
            let output = execute_with_scene(&child, Some(shadow_root), &mut shadow_scene);
            if output.level == crate::commands::CommandLevel::Error {
                return Err(format!(
                    "Plan operation {index} '{}' failed: {}",
                    op.name,
                    operation_error_message(&output)
                ));
            }
            rows.push(operation_row(index, op, &output));
        }
        Ok((rows, Some(shadow_scene)))
    } else {
        for (index, op) in operations.iter().enumerate() {
            let child = build_child_command(op, plan_path);
            let output = execute(&child, Some(shadow_root));
            if output.level == crate::commands::CommandLevel::Error {
                return Err(format!(
                    "Plan operation {index} '{}' failed: {}",
                    op.name,
                    operation_error_message(&output)
                ));
            }
            rows.push(operation_row(index, op, &output));
        }
        Ok((rows, None))
    }
}

pub(super) fn run_apply_plan(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
) -> Result<CommandOutput, String> {
    let operations = parse_plan_operations(command)?;
    let atomic = bool_arg(command, &["atomic"])?.unwrap_or(true);
    if !dry_run && !atomic {
        return run_direct_plan(command, project_root, scene, &operations, atomic);
    }
    let shadow = ShadowGuard::new()?;
    let shadow_root = shadow.path.clone();
    let result = run_atomic_plan(
        command,
        project_root,
        scene,
        dry_run,
        atomic,
        &operations,
        &shadow_root,
    );
    let cleanup = shadow.cleanup();
    match result {
        Ok(mut output) => {
            if let Err(error) = cleanup {
                if let Some(object) = output.json.as_object_mut() {
                    let warnings = object
                        .entry("warnings".to_string())
                        .or_insert_with(|| json!([]));
                    if let Some(array) = warnings.as_array_mut() {
                        array.push(json!(error));
                    } else {
                        *warnings = json!([error]);
                    }
                }
                output.lines.push(error);
            }
            Ok(output)
        }
        Err(error) => {
            let _ = cleanup;
            Err(error)
        }
    }
}

fn run_atomic_plan(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    dry_run: bool,
    atomic: bool,
    operations: &[PlanOp],
    shadow_root: &Path,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let real_assets = root.join("assets");
    let shadow_assets = shadow_root.join("assets");
    let (baseline, mut chunk_dirs) = collect_shadow_inputs(&real_assets, &shadow_assets)?;
    let plan_path = asset_reference_arg(command).map(str::to_string);
    let before_scene = scene.as_deref().cloned();
    let (rows, shadow_scene) =
        execute_plan_operations(shadow_root, scene, operations, plan_path.as_deref())?;
    let shadow_rel_files = collect_relative_files(&shadow_assets)?;
    let shadow_set: BTreeSet<PathBuf> = shadow_rel_files.iter().cloned().collect();
    for relative in &shadow_rel_files {
        if relative
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rterrain"))
        {
            chunk_dirs.insert(chunks_dir_for_manifest(relative));
        }
    }
    let mut primary = find_primary_asset(
        root,
        plan_path.as_deref(),
        operations,
        &shadow_rel_files,
    )?;
    let mut primary_outside_assets = false;
    if let Some(asset) = primary.as_mut() {
        if let Ok(relative) = asset.real_path.strip_prefix(&real_assets) {
            asset.shadow_path = shadow_assets.join(relative);
        } else {
            primary_outside_assets = true;
        }
    }
    if primary_outside_assets {
        primary = None;
    }
    let before_manifest = primary
        .as_ref()
        .and_then(|asset| std::fs::read_to_string(&asset.real_path).ok());
    let after_manifest = primary.as_ref().and_then(|asset| {
        if asset.shadow_path.is_file() {
            std::fs::read_to_string(&asset.shadow_path).ok()
        } else {
            None
        }
    });
    let mut page_deltas = Vec::new();
    for relative in &chunk_dirs {
        let real_dir = real_assets.join(relative);
        let shadow_dir = shadow_assets.join(relative);
        let mut deltas = page_deltas_between_dirs(&real_dir, &shadow_dir)?;
        page_deltas.append(&mut deltas);
    }
    if dry_run {
        let data = json!({
            "ok": true,
            "path": primary.as_ref().map(|asset| asset.reference.clone()),
            "dry_run": true,
            "atomic": atomic,
            "operations": rows,
            "operation_count": operations.len(),
            "applied": operations.len(),
            "scene_changed": false,
            "undo_token": Value::Null,
            "warnings": [],
        });
        return Ok(CommandOutput::info(
            command.name.clone(),
            vec![format!(
                "Plan preview: {} operation(s) executed against an isolated shadow project; no files or scene nodes were written.",
                operations.len()
            )],
            data,
        ));
    }
    let mut changed_files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for relative in &shadow_rel_files {
        let shadow_path = shadow_assets.join(relative);
        let real_path = real_assets.join(relative);
        let shadow_bytes = std::fs::read(&shadow_path)
            .map_err(|error| format!("Cannot read shadow file '{}': {error}", shadow_path.display()))?;
        let unchanged = real_path.is_file()
            && std::fs::read(&real_path)
                .map(|bytes| bytes == shadow_bytes)
                .unwrap_or(false);
        if !unchanged {
            changed_files.push((relative.clone(), shadow_bytes));
        }
    }
    let deleted_files: Vec<PathBuf> = baseline
        .iter()
        .filter(|relative| !shadow_set.contains(*relative))
        .cloned()
        .collect();
    for (relative, bytes) in &changed_files {
        let real_path = real_assets.join(relative.as_path());
        asset_paths::write_atomic(&real_path, bytes).map_err(|error| {
            format!(
                "Cannot commit plan file '{}': {error}",
                real_path.display()
            )
        })?;
    }
    for relative in &deleted_files {
        let real_path = real_assets.join(relative.as_path());
        if real_path.is_file() {
            std::fs::remove_file(&real_path).map_err(|error| {
                format!(
                    "Cannot remove plan-deleted file '{}': {error}",
                    real_path.display()
                )
            })?;
        }
    }
    let mut scene_changed = false;
    let mut scene_after = None;
    if let Some(shadow_scene) = shadow_scene {
        if let Some(caller_scene) = scene.as_deref_mut() {
            *caller_scene = shadow_scene.clone();
            scene_changed = before_scene
                .as_ref()
                .map(|before| before.document_revision() != shadow_scene.document_revision())
                .unwrap_or(true);
            scene_after = Some(shadow_scene);
        }
    }
    let effective_changes =
        !changed_files.is_empty() || !deleted_files.is_empty() || scene_changed;
    let mut warnings = Vec::new();
    if let Some(asset) = &primary {
        if let Some(after) = &after_manifest {
            stroke::note_manifest_saved(&asset.real_path, after.clone());
        }
        if !page_deltas.is_empty() {
            stroke::forget_pages(&asset.real_path);
        }
        if after_manifest.is_none() && before_manifest.is_none() {
            warnings.push("Primary terrain manifest was not created by the plan.".to_string());
        }
    }
    let mut undo_token = None;
    if effective_changes {
        if let Some(asset) = &primary {
            let after_for_history = after_manifest
                .clone()
                .or_else(|| before_manifest.clone())
                .unwrap_or_default();
            let created_asset = before_manifest.is_none();
            let before_for_history = if created_asset {
                after_for_history.clone()
            } else {
                before_manifest.clone().unwrap_or_default()
            };
            // A newly created asset has no prior manifest to restore; undo
            // restores the scene while leaving the new asset files consistent.
            let history_deltas = if created_asset {
                Vec::new()
            } else {
                page_deltas.clone()
            };
            if created_asset {
                warnings.push(
                    "The plan created a new primary terrain asset; undo restores scene state and leaves the new asset files in place."
                        .to_string(),
                );
            }
            undo_token = history::record_operation(
                &asset.real_path,
                &asset.real_path,
                before_for_history,
                after_for_history,
                before_scene,
                scene_after,
                history_deltas,
                "terrain.apply_plan",
            )
            .ok()
            .map(|token| token.to_string());
        } else {
            warnings.push(
                "Plan changed files or scene state without a resolvable primary terrain manifest; no undo token was recorded."
                    .to_string(),
            );
        }
    }
    let applied = if effective_changes {
        operations.len()
    } else {
        0
    };
    let data = json!({
        "ok": true,
        "path": primary.as_ref().map(|asset| asset.reference.clone()),
        "dry_run": false,
        "atomic": atomic,
        "operations": rows,
        "operation_count": operations.len(),
        "applied": applied,
        "changed_files": changed_files.len(),
        "deleted_files": deleted_files.len(),
        "page_deltas": page_deltas.len(),
        "scene_changed": scene_changed,
        "undo_token": undo_token,
        "warnings": warnings,
    });
    let lines = vec![format!(
        "Applied {} plan operation(s): {} file(s) written, {} removed, scene_changed={}.",
        operations.len(),
        changed_files.len(),
        deleted_files.len(),
        scene_changed
    )];
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        lines,
        data,
        effective_changes,
    ))
}

fn run_direct_plan(
    command: &ParsedCommand,
    project_root: Option<&Path>,
    scene: &mut Option<&mut SceneGraph>,
    operations: &[PlanOp],
    atomic: bool,
) -> Result<CommandOutput, String> {
    let root = open_project(project_root)?;
    let plan_path = asset_reference_arg(command).map(str::to_string);
    let before_revision = scene.as_deref().map(|scene| scene.document_revision());
    let mut rows = Vec::with_capacity(operations.len());
    let mut any_changed = false;
    let mut last_token: Option<String> = None;
    for (index, op) in operations.iter().enumerate() {
        let child = build_child_command(op, plan_path.as_deref());
        let output = if let Some(caller_scene) = scene.as_deref_mut() {
            execute_with_scene(&child, Some(root), caller_scene)
        } else {
            execute(&child, Some(root))
        };
        if output.level == crate::commands::CommandLevel::Error {
            return Err(format!(
                "Plan operation {index} '{}' failed after {index} applied operation(s): {}",
                op.name,
                operation_error_message(&output)
            ));
        }
        any_changed |= output.changed;
        if let Some(token) = output
            .json
            .get("undo_token")
            .and_then(Value::as_str)
            .map(str::to_string)
        {
            last_token = Some(token);
        }
        let level = if output.changed { "changed" } else { "info" };
        rows.push(json!({
            "index": index,
            "name": op.name,
            "ok": true,
            "changed": output.changed,
            "level": level,
            "data": output.json,
        }));
    }
    let scene_changed = before_revision
        .zip(scene.as_deref().map(|scene| scene.document_revision()))
        .map(|(before, after)| before != after)
        .unwrap_or(false);
    if scene_changed {
        any_changed = true;
    }
    let applied = if any_changed { operations.len() } else { 0 };
    let undo_token = if any_changed { last_token } else { None };
    let data = json!({
        "ok": true,
        "dry_run": false,
        "atomic": atomic,
        "operations": rows,
        "operation_count": operations.len(),
        "applied": applied,
        "scene_changed": scene_changed,
        "undo_token": undo_token,
        "warnings": [],
    });
    Ok(CommandOutput::changed_or_info(
        command.name.clone(),
        vec![format!(
            "Applied {} plan operation(s) sequentially (atomic=false).",
            operations.len()
        )],
        data,
        any_changed,
    ))
}
