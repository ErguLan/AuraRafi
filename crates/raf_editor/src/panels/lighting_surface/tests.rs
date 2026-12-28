use super::*;
fn collect<'a>(node: &'a UiNode, nodes: &mut Vec<&'a UiNode>) {
    nodes.push(node);
    for child in &node.children {
        collect(child, nodes);
    }
}
fn collect_exact(surface: &UiSurface) -> Vec<&UiNode> {
    let mut nodes = Vec::new();
    collect(&surface.root, &mut nodes);
    nodes
}
fn collect_env_nodes(surface: &UiSurface) -> Vec<&UiNode> {
    collect_exact(surface)
}
fn inspector_default_sky() -> UiSurface {
    inspector(
        StudioUiPalette::IndustrialDark,
        &EnvironmentSettings::default(),
        "sky",
        false,
        false,
    )
}

#[test]
fn the_bake_lives_in_the_world_environment_context() {
    assert!(SECTIONS.contains(&"bake"));
    let surface = navigation(StudioUiPalette::IndustrialDark, "bake");
    let nodes = collect_exact(&surface);
    assert!(nodes.iter().any(|node| node.id == "lighting.section.bake"));
}

#[test]
fn the_bake_section_presents_the_bake_controls() {
    let bake = super::super::lighting_bake_section::LightingBakePanelHost::default();
    let section = super::super::lighting_bake_section::build_lighting_bake_section(
        StudioUiPalette::IndustrialDark,
        &bake,
        320.0,
        Language::English,
    );
    let mut nodes: Vec<&UiNode> = Vec::new();
    collect(&section, &mut nodes);
    for id in [
        "lighting.bake.scope",
        "lighting.bake.path",
        "lighting.bake.scene",
        "lighting.bake.quality.label",
        "lighting.bake.rays",
        "lighting.bake.page_size",
        "lighting.bake.run",
        "lighting.bake.cancel",
        "lighting.bake.dry-run",
        "lighting.bake.overwrite",
    ] {
        assert!(
            nodes.iter().any(|node| node.id == id),
            "missing bake node {id}"
        );
    }
}

#[test]
fn sky_preview_live_position_and_performance_summary_surface_runtime_state() {
    // Sky section previews the authored gradient strips always and reports
    // star density in the header chip.
    let surface = inspector_default_sky();
    let nodes = collect_exact(&surface);
    assert!(nodes
        .iter()
        .any(|n| n.id == "lighting.skyview.sky" && n.visual.gradient.is_some()));
    assert!(nodes
        .iter()
        .any(|n| n.id == "lighting.skyview.ground" && n.visual.gradient.is_some()));
    let header = nodes
        .iter()
        .find(|n| n.id == "lighting.skyview.header.value");
    assert_eq!(header.unwrap().text_value.as_deref(), Some("-"));
    // Stars that are actually on report their authored density.
    let mut starred = EnvironmentSettings::default();
    starred.sky.stars_enabled = true;
    let surface = inspector(
        StudioUiPalette::IndustrialDark,
        &starred,
        "sky",
        false,
        false,
    );
    let nodes = collect_exact(&surface);
    let header = nodes
        .iter()
        .find(|n| n.id == "lighting.skyview.header.value");
    assert_eq!(header.unwrap().text_value.as_deref(), Some("0.35"));
    // Solid skies drop the ground strip.
    let mut solid = EnvironmentSettings::default();
    solid.sky.mode = SkyMode::Solid;
    let surface = inspector(StudioUiPalette::IndustrialDark, &solid, "sky", false, false);
    let nodes = collect_exact(&surface);
    assert!(!nodes.iter().any(|n| n.id == "lighting.skyview.ground"));
    // Manual sun keeps its angle inputs and shows no live row in Sun.
    let mut manual = EnvironmentSettings::default();
    manual.sun.control = SunControl::Manual;
    let surface = inspector(
        StudioUiPalette::IndustrialDark,
        &manual,
        "sun",
        false,
        false,
    );
    let nodes = collect_exact(&surface);
    assert!(nodes.iter().any(|n| n.id == "lighting.field.sun.azimuth"));
    assert!(!nodes.iter().any(|n| n.id == "lighting.live.sun.value"));
    // Time shows the live clock readout even with a manual driver.
    let surface = inspector(
        StudioUiPalette::IndustrialDark,
        &manual,
        "time",
        false,
        false,
    );
    let nodes = collect_exact(&surface);
    let clock = nodes
        .iter()
        .find(|n| n.id == "lighting.live.clock.value")
        .and_then(|n| n.text_value.clone());
    assert!(
        clock.as_deref().is_some_and(|t| t.ends_with(":00")),
        "{clock:?}"
    );
    // Clock-driven angles render the live sun position readout.
    let mut clocked = EnvironmentSettings::default();
    clocked.sun.control = SunControl::Clock;
    clocked.clock.time_seconds = 54000.0;
    let surface = inspector(
        StudioUiPalette::IndustrialDark,
        &clocked,
        "sun",
        false,
        false,
    );
    let nodes = collect_exact(&surface);
    let sun_readout = nodes
        .iter()
        .find(|n| n.id == "lighting.live.sun.value")
        .and_then(|n| n.text_value.clone());
    assert!(
        sun_readout.as_deref().is_some_and(|t| t.contains('°')),
        "{sun_readout:?}"
    );
    let surface = inspector(
        StudioUiPalette::IndustrialDark,
        &clocked,
        "time",
        false,
        false,
    );
    let nodes = collect_exact(&surface);
    assert!(nodes
        .iter()
        .any(|n| n.id == "lighting.live.time.sun.value" && n.text_value.is_some()));
    // Performance surfaces every trade-off as localized rows with values.
    let mut env = EnvironmentSettings::default();
    env.mode = EnvironmentMode::Scene;
    env.shadows.enabled = true;
    env.shadows.resolution = 1024.0;
    let surface = inspector(
        StudioUiPalette::IndustrialDark,
        &env,
        "performance",
        false,
        false,
    );
    let nodes = collect_exact(&surface);
    for row in [
        "lighting.summary.technology.value",
        "lighting.summary.exposure.value",
        "lighting.summary.mode.value",
        "lighting.summary.shadows.value",
    ] {
        assert!(nodes.iter().any(|n| n.id == row), "{row} missing");
    }
    let shadows = nodes
        .iter()
        .find(|n| n.id == "lighting.summary.shadows.value")
        .and_then(|n| n.text_value.clone())
        .unwrap();
    assert_eq!(shadows, "1024");
    let mode = nodes
        .iter()
        .find(|n| n.id == "lighting.summary.mode.value")
        .unwrap();
    assert!(mode
        .text_key
        .as_deref()
        .is_some_and(|k| k.contains("scene")));
    // The error path styles in the danger token, not the body text color.
    let surface = inspector(
        StudioUiPalette::IndustrialDark,
        &EnvironmentSettings::default(),
        "overview",
        false,
        true,
    );
    let nodes = collect_exact(&surface);
    let error = nodes.iter().find(|n| n.id == "lighting.error").unwrap();
    assert_eq!(
        error.text_style.as_ref().unwrap().color,
        StudioUiPalette::IndustrialDark.tokens().danger
    );
}
#[test]
fn lighting_technologies_exposes_exactly_two_modes_and_gates_improved_only_controls() {
    for improved in [false, true] {
        let mut env = EnvironmentSettings::default();
        if improved {
            env.technology = raf_core::environment::LightingTechnology::OptimizedImproved;
        }
        let default_surface = inspector(
            StudioUiPalette::IndustrialDark,
            &env,
            "technologies",
            false,
            false,
        );
        let nodes = collect_env_nodes(&default_surface);
        let choices: Vec<_> = nodes
            .iter()
            .filter(|n| n.id.starts_with("lighting.choice.technology."))
            .collect();
        assert_eq!(choices.len(), 2);
        assert!(choices.iter().all(|n| !n.disabled));
        for (section, path) in [("overview", "exposure"), ("sun", "sun.toon_softness")] {
            let surface = inspector(StudioUiPalette::IndustrialDark, &env, section, false, false);
            let nodes = collect_env_nodes(&surface);
            assert_eq!(
                nodes
                    .iter()
                    .find(|n| n.id == value_key(path))
                    .unwrap()
                    .disabled,
                !improved
            );
        }
    }
}
#[test]
fn lighting_cpu_layout_is_scrollable_and_controls_stay_inside_the_inspector() {
    use raf_render::api_graphic_basic::ui_surface::CpuUiSurfaceHost;
    let env = EnvironmentSettings::default();
    for (palette, name) in [
        (StudioUiPalette::IndustrialDark, "dark"),
        (StudioUiPalette::PaperLight, "light"),
    ] {
        for &section in SECTIONS {
            let mut host = CpuUiSurfaceHost::new(
                inspector(palette, &env, section, false, false),
                [0, 0, 0, 255],
            );
            for p in ENVIRONMENT_PROPERTIES {
                if matches!(p.kind, Kind::Number { .. } | Kind::Color) {
                    host.session_mut().interaction.controls.set_text(
                        value_key(p.path),
                        display_value(&env, p.path),
                        32,
                    );
                }
            }
            let frame = host.render([320, 800], |key| {
                raf_core::i18n::t(key, raf_core::Language::Spanish)
            });
            for node in frame.frame.layout_boxes.iter().filter(|n| {
                n.id.starts_with("lighting.value.") || n.id.starts_with("lighting.apply.")
            }) {
                assert!(
                    node.rect.width > 0.0 && node.rect.x >= 0.0 && node.rect.right() <= 320.1,
                    "{}: {:?}",
                    node.id,
                    node.rect
                );
            }
            for node in frame
                .frame
                .layout_boxes
                .iter()
                .filter(|n| n.id.starts_with("lighting.choice."))
            {
                assert!(
                    node.rect.x >= 0.0 && node.rect.right() <= 296.1,
                    "{}: {:?}",
                    node.id,
                    node.rect
                );
            }
            if section == "sun" {
                assert!(frame
                    .frame
                    .scroll_metrics
                    .iter()
                    .any(|m| m.max_offset[1] > 0.0));
            }
            if let Some(dir) = std::env::var_os("RAF_LIGHTING_QA_DIR") {
                let dir = std::path::PathBuf::from(dir);
                std::fs::create_dir_all(&dir).unwrap();
                image::save_buffer(
                    dir.join(format!("lighting-{name}-{section}.png")),
                    frame.pixels,
                    frame.size[0],
                    frame.size[1],
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
        }
    }
}
#[test]
fn lighting_surfaces_have_bilingual_labels_and_exact_units_without_a_selection() {
    fn walk(node: &UiNode) {
        if let Some(key) = &node.text_key {
            for language in [raf_core::Language::English, raf_core::Language::Spanish] {
                assert_ne!(raf_core::i18n::t(key, language), *key, "{key}");
            }
        }
        for child in &node.children {
            walk(child);
        }
    }
    for palette in [StudioUiPalette::IndustrialDark, StudioUiPalette::PaperLight] {
        for section in SECTIONS {
            walk(&navigation(palette, section).root);
            walk(
                &inspector(
                    palette,
                    &EnvironmentSettings::default(),
                    section,
                    false,
                    false,
                )
                .root,
            );
        }
    }
    assert!(
        (parse_value("sun.elevation", "90")
            .unwrap()
            .as_f64()
            .unwrap()
            - std::f64::consts::FRAC_PI_2)
            .abs()
            < 1e-6
    );
    assert_eq!(
        parse_value("clock.time_seconds", "12").unwrap(),
        serde_json::json!(43200.0)
    );
    assert_eq!(
        parse_value("sun.color", "#FF8040").unwrap(),
        serde_json::json!([255, 128, 64])
    );
    assert!(parse_value("sun.color", "#notrgb").is_err());
    assert!(parse_value("sun.intensity", "NaN").is_err());
    assert!(
        (parse_value("sun.intensity", "0,7")
            .unwrap()
            .as_f64()
            .unwrap()
            - 0.7)
            .abs()
            < 1e-5
    );
}

#[test]
fn number_fields_expose_scrub_step_slider_and_compact_formatting() {
    let env = EnvironmentSettings::default();
    let surface = inspector(StudioUiPalette::IndustrialDark, &env, "sun", false, false);
    let nodes = collect_exact(&surface);
    let find = |id: &str| nodes.iter().find(|node| node.id == id).copied();

    let input = find(&value_key("sun.intensity")).expect("numeric text input");
    assert!(input.control.text_input().is_some());
    let scrub = find("lighting.field.sun.intensity.scrub").expect("scrub handle");
    assert!(scrub.event_handlers.iter().any(|binding| matches!(
        &binding.action,
        raf_ui::UiAction::Command { name } if name == "lighting.scrub.move:sun.intensity"
    )));
    assert!(scrub.event_handlers.iter().any(|binding| {
        binding.event == UiEventKind::KeyPress("ArrowUp".to_string())
            && matches!(
                &binding.action,
                raf_ui::UiAction::Command { name } if name == "lighting.step:sun.intensity:1"
            )
    }));
    let step = find("lighting.field.sun.intensity.step.1").expect("step button");
    assert!(step.event_handlers.iter().any(|binding| matches!(
        &binding.action,
        raf_ui::UiAction::Command { name } if name == "lighting.step:sun.intensity:1"
    )));
    let range = find("lighting.field.sun.intensity.range").expect("range");
    assert!(range.control.range().is_some());
    assert!(find("lighting.field.sun.intensity.reset").is_none());
    assert_eq!(display_value(&env, "sun.intensity"), "0.7");
    assert_eq!(display_value(&env, "sun.azimuth"), "34");
}

#[test]
fn modified_number_fields_offer_a_reset_and_copy_paste() {
    let mut env = EnvironmentSettings::default();
    env.sun.intensity = 2.25;
    let surface = inspector(StudioUiPalette::IndustrialDark, &env, "sun", false, false);
    let nodes = collect_exact(&surface);
    let find = |id: &str| nodes.iter().find(|node| node.id == id).copied();

    assert!(find("lighting.field.sun.intensity.reset").is_some());
    assert!(find("lighting.field.sun.intensity.copy").is_some());
    let paste = find("lighting.field.sun.intensity.paste").expect("paste");
    assert!(paste.event_handlers.iter().any(|binding| matches!(
        &binding.action,
        raf_ui::UiAction::Command { name } if name == "lighting.paste:sun.intensity"
    )));
}

#[test]
fn color_fields_use_a_trigger_and_a_separate_overlay_popover() {
    let env = EnvironmentSettings::default();
    let mut ui = LightingUiState::default();
    ui.open_color = Some("ambient_color");
    let surface = inspector_with_state(
        StudioUiPalette::IndustrialDark,
        &env,
        "overview",
        false,
        false,
        &ui,
        &crate::panels::lighting_bake_section::LightingBakePanelHost::default(),
        Language::English,
    );
    let nodes = collect_exact(&surface);
    let trigger = nodes
        .iter()
        .find(|node| node.id == "lighting.field.ambient_color.trigger")
        .expect("color trigger");
    assert!(trigger
        .classes
        .iter()
        .any(|class| class == "ui-color-trigger-open"));
    assert!(!nodes
        .iter()
        .any(|node| node.id == "lighting.field.ambient_color.popover"));
    let popover = color_popover_surface(
        StudioUiPalette::IndustrialDark,
        &env,
        "ambient_color",
        &[],
        None,
    )
    .expect("popover surface");
    assert!(popover
        .root
        .find("lighting.field.ambient_color.popover")
        .is_some());
    assert!(popover
        .root
        .find("lighting.field.ambient_color.visual.surface")
        .is_some());
}

#[test]
fn sun_section_places_a_draggable_hemisphere_dial() {
    let env = EnvironmentSettings::default();
    let surface = inspector(StudioUiPalette::IndustrialDark, &env, "sun", false, false);
    let nodes = collect_exact(&surface);
    let dial = nodes
        .iter()
        .find(|node| node.id == "lighting.sun.dial")
        .expect("sun dial");
    assert!(dial.event_handlers.iter().any(|binding| matches!(
        &binding.action,
        raf_ui::UiAction::Command { name } if name == "lighting.sun.dial.press"
    )));
    assert!(nodes
        .iter()
        .any(|node| node.id == "lighting.sun.dial.marker"));
    let readout = nodes
        .iter()
        .find(|node| node.id == "lighting.sun.dial.readout.value")
        .expect("sun readout");
    assert_eq!(readout.text_value.as_deref(), Some("34° / 48°"));
    let mut clocked = EnvironmentSettings::default();
    clocked.sun.control = SunControl::Clock;
    let surface = inspector(
        StudioUiPalette::IndustrialDark,
        &clocked,
        "sun",
        false,
        false,
    );
    assert!(!collect_exact(&surface)
        .iter()
        .any(|node| node.id == "lighting.sun.dial"));
}

#[test]
fn overview_does_not_render_sky_presets() {
    let surface = inspector(
        StudioUiPalette::IndustrialDark,
        &EnvironmentSettings::default(),
        "overview",
        false,
        false,
    );
    let nodes = collect_exact(&surface);
    assert!(!nodes
        .iter()
        .any(|node| node.id.starts_with("lighting.presets")
            || node.id.starts_with("lighting.preset.")));
}

#[test]
fn color_popover_cpu_layout_has_room_for_picker_hex_and_channels() {
    use raf_render::api_graphic_basic::ui_surface::CpuUiSurfaceHost;
    let mut env = EnvironmentSettings::default();
    env.ambient_color = [255, 128, 64];
    let surface = color_popover_surface(
        StudioUiPalette::IndustrialDark,
        &env,
        "ambient_color",
        &[[255, 128, 64], [32, 64, 128]],
        None,
    )
    .expect("color popover");
    let mut host = CpuUiSurfaceHost::new(surface, [0, 0, 0, 255]);
    host.session_mut().interaction.controls.set_text(
        "lighting.color.ambient_color.hex",
        "#FF8040",
        9,
    );
    let frame = host.render([292, 420], |key| {
        raf_core::i18n::t(key, raf_core::Language::Spanish)
    });
    for node in &frame.frame.layout_boxes {
        assert!(
            node.rect.x >= -0.1
                && node.rect.y >= -0.1
                && node.rect.right() <= 292.1
                && node.rect.bottom() <= 420.1,
            "{}: {:?}",
            node.id,
            node.rect
        );
    }
    assert!(frame
        .frame
        .layout_boxes
        .iter()
        .any(|node| node.id == "lighting.field.ambient_color.visual.surface"));
    assert!(frame
        .frame
        .layout_boxes
        .iter()
        .any(|node| node.id == "lighting.field.ambient_color.hex.input"
            || node.id == "lighting.color.ambient_color.hex"));
    assert!(frame
        .frame
        .layout_boxes
        .iter()
        .any(|node| node.id == "lighting.field.ambient_color.channel-row.r"));
    if let Some(dir) = std::env::var_os("RAF_LIGHTING_QA_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        image::save_buffer(
            dir.join("lighting-color-popover.png"),
            frame.pixels,
            frame.size[0],
            frame.size[1],
            image::ColorType::Rgba8,
        )
        .unwrap();
        let light = color_popover_surface(
            StudioUiPalette::PaperLight,
            &env,
            "ambient_color",
            &[[255, 128, 64], [32, 64, 128]],
            None,
        )
        .expect("light color popover");
        let mut light_host = CpuUiSurfaceHost::new(light, [255, 255, 255, 255]);
        light_host.session_mut().interaction.controls.set_text(
            "lighting.color.ambient_color.hex",
            "#FF8040",
            9,
        );
        let light_frame = light_host.render([292, 420], |key| {
            raf_core::i18n::t(key, raf_core::Language::Spanish)
        });
        image::save_buffer(
            dir.join("lighting-color-popover-light.png"),
            light_frame.pixels,
            light_frame.size[0],
            light_frame.size[1],
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
}

#[test]
fn eyedropper_state_renders_the_pick_hint_and_cancel_action() {
    let env = EnvironmentSettings::default();
    let ui = LightingUiState {
        open_color: None,
        eyedropper: Some("sun.color"),
        phase: None,
        recent_colors: &[],
    };
    let surface = inspector_with_state(
        StudioUiPalette::IndustrialDark,
        &env,
        "sun",
        false,
        false,
        &ui,
        &crate::panels::lighting_bake_section::LightingBakePanelHost::default(),
        Language::English,
    );
    let nodes = collect_exact(&surface);
    assert!(nodes
        .iter()
        .any(|node| node.id == "lighting.eyedropper.hint"));
    let cancel = nodes
        .iter()
        .find(|node| node.id == "lighting.eyedropper.cancel")
        .expect("cancel");
    assert!(cancel.event_handlers.iter().any(|binding| matches!(
        &binding.action,
        raf_ui::UiAction::Command { name } if name == "lighting.eyedropper.cancel"
    )));
}

#[test]
fn sky_bands_and_chips_open_the_authored_color_picker() {
    let env = EnvironmentSettings::default();
    let surface = inspector(StudioUiPalette::IndustrialDark, &env, "sky", false, false);
    let nodes = collect_exact(&surface);
    for (id, path) in [
        ("lighting.skyview.edit.top", "sky.top_color"),
        ("lighting.skyview.edit.horizon", "sky.horizon_color"),
        ("lighting.skyview.edit.ground", "sky.ground_color"),
    ] {
        let chip = nodes
            .iter()
            .find(|node| node.id == id)
            .unwrap_or_else(|| panic!("{id} missing"));
        assert!(chip.event_handlers.iter().any(|binding| matches!(
            &binding.action,
            raf_ui::UiAction::Command { name }
                if name == &format!("lighting.sky.edit:{path}")
        )));
    }
    let top = nodes
        .iter()
        .find(|node| node.id == "lighting.skyview.sky")
        .expect("top band");
    assert!(top.event_handlers.iter().any(|binding| matches!(
        &binding.action,
        raf_ui::UiAction::Command { name } if name == "lighting.sky.edit:sky.top_color"
    )));
}

#[test]
fn lighting_sky_selects_a_phase_without_moving_time_and_sun_owns_moon() {
    assert!(!SECTIONS.contains(&"cycle"));
    let mut env = EnvironmentSettings::default();
    env.cycle.enabled = true;
    env.sun.control = SunControl::Clock;
    let draw = |section| {
        inspector_with_state(
            StudioUiPalette::IndustrialDark,
            &env,
            section,
            false,
            false,
            &LightingUiState {
                phase: Some(2),
                ..Default::default()
            },
            &crate::panels::lighting_bake_section::LightingBakePanelHost::default(),
            Language::English,
        )
    };
    let sky = draw("sky");
    let sun = draw("sun");
    let time = draw("time");
    assert!(collect_exact(&sky)
        .iter()
        .any(|n| n.id == "lighting.control.cycle.enabled"));
    assert!(collect_exact(&sky)
        .iter()
        .any(|n| n.id.starts_with("lighting.field.cycle.phases.2.")));
    assert!(!collect_exact(&sky)
        .iter()
        .any(|n| n.id == "lighting.field.sky.top_color"));
    assert!(collect_exact(&sky)
        .iter()
        .any(|n| n.id == "lighting.skyview.edit.top.swatch"
            && n.style.fill[..3] == env.cycle.phases[2].sky_top_color));
    assert!(!collect_exact(&sky).iter().any(|n| n.id.contains("moon_")));
    assert!(collect_exact(&sun)
        .iter()
        .any(|n| n.id == "lighting.field.cycle.moon_enabled"));
    assert!(collect_exact(&time)
        .iter()
        .any(|n| n.id == "lighting.field.clock.running"));
    assert_eq!(display_value(&env, "cycle.phases.2.at_hour"), "18");
    assert_eq!(env.clock.time_seconds, 43200.);
}
