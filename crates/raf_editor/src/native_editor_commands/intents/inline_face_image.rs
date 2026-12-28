use super::*;

pub(super) fn handle_inline_face_image(
    raw: &str,
    _command: &String,
    runtime: &mut NativeEditorRuntime,
    scene: &mut SceneGraph,
    project: Option<&Project>,
    console_outputs: &mut Vec<CommandOutput>,
) {
    let Some((uuid_text, image_row)) = raw.split_once(':') else {
        return;
    };
    let image_row = image_row.trim().replace('\\', "/");
    let image_lower = image_row.to_ascii_lowercase();
    let valid_image = !image_row.is_empty()
        && image_row.len() <= 256
        && !image_row.starts_with('/')
        && !image_row
            .split('/')
            .any(|part| part == ".." || part.is_empty())
        && [".png", ".jpg", ".jpeg", ".bmp", ".tga", ".webp"]
            .iter()
            .any(|extension| image_lower.ends_with(extension));
    if !valid_image {
        console_outputs.push(CommandOutput::error(
            "Face Image",
            "invalid image asset reference",
        ));
        return;
    }
    let target = scene
        .iter()
        .find(|(_, node)| node.uuid.to_string() == uuid_text)
        .map(|(id, _)| id);
    let Some(target) = target else {
        console_outputs.push(CommandOutput::error(
            "Face Image",
            "target entity was not found",
        ));
        return;
    };
    if scene.get(target).is_some_and(|node| node.locked) {
        console_outputs.push(CommandOutput::error(
            "Face Image",
            "target entity is locked",
        ));
        return;
    }
    let Some(project) = project else {
        console_outputs.push(CommandOutput::error(
            "Face Image",
            "open a project before creating a face material",
        ));
        return;
    };
    let before = scene.clone();
    let mut outputs = Vec::new();
    if scene
        .get(target)
        .and_then(|node| node.editable_mesh.as_ref())
        .is_none()
    {
        let enter = apply_console_command(
            runtime,
            scene,
            Some(project),
            &format!(
                "/game.mesh {}",
                serde_json::json!({
                    "action": "enter",
                    "target": uuid_text,
                })
            ),
        );
        if enter.level == CommandLevel::Error {
            *scene = before;
            console_outputs.push(enter);
            return;
        }
        outputs.push(enter);
    }
    let raw_stem = std::path::Path::new(&image_row)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("texture");
    let stem: String = raw_stem
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
        .take(48)
        .collect();
    let stem = if stem.is_empty() {
        "texture".to_string()
    } else {
        stem
    };
    let mut document = None;
    for index in 1..=999 {
        let suffix = if index == 1 {
            "_face".to_string()
        } else {
            format!("_face_{index}")
        };
        let candidate = format!("materials/{stem}{suffix}.rafmat");
        if !project.path.join("assets").join(&candidate).exists() {
            document = Some(candidate);
            break;
        }
    }
    let Some(document) = document else {
        *scene = before;
        console_outputs.push(CommandOutput::error(
            "Face Image",
            "no available material document name",
        ));
        return;
    };
    let material = apply_console_command(
        runtime,
        scene,
        Some(project),
        &format!(
            "/game.material {}",
            serde_json::json!({
                "action": "create",
                "texture": image_row,
                "name": format!("{stem} Face"),
                "document": document,
            })
        ),
    );
    if material.level == CommandLevel::Error {
        *scene = before;
        console_outputs.push(material);
        return;
    }
    outputs.push(material.clone());
    let material_path = material
        .json
        .get("path")
        .and_then(|value| value.as_str())
        .unwrap_or(&document)
        .to_string();
    let assign = apply_console_command(
        runtime,
        scene,
        Some(project),
        &format!(
            "/game.mesh {}",
            serde_json::json!({
                "action": "material",
                "target": uuid_text,
                "face": 0,
                "material": { "path": material_path },
            })
        ),
    );
    if assign.level == CommandLevel::Error {
        *scene = before;
        let _ = std::fs::remove_file(project.path.join("assets").join(&material_path));
        console_outputs.extend(outputs);
        console_outputs.push(assign);
        return;
    }
    outputs.push(assign);
    runtime.record_scene_change(before, scene);
    console_outputs.extend(outputs);
    return;
}
