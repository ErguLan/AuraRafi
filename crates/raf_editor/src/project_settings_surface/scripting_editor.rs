use super::*;

pub(super) fn scripting(palette: StudioUiPalette, project: &Project) -> UiNode {
    let mut node = section(
        palette,
        "project-settings.scripting",
        "app.project_scripting",
    )
    .with_child(toggle_row(
        palette,
        "project-settings.enable-scripting",
        "app.enable_scripting",
        "project-settings.enable-scripting",
        project.settings.enable_scripting,
    ));
    let scripting_enabled = project.settings.enable_scripting;
    for language in ScriptLanguage::all() {
        let id = script_language_id(language);
        node = node.with_child(toggle_row_disabled(
            palette,
            format!("project-settings.language.{id}"),
            script_language_key(language),
            format!("project-settings.language.{id}"),
            project.settings.allowed_script_languages.has(language),
            !scripting_enabled,
        ));
    }
    node = node.with_child(segment_row_disabled(
        palette,
        "project-settings.script-mode",
        "app.script_execution_mode",
        &[
            (
                "app.project_script_mode_disabled",
                "project-settings.script-mode.disabled",
                project.settings.script_execution_mode == ScriptExecutionMode::Disabled,
            ),
            (
                "app.project_script_mode_editor",
                "project-settings.script-mode.editor",
                project.settings.script_execution_mode == ScriptExecutionMode::EditorOnly,
            ),
            (
                "app.project_script_mode_runtime",
                "project-settings.script-mode.runtime",
                project.settings.script_execution_mode == ScriptExecutionMode::Runtime,
            ),
        ],
        !scripting_enabled,
    ));
    node.with_child(toggle_row_disabled(
        palette,
        "project-settings.auto-attach-scripts",
        "app.auto_attach_scripts",
        "project-settings.auto-attach-scripts",
        project.settings.auto_attach_scripts,
        !scripting_enabled,
    ))
}

pub(super) fn editor_view(palette: StudioUiPalette, project: &Project) -> UiNode {
    section(
        palette,
        "project-settings.editor-view",
        "app.project_editor_view",
    )
    .with_child(segment_row(
        palette,
        "project-settings.default-view",
        "app.project_editor_initial_view",
        &[
            (
                "app.viewport_2d_short",
                "project-settings.default-view.2d",
                project.settings.default_editor_view == EditorViewMode::View2d,
            ),
            (
                "app.viewport_3d_short",
                "project-settings.default-view.3d",
                project.settings.default_editor_view == EditorViewMode::View3d,
            ),
        ],
    ))
    .with_child(graphics_help_text(
        palette,
        "project-settings.editor-view-description",
        "app.project_editor_view_desc",
    ))
}
