//! Typed lighting bake panel actions and their editor-thread application.

use crate::commands::lighting_bake::{execute, request_from_command, LightingBakeQuality};
use crate::commands::output::CommandOutput;
use crate::native_editor_runtime::NativeEditorRuntime;

/// One action emitted by the retained lighting bake panel.
#[derive(Debug, Clone, PartialEq)]
pub enum LightingBakePanelAction {
    Bake {
        reference: String,
        scene: String,
        quality: LightingBakeQuality,
        rays: u32,
        hardware_rays: bool,
        page_size: u32,
        dry_run: bool,
        overwrite: bool,
    },
    Cancel,
    Refresh,
}

/// Builds the command used by both the panel and its tests.
pub fn bake_command(
    reference: &str,
    scene: &str,
    quality: LightingBakeQuality,
    rays: u32,
    hardware_rays: bool,
    page_size: u32,
    dry_run: bool,
    overwrite: bool,
) -> crate::commands::ParsedCommand {
    let args = serde_json::json!({
        "path": reference,
        "scene": scene,
        "quality": quality.slug(),
        "rays": rays,
        "hardware_rays": hardware_rays,
        "sky_rays": rays.saturating_div(2),
        "page_size": page_size,
        "dry_run": dry_run,
        "overwrite": overwrite,
    });
    let mut parsed = std::collections::BTreeMap::new();
    if let serde_json::Value::Object(object) = &args {
        for (key, value) in object {
            parsed.insert(
                key.clone(),
                match value {
                    serde_json::Value::String(text) => text.clone(),
                    other => other.to_string(),
                },
            );
        }
    }
    crate::commands::ParsedCommand {
        raw: "/lighting.bake".to_string(),
        name: "lighting.bake".to_string(),
        args: parsed,
        positional: Vec::new(),
        structured_args: Some(args),
    }
}

/// Applies one lighting bake panel action.
pub fn apply_panel_action(
    runtime: &mut NativeEditorRuntime,
    scene: &raf_core::scene::SceneGraph,
    action: LightingBakePanelAction,
) -> CommandOutput {
    match action {
        LightingBakePanelAction::Bake {
            reference,
            scene: scene_name,
            quality,
            rays,
            hardware_rays,
            page_size,
            dry_run,
            overwrite,
        } => {
            let Some(root) = runtime
                .lighting_bake()
                .project_root()
                .map(|path| path.to_path_buf())
            else {
                return panel_error(runtime, "Lighting bake requires an open project.");
            };
            let command = bake_command(
                reference.trim(),
                scene_name.trim(),
                quality,
                rays,
                hardware_rays,
                page_size,
                dry_run,
                overwrite,
            );
            if dry_run {
                let output = execute(&command, Some(root.as_path()), scene);
                if output.level == crate::commands::CommandLevel::Error {
                    if let Some(error) = output_error(&output) {
                        runtime.lighting_bake_mut().set_error(error);
                    }
                }
                return output;
            }
            if runtime.lighting_bake().is_running() {
                return panel_error(runtime, "A lighting bake is already running.");
            }
            let request = match request_from_command(&command, Some(root.as_path())) {
                Ok(request) => request,
                Err(error) => return panel_error(runtime, error),
            };
            if runtime
                .lighting_bake_mut()
                .start(request.clone(), scene.clone())
                .is_err()
            {
                return panel_error(runtime, "The lighting bake worker rejected the job.");
            }
            runtime
                .lighting_bake_mut()
                .set_reference(request.reference.clone());
            runtime
                .lighting_bake_mut()
                .set_scene(request.config.scene_name.clone());
            runtime.request_ui_frame();
            CommandOutput::info(
                "Lighting bake",
                vec![format!(
                    "Baking '{}' on a worker at {} quality.",
                    request.reference,
                    quality.slug()
                )],
                serde_json::json!({
                    "ok": true,
                    "job": "lighting.bake",
                    "path": request.reference,
                    "started": true,
                    "request": request.config_json(),
                }),
            )
        }
        LightingBakePanelAction::Cancel => {
            runtime.lighting_bake_mut().cancel();
            runtime.request_ui_frame();
            CommandOutput::info(
                "Lighting bake",
                vec!["Lighting bake cancelled.".to_string()],
                serde_json::json!({"ok": true, "job": "cancelled"}),
            )
        }
        LightingBakePanelAction::Refresh => {
            runtime.lighting_bake_mut().clear_error();
            runtime.request_ui_frame();
            CommandOutput::info(
                "Lighting bake",
                vec!["Lighting bake state refreshed.".to_string()],
                serde_json::json!({"ok": true}),
            )
        }
    }
}

/// Builds the panel projection, including renderer diagnostics when available.
pub fn runtime_view(
    runtime: &NativeEditorRuntime,
) -> crate::lighting_bake_authoring::LightingBakeRuntimeView {
    let mut view = runtime.lighting_bake().panel_view();
    view.renderer = runtime
        .game_viewport()
        .bridge()
        .baked_lighting_diagnostics()
        .clone();
    view
}

fn panel_error(runtime: &mut NativeEditorRuntime, error: impl Into<String>) -> CommandOutput {
    let error = error.into();
    runtime.lighting_bake_mut().set_error(error.clone());
    CommandOutput::error("Lighting bake", error)
}

fn output_error(output: &CommandOutput) -> Option<String> {
    output
        .json
        .get("error")
        .and_then(|error| error.get("message"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .or_else(|| output.lines.first().cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lighting_panel_command_builds_expected_arguments() {
        let command = bake_command(
            "lightmaps/test.raflight.ron",
            "Level",
            LightingBakeQuality::High,
            128,
            true,
            1024,
            true,
            true,
        );
        assert_eq!(command.arg("hardware_rays"), Some("true"));
        assert_eq!(command.name, "lighting.bake");
        assert_eq!(command.arg("quality"), Some("high"));
        assert_eq!(command.arg("rays"), Some("128"));
        assert_eq!(command.arg("sky_rays"), Some("64"));
        assert_eq!(command.arg("page_size"), Some("1024"));
        assert_eq!(command.arg("dry_run"), Some("true"));
        assert_eq!(command.arg("overwrite"), Some("true"));
    }
}
