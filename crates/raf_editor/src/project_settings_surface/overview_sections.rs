use super::*;

pub(super) fn overview(palette: StudioUiPalette, project: &Project) -> UiNode {
    section(palette, "project-settings.overview", "app.project_overview")
        .with_child(info_row(palette, "app.project_name", project.name.clone()))
        .with_child(info_row(
            palette,
            "app.project_type",
            project.project_type.display_name().to_string(),
        ))
        .with_child(info_row(
            palette,
            "app.project_version",
            project.engine_version.clone(),
        ))
        .with_child(info_row(
            palette,
            "app.project_path",
            project.path.display().to_string(),
        ))
}

pub(super) fn layout(palette: StudioUiPalette, project: &Project) -> UiNode {
    let organized = project.settings.building_style == BuildingStyle::Organized;
    section(palette, "project-settings.layout", "app.project_layout")
        .with_child(toggle_row(
            palette,
            "project-settings.show-hierarchy",
            "app.show_hierarchy_panel",
            "project-settings.show-hierarchy",
            project.settings.show_hierarchy_panel,
        ))
        .with_child(toggle_row(
            palette,
            "project-settings.show-properties",
            "app.show_properties_panel",
            "project-settings.show-properties",
            project.settings.show_properties_panel,
        ))
        .with_child(range_row_disabled(
            palette,
            "project-settings.building-snap-step",
            "app.building_snap_step",
            "project-settings.building-snap-step",
            project.settings.building_snap_step,
            0.5,
            2.0,
            0.05,
            format!("{:.2} m", project.settings.building_snap_step),
            !organized,
        ))
        .with_child(
            UiNode::new("project-settings.reset-panels", UiNodeKind::Button)
                .with_class("project-settings-reset-panels")
                .with_layout(UiLayout::fit_content())
                .with_text_key("app.reset_panels")
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "project-settings.reset-panels",
                )),
        )
}

pub(super) fn electronics(palette: StudioUiPalette, project: &Project) -> UiNode {
    section(
        palette,
        "project-settings.electronics",
        "app.project_electronics",
    )
    .with_child(range_row_disabled(
        palette,
        "project-settings.electronics-schematic-grid-step",
        "app.electronics_schematic_grid_step",
        "project-settings.electronics-schematic-grid-step",
        project.settings.electronics_schematic_grid_step_mm,
        1.0,
        100.0,
        1.0,
        format!(
            "{:.0} mm",
            project.settings.electronics_schematic_grid_step_mm
        ),
        false,
    ))
    .with_child(range_row_disabled(
        palette,
        "project-settings.electronics-pcb-grid-step",
        "app.electronics_pcb_grid_step",
        "project-settings.electronics-pcb-grid-step",
        project.settings.electronics_pcb_grid_step_mm,
        0.05,
        100.0,
        0.05,
        format!("{:.2} mm", project.settings.electronics_pcb_grid_step_mm),
        false,
    ))
    .with_child(toggle_row(
        palette,
        "project-settings.electronics-snap-to-grid",
        "app.electronics_snap_to_grid",
        "project-settings.electronics-snap-to-grid",
        project.settings.electronics_snap_to_grid,
    ))
}
