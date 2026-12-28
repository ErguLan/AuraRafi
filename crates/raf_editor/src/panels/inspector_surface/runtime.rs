//! Runtime component sections: audio, physics, and camera lens controls.

use super::components::{action_button, metadata_key_line, metadata_line};
use super::fields::{
    dropdown_field, is_supported_texture_path, range_labeled, section_label, text_field, toggle_row,
};
use super::transform::vector_row;
use super::*;

#[derive(Clone, Copy)]
struct MaterialSlotUi {
    slot: raf_assets::material_document::MaterialTextureSlot,
    slug: &'static str,
    label_key: &'static str,
    dropdown: InspectorDropdown,
}

const MATERIAL_SLOT_UI: [MaterialSlotUi; 5] = [
    MaterialSlotUi {
        slot: raf_assets::material_document::MaterialTextureSlot::BaseColor,
        slug: "base_color",
        label_key: "app.material_texture_base_color",
        dropdown: InspectorDropdown::MaterialBaseColor,
    },
    MaterialSlotUi {
        slot: raf_assets::material_document::MaterialTextureSlot::MetallicRoughness,
        slug: "metallic_roughness",
        label_key: "app.material_texture_metallic_roughness",
        dropdown: InspectorDropdown::MaterialMetallicRoughness,
    },
    MaterialSlotUi {
        slot: raf_assets::material_document::MaterialTextureSlot::Normal,
        slug: "normal",
        label_key: "app.material_texture_normal",
        dropdown: InspectorDropdown::MaterialNormal,
    },
    MaterialSlotUi {
        slot: raf_assets::material_document::MaterialTextureSlot::Emissive,
        slug: "emissive",
        label_key: "app.material_texture_emissive",
        dropdown: InspectorDropdown::MaterialEmissive,
    },
    MaterialSlotUi {
        slot: raf_assets::material_document::MaterialTextureSlot::Occlusion,
        slug: "occlusion",
        label_key: "app.material_texture_occlusion",
        dropdown: InspectorDropdown::MaterialOcclusion,
    },
];

/// Resolve a material reference for the Inspector without mutating the scene.
pub(super) fn resolve_material_section(
    project_root: Option<&std::path::Path>,
    material: &raf_core::scene::MaterialRef,
) -> MaterialSectionResolution {
    let Some(project_root) = project_root else {
        return MaterialSectionResolution {
            asset: material.asset.clone(),
            source: if material.path.is_some() {
                MaterialSourceView::Document
            } else {
                MaterialSourceView::Inline
            },
            document: material.path.clone(),
            diagnostic: None,
        };
    };
    let resolved = raf_assets::material_document::resolve_material_ref(project_root, material);
    let source = match resolved.source {
        raf_assets::material_document::MaterialResolutionSource::Inline => {
            MaterialSourceView::Inline
        }
        raf_assets::material_document::MaterialResolutionSource::Document => {
            MaterialSourceView::Document
        }
        raf_assets::material_document::MaterialResolutionSource::InlineFallback => {
            MaterialSourceView::InlineFallback
        }
    };
    MaterialSectionResolution {
        asset: resolved.asset,
        source,
        document: resolved.document,
        diagnostic: resolved.diagnostic,
    }
}

pub(super) fn audio_section(
    palette: StudioUiPalette,
    id: SceneNodeId,
    node: &raf_core::scene::SceneNode,
) -> UiNode {
    UiNode::new("inspector.audio", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(toggle_row(
            palette,
            "app.audio_enabled",
            "inspector.audio.enabled",
            node.audio_source.enabled,
        ))
        .with_child(audio_input(
            "inspector.audio.clip.text",
            "inspector.audio.clip.text",
            &node.audio_source.clip,
            "inspector.audio.commit:clip",
        ))
        .with_child(audio_input(
            "inspector.audio.bus.text",
            "inspector.audio.bus.text",
            node.audio_source.bus.slug(),
            "inspector.audio.commit:bus",
        ))
        .with_child(toggle_row(
            palette,
            "app.audio_autoplay",
            "inspector.audio.autoplay",
            node.audio_source.autoplay,
        ))
        .with_child(toggle_row(
            palette,
            "app.audio_looping",
            "inspector.audio.looping",
            node.audio_source.looping,
        ))
        .with_child(toggle_row(
            palette,
            "app.audio_spatial",
            "inspector.audio.spatial",
            node.audio_source.spatial,
        ))
        .with_child(audio_input(
            "inspector.audio.min_distance.text",
            "inspector.audio.min_distance.text",
            &format!("{:.2}", node.audio_source.min_distance),
            "inspector.audio.commit:min_distance",
        ))
        .with_child(audio_input(
            "inspector.audio.max_distance.text",
            "inspector.audio.max_distance.text",
            &format!("{:.2}", node.audio_source.max_distance),
            "inspector.audio.commit:max_distance",
        ))
        .with_child(range_labeled(
            palette,
            "app.audio_volume",
            "inspector.audio.volume",
            node.audio_source.volume,
            0.0,
            1.0,
            0.01,
        ))
        .with_child(action_button(
            palette,
            "inspector.audio.preview",
            "app.audio_preview",
            format!("assets.audio.preview:{}", node.audio_source.clip),
        ))
        .with_child(
            UiNode::new("inspector.audio.id", UiNodeKind::Label)
                .with_text_value(format!("Node {}", id.0))
                .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
                .with_layout(UiLayout::fit_content()),
        )
}

fn audio_input(id: &str, value_key: &str, value: &str, submit_command: &str) -> UiNode {
    UiNode::text_input(
        id,
        UiTextInput {
            value_key: value_key.to_string(),
            placeholder_key: None,
            max_length: 256,
            multiline: false,
            password: false,
            submit_command: Some(submit_command.to_string()),
        },
    )
    .with_class("inspector-input")
    .with_text_value(value.to_string())
    .with_layout(UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill))
    .focusable()
}

fn collider_options(current: raf_core::scene::ColliderType) -> (Vec<UiSelectOption>, usize) {
    let kinds = [
        raf_core::scene::ColliderType::None,
        raf_core::scene::ColliderType::Aabb,
        raf_core::scene::ColliderType::ConvexHull,
        raf_core::scene::ColliderType::MeshCollider,
    ];
    let selected_index = kinds.iter().position(|kind| *kind == current).unwrap_or(0);
    let options = kinds
        .into_iter()
        .map(|kind| {
            UiSelectOption::new(
                kind_label(kind).to_ascii_lowercase(),
                collider_label_key(kind),
            )
        })
        .collect();
    (options, selected_index)
}

fn body_type_options(current: raf_core::scene::RigidBodyType) -> (Vec<UiSelectOption>, usize) {
    let kinds = [
        raf_core::scene::RigidBodyType::Static,
        raf_core::scene::RigidBodyType::Dynamic,
        raf_core::scene::RigidBodyType::Kinematic,
    ];
    let selected_index = kinds.iter().position(|kind| *kind == current).unwrap_or(0);
    let options = kinds
        .into_iter()
        .map(|kind| {
            UiSelectOption::new(
                body_type_label(kind).to_ascii_lowercase(),
                body_type_label_key(kind),
            )
        })
        .collect();
    (options, selected_index)
}

pub(super) fn physics_section(
    palette: StudioUiPalette,
    id: SceneNodeId,
    node: &raf_core::scene::SceneNode,
    open_dropdown: Option<InspectorDropdown>,
    display_unit: DisplayUnit,
) -> UiNode {
    let (collider_options, collider_selected_index) = collider_options(node.collider.collider_type);
    let (body_options, body_selected_index) = body_type_options(node.rigid_body.body_type);
    UiNode::new("inspector.physics", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(toggle_row(
            palette,
            "app.enable_rigidbody",
            "inspector.physics.enabled",
            node.rigid_body.enabled,
        ))
        .with_child(toggle_row(
            palette,
            "app.use_gravity",
            "inspector.physics.gravity",
            node.rigid_body.use_gravity,
        ))
        .with_child(toggle_row(
            palette,
            "runtime.physics_character",
            "inspector.physics.character",
            node.rigid_body.is_character,
        ))
        .with_child(toggle_row(
            palette,
            "app.is_trigger",
            "inspector.physics.trigger",
            node.rigid_body.is_trigger,
        ))
        .with_child(dropdown_field(
            palette,
            "inspector.collider",
            "app.collider_type",
            InspectorDropdown::Collider,
            open_dropdown,
            collider_options,
            collider_selected_index,
        ))
        .with_child(dropdown_field(
            palette,
            "inspector.body-type",
            "app.body_type",
            InspectorDropdown::BodyType,
            open_dropdown,
            body_options,
            body_selected_index,
        ))
        .with_child(physics_text_row(palette, "mass", "runtime.physics_mass"))
        .with_child(physics_text_row(
            palette,
            "friction",
            "runtime.physics_friction",
        ))
        .with_child(physics_text_row(
            palette,
            "restitution",
            "runtime.physics_restitution",
        ))
        .with_child(physics_text_row(
            palette,
            "angular_damping",
            "runtime.physics_angular_damping",
        ))
        .with_child(physics_text_row(
            palette,
            "gravity_scale",
            "runtime.physics_gravity_scale",
        ))
        .with_child(physics_text_row(
            palette,
            "wind_area_m2",
            "runtime.physics_wind_area",
        ))
        .with_child(toggle_row(
            palette,
            "runtime.lock_translation_x",
            "inspector.physics.translation_lock_x",
            node.rigid_body.translation_locks[0],
        ))
        .with_child(toggle_row(
            palette,
            "runtime.lock_translation_y",
            "inspector.physics.translation_lock_y",
            node.rigid_body.translation_locks[1],
        ))
        .with_child(toggle_row(
            palette,
            "runtime.lock_translation_z",
            "inspector.physics.translation_lock_z",
            node.rigid_body.translation_locks[2],
        ))
        .with_child(toggle_row(
            palette,
            "runtime.lock_rotation_x",
            "inspector.physics.rotation_lock_x",
            node.rigid_body.rotation_locks[0],
        ))
        .with_child(toggle_row(
            palette,
            "runtime.lock_rotation_y",
            "inspector.physics.rotation_lock_y",
            node.rigid_body.rotation_locks[1],
        ))
        .with_child(toggle_row(
            palette,
            "runtime.lock_rotation_z",
            "inspector.physics.rotation_lock_z",
            node.rigid_body.rotation_locks[2],
        ))
        .with_child(physics_text_row(
            palette,
            "collision_layer",
            "runtime.collision_layer",
        ))
        .with_child(physics_text_row(
            palette,
            "collision_mask",
            "runtime.collision_mask",
        ))
        .with_child(toggle_row(
            palette,
            "runtime.physics_use_parent_body",
            "inspector.physics.body_owner",
            node.collider.body_owner.is_some(),
        ))
        .with_child(physics_joints_row(palette))
        .with_child(physics_vehicle_row(palette, id, node))
        .with_child(range_labeled(
            palette,
            "app.physics_damping",
            "inspector.physics.damping",
            node.rigid_body.damping,
            0.0,
            1.0,
            0.01,
        ))
        .with_child(vector_row(
            palette,
            "velocity",
            node.rigid_body.velocity,
            display_unit,
        ))
        .with_child(vector_row(
            palette,
            "angular_velocity",
            node.rigid_body.angular_velocity,
            display_unit,
        ))
}

fn physics_joints_row(palette: StudioUiPalette) -> UiNode {
    let key = "inspector.physics.joints.text";
    UiNode::new("inspector.physics.joints.row", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "runtime.physics_joints"))
        .with_child(section_label(palette, "runtime.physics_joint_select_hint"))
        .with_child(
            UiNode::new("inspector.physics.joints.buttons", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::RowWrap,
                    gap: 4.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                })
                .with_child(action_button(
                    palette,
                    "inspector.joint.fixed",
                    "runtime.joint_fixed",
                    "inspector.physics.add-joint:fixed".into(),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.joint.hinge",
                    "runtime.joint_hinge",
                    "inspector.physics.add-joint:hinge".into(),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.joint.slider",
                    "runtime.joint_slider",
                    "inspector.physics.add-joint:slider".into(),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.joint.ball",
                    "runtime.joint_ball",
                    "inspector.physics.add-joint:ball".into(),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.joint.spring",
                    "runtime.joint_spring",
                    "inspector.physics.add-joint:spring".into(),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.joint.rope",
                    "runtime.joint_rope",
                    "inspector.physics.add-joint:rope".into(),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.joint.weld",
                    "runtime.joint_weld",
                    "inspector.physics.add-joint:weld".into(),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.joint.motor",
                    "runtime.joint_motor",
                    "inspector.physics.add-joint:motor".into(),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.joint.distance",
                    "runtime.joint_distance",
                    "inspector.physics.add-joint:distance".into(),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.joint.cone_twist",
                    "runtime.joint_cone_twist",
                    "inspector.physics.add-joint:cone_twist".into(),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.joint.breakable",
                    "runtime.joint_breakable",
                    "inspector.physics.add-joint:breakable".into(),
                )),
        )
        .with_child(
            UiNode::text_input(
                key,
                UiTextInput {
                    value_key: key.to_string(),
                    placeholder_key: Some("runtime.physics_joints_hint".into()),
                    max_length: 32768,
                    multiline: false,
                    password: false,
                    submit_command: Some("inspector.physics.commit:joints".into()),
                },
            )
            .with_class("inspector-input")
            .with_tooltip_key("runtime.physics_joints_hint")
            .with_layout(UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill))
            .focusable(),
        )
}

fn physics_vehicle_row(
    palette: StudioUiPalette,
    id: SceneNodeId,
    node: &raf_core::scene::SceneNode,
) -> UiNode {
    let key = "inspector.physics.vehicle.text";
    let node_id = id.0;
    let mut row = UiNode::new("inspector.physics.vehicle.row", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "runtime.vehicle"))
        .with_child(
            UiNode::new("inspector.physics.vehicle.buttons", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::RowWrap,
                    gap: 4.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                })
                .with_child(action_button(
                    palette,
                    "inspector.vehicle.attach",
                    "runtime.vehicle_attach",
                    format!("inspector.physics.vehicle.attach:{node_id}"),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.vehicle.remove",
                    "runtime.vehicle_remove",
                    format!("inspector.physics.vehicle.remove:{node_id}"),
                )),
        )
        .with_child(
            UiNode::text_input(
                key,
                UiTextInput {
                    value_key: key.to_string(),
                    placeholder_key: Some("runtime.vehicle_hint".into()),
                    max_length: 32768,
                    multiline: false,
                    password: false,
                    submit_command: Some("inspector.physics.commit:vehicle".into()),
                },
            )
            .with_class("inspector-input")
            .with_tooltip_key("runtime.vehicle_hint")
            .with_layout(UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill))
            .focusable(),
        )
        .with_child(
            UiNode::new("inspector.physics.vehicle.status", UiNodeKind::Label)
                .with_text_key(if node.vehicle.is_some() {
                    "runtime.vehicle_present"
                } else {
                    "runtime.vehicle_absent"
                })
                .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
                .with_layout(UiLayout::fit_content()),
        );
    if let Some(vehicle) = node.vehicle.as_ref() {
        let drive = vehicle.wheels.iter().filter(|wheel| wheel.drive).count();
        let steer = vehicle.wheels.iter().filter(|wheel| wheel.steer).count();
        row = row
            .with_child(section_label(palette, "runtime.vehicle_telemetry"))
            .with_child(metadata_line(
                palette,
                "runtime.vehicle_mass_source",
                &format!("{:.1} kg", node.rigid_body.mass),
            ))
            .with_child(metadata_line(
                palette,
                "runtime.vehicle_wheels_count",
                &format!("{}", vehicle.wheels.len()),
            ))
            .with_child(metadata_line(
                palette,
                "runtime.vehicle_drive_wheels",
                &format!("{drive}"),
            ))
            .with_child(metadata_line(
                palette,
                "runtime.vehicle_steer_wheels",
                &format!("{steer}"),
            ))
            .with_child(metadata_line(
                palette,
                "runtime.vehicle_wheelbase_track",
                &format!("{:.2} / {:.2} m", vehicle.wheelbase, vehicle.track),
            ))
            .with_child(metadata_line(
                palette,
                "runtime.vehicle_velocity",
                &format!("{:.2} m/s", node.rigid_body.velocity.length()),
            ));
    }
    row
}

fn physics_text_row(palette: StudioUiPalette, field: &str, label: &str) -> UiNode {
    let key = format!("inspector.physics.{field}.text");
    UiNode::new(format!("{key}.row"), UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            gap: 6.0,
            ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, label).with_layout(UiLayout {
            grow: 1.0,
            ..UiLayout::fit_content()
        }))
        .with_child(
            UiNode::text_input(
                &key,
                UiTextInput {
                    value_key: key.clone(),
                    placeholder_key: None,
                    max_length: 24,
                    multiline: false,
                    password: false,
                    submit_command: Some(format!("inspector.physics.commit:{field}")),
                },
            )
            .with_class("inspector-input")
            .with_layout(UiLayout::fixed(100.0, 28.0))
            .focusable(),
        )
}
pub(super) fn particle_section(
    palette: StudioUiPalette,
    id: SceneNodeId,
    node: &raf_core::scene::SceneNode,
) -> UiNode {
    let Some(component) = node.particle_system.as_ref() else {
        return UiNode::new("inspector.particle.empty", UiNodeKind::Panel)
            .with_layout(UiLayout::fit_content());
    };
    let node_id = id.0;
    let button =
        |id: &str, text_key: &str, command: String| action_button(palette, id, text_key, command);
    let mut section = UiNode::new("inspector.particle", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "app.particle_system"))
        .with_child(text_field(
            "inspector.particle.asset.text",
            "inspector.particle.asset.text",
            &component.asset,
            palette,
            1.0,
        ))
        .with_child(toggle_row(
            palette,
            "app.particle_play_on_start",
            "inspector.particle.play_on_start",
            component.play_on_start,
        ))
        .with_child(toggle_row(
            palette,
            "app.particle_looping",
            "inspector.particle.looping",
            component.looping,
        ))
        .with_child(toggle_row(
            palette,
            "app.particle_visible",
            "inspector.particle.visible",
            component.visible,
        ))
        .with_child(
            UiNode::new("inspector.particle.playback", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    compact: UiCompactMode::Wrap,
                    gap: 4.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                })
                .with_child(button(
                    "inspector.particle.play",
                    "app.particle_playback.playing",
                    format!("inspector.particle.play:{node_id}"),
                ))
                .with_child(button(
                    "inspector.particle.pause",
                    "app.particle_playback.paused",
                    format!("inspector.particle.pause:{node_id}"),
                ))
                .with_child(button(
                    "inspector.particle.freeze",
                    "app.particle_playback.frozen",
                    format!("inspector.particle.freeze:{node_id}"),
                ))
                .with_child(button(
                    "inspector.particle.stop",
                    "app.particle_playback.stopped",
                    format!("inspector.particle.stop:{node_id}"),
                )),
        )
        .with_child(range_labeled(
            palette,
            "app.particle_time_scale",
            "inspector.particle.time_scale",
            component.time_scale,
            0.0,
            4.0,
            0.05,
        ))
        .with_child(range_labeled(
            palette,
            "app.particle_rate_scale",
            "inspector.particle.rate_scale",
            component.rate_scale,
            0.0,
            4.0,
            0.05,
        ))
        .with_child(range_labeled(
            palette,
            "app.particle_max_particles",
            "inspector.particle.max_particles",
            component.max_particles as f32,
            0.0,
            250_000.0,
            1_000.0,
        ))
        .with_child(section_label(palette, "app.particle_color_tint"))
        .with_child(
            UiNode::new(
                "inspector.particle.color_tint.swatch-row",
                UiNodeKind::Toolbar,
            )
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 8.0,
                ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
            })
            .with_child(
                UiNode::new("inspector.particle.color_tint.swatch", UiNodeKind::Panel)
                    .with_layout(UiLayout::fixed(44.0, 22.0))
                    .with_style(UiStyle {
                        fill: [
                            component.color_tint[0],
                            component.color_tint[1],
                            component.color_tint[2],
                            component.color_tint[3].max(32),
                        ],
                        border: palette.tokens().border,
                        text: palette.tokens().text,
                        border_width: 1.0,
                        radius: 3.0,
                        opacity: 1.0,
                    }),
            )
            .with_child(
                UiNode::new("inspector.particle.color_tint.hex", UiNodeKind::Label)
                    .with_text_value(format!(
                        "#{:02X}{:02X}{:02X}{:02X}",
                        component.color_tint[0],
                        component.color_tint[1],
                        component.color_tint[2],
                        component.color_tint[3]
                    ))
                    .with_text_style(UiTextStyle::body(palette.tokens().text))
                    .with_layout(UiLayout::fit_content()),
            ),
        )
        .with_child(range_labeled(
            palette,
            "app.color_r",
            "inspector.particle.color_tint_r",
            component.color_tint[0] as f32,
            0.0,
            255.0,
            1.0,
        ))
        .with_child(range_labeled(
            palette,
            "app.color_g",
            "inspector.particle.color_tint_g",
            component.color_tint[1] as f32,
            0.0,
            255.0,
            1.0,
        ))
        .with_child(range_labeled(
            palette,
            "app.color_b",
            "inspector.particle.color_tint_b",
            component.color_tint[2] as f32,
            0.0,
            255.0,
            1.0,
        ))
        .with_child(range_labeled(
            palette,
            "app.color_a",
            "inspector.particle.color_tint_a",
            component.color_tint[3] as f32,
            0.0,
            255.0,
            1.0,
        ))
        .with_child(section_label(palette, "app.particle_quality"));
    let qualities = [
        (
            "potato",
            "app.particle_quality.potato",
            raf_core::scene::ParticleQuality::Potato,
        ),
        (
            "low",
            "app.particle_quality.low",
            raf_core::scene::ParticleQuality::Low,
        ),
        (
            "medium",
            "app.particle_quality.medium",
            raf_core::scene::ParticleQuality::Medium,
        ),
        (
            "high",
            "app.particle_quality.high",
            raf_core::scene::ParticleQuality::High,
        ),
        (
            "epic",
            "app.particle_quality.epic",
            raf_core::scene::ParticleQuality::Epic,
        ),
    ];
    let mut quality_row = UiNode::new("inspector.particle.quality", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            compact: UiCompactMode::Wrap,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        });
    for (slug, key, quality) in qualities {
        let class = if component.quality == quality {
            "inspector-particle-quality inspector-particle-quality-active"
        } else {
            "inspector-particle-quality"
        };
        quality_row = quality_row.with_child(
            UiNode::new(
                format!("inspector.particle.quality.{slug}"),
                UiNodeKind::Button,
            )
            .with_class(class)
            .with_layout(UiLayout {
                min_size: [60.0, 26.0],
                ..UiLayout::fixed(0.0, 26.0)
            })
            .with_text_key(key)
            .with_text_style(UiTextStyle::button(palette.tokens().text))
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("inspector.particle.quality:{slug}:{node_id}"),
            )),
        );
    }
    section = section.with_child(quality_row);
    section.with_child(action_button(
        palette,
        "inspector.particle.edit-asset",
        "particle_editor.edit_asset",
        format!("particle_editor.open-for-entity:{node_id}"),
    ))
}

pub(super) fn camera_section(
    palette: StudioUiPalette,
    node: &raf_core::scene::SceneNode,
) -> UiNode {
    let mut section = UiNode::new("inspector.camera", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "camera.component"))
        .with_child(toggle_row(
            palette,
            "camera.enabled",
            "inspector.camera.enabled",
            node.game_camera.is_some(),
        ));
    if let Some(lens) = &node.game_camera {
        section = section.with_child(toggle_row(
            palette,
            "camera.orthographic",
            "inspector.camera.orthographic",
            lens.orthographic,
        ));
        for field in ["fov_degrees", "near", "far", "ortho_scale"] {
            let key = format!("inspector.camera.{field}.text");
            section = section.with_child(
                UiNode::new(format!("{key}.row"), UiNodeKind::Toolbar)
                    .with_layout(UiLayout {
                        flow: UiFlow::Row,
                        gap: 6.0,
                        ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
                    })
                    .with_child(
                        section_label(palette, &format!("camera.{field}")).with_layout(UiLayout {
                            grow: 1.0,
                            ..UiLayout::fit_content()
                        }),
                    )
                    .with_child(
                        UiNode::text_input(
                            &key,
                            UiTextInput {
                                value_key: key.clone(),
                                placeholder_key: None,
                                max_length: 24,
                                multiline: false,
                                password: false,
                                submit_command: Some(format!("inspector.camera.commit:{field}")),
                            },
                        )
                        .with_class("inspector-input")
                        .with_layout(UiLayout::fixed(100.0, 28.0))
                        .focusable(),
                    ),
            );
        }
        section = section.with_child(action_button(
            palette,
            "inspector.camera.startup",
            "camera.use_startup",
            "project-settings.runtime.camera.selected".into(),
        ));
    }
    section
}
pub(super) fn light_section(palette: StudioUiPalette, node: &raf_core::scene::SceneNode) -> UiNode {
    let mut section = UiNode::new("inspector.light", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "app.light_component"))
        .with_child(toggle_row(
            palette,
            "light.enabled",
            "app.light_enabled",
            node.light.is_some(),
        ));
    if let Some(light) = &node.light {
        section = section
            .with_child(action_button(
                palette,
                "inspector.light.point",
                "app.light_point",
                "inspector.light.kind:point".into(),
            ))
            .with_child(action_button(
                palette,
                "inspector.light.spot",
                "app.light_spot",
                "inspector.light.kind:spot".into(),
            ));
        for (field, value) in [
            ("intensity", light.intensity),
            ("range", light.range),
            ("color", 0.0),
        ] {
            let key = format!("inspector.light.{field}.text");
            let display = if field == "color" {
                format!(
                    "#{:02X}{:02X}{:02X}",
                    light.color[0], light.color[1], light.color[2]
                )
            } else {
                format!("{value:.2}")
            };
            section = section.with_child(
                UiNode::new(format!("{key}.row"), UiNodeKind::Toolbar)
                    .with_layout(UiLayout {
                        flow: UiFlow::Row,
                        gap: 6.0,
                        ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
                    })
                    .with_child(
                        section_label(
                            palette,
                            match field {
                                "intensity" => "app.light_intensity",
                                "range" => "app.light_range",
                                _ => "app.light_color",
                            },
                        )
                        .with_layout(UiLayout {
                            grow: 1.0,
                            ..UiLayout::fit_content()
                        }),
                    )
                    .with_child(
                        UiNode::text_input(
                            &key,
                            UiTextInput {
                                value_key: key.clone(),
                                placeholder_key: None,
                                max_length: 24,
                                multiline: false,
                                password: false,
                                submit_command: Some(format!("inspector.light.commit:{field}")),
                            },
                        )
                        .with_class("inspector-input")
                        .with_text_value(display)
                        .with_layout(UiLayout::fixed(100.0, 28.0))
                        .focusable(),
                    ),
            );
        }
    }
    section
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn material_section(
    palette: StudioUiPalette,
    id: SceneNodeId,
    node: &raf_core::scene::SceneNode,
    project_assets: &[String],
    resolution: Option<&MaterialSectionResolution>,
    open_dropdown: Option<InspectorDropdown>,
) -> UiNode {
    material_section_with_project(
        palette,
        id,
        node,
        project_assets,
        resolution,
        open_dropdown,
        None,
    )
}

pub(super) fn material_section_with_project(
    palette: StudioUiPalette,
    id: SceneNodeId,
    node: &raf_core::scene::SceneNode,
    project_assets: &[String],
    resolution: Option<&MaterialSectionResolution>,
    open_dropdown: Option<InspectorDropdown>,
    project_root: Option<&std::path::Path>,
) -> UiNode {
    let node_id = id.0;
    let document = node
        .material
        .as_ref()
        .and_then(|material| material.path.as_deref());
    let resolved_document = resolution.and_then(|value| value.document.as_deref());
    let mut section = UiNode::new("inspector.material", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "app.material_v2"))
        .with_child(
            UiNode::new("inspector.material.status", UiNodeKind::Label)
                .with_text_key(if node.material.is_some() {
                    "app.material_attached"
                } else {
                    "app.material_absent"
                })
                .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
                .with_layout(UiLayout::fit_content()),
        )
        .with_child(
            UiNode::new("inspector.material.buttons", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::RowWrap,
                    gap: 4.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                })
                .with_child(action_button(
                    palette,
                    "inspector.material.attach",
                    "app.material_attach",
                    format!("inspector.material.attach:{node_id}"),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.material.remove",
                    "app.material_remove",
                    format!("inspector.material.remove:{node_id}"),
                )),
        )
        .with_child(section_label(palette, "app.material_document"))
        .with_child(material_document_dropdown(
            palette,
            document,
            project_assets,
            open_dropdown,
        ))
        .with_child(material_document_input(node_id, document))
        .with_child(
            UiNode::new("inspector.material.document.buttons", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::RowWrap,
                    gap: 4.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                })
                .with_child(action_button(
                    palette,
                    "inspector.material.load",
                    "app.material_load",
                    format!("inspector.material.load:{node_id}"),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.material.save",
                    "app.material_save_as",
                    format!("inspector.material.save:{node_id}"),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.material.detach-document",
                    "app.material_detach_document",
                    format!("inspector.material.detach-document:{node_id}"),
                )),
        );

    if let Some(project_root) = project_root {
        let (entries, _) = raf_assets::material_catalog::list_material_documents(project_root);
        let tokens = palette.tokens();
        let current_document = resolved_document.or(document).map(|reference| {
            raf_assets::material_document::normalize_material_document_reference(reference)
                .unwrap_or_else(|_| reference.to_string())
        });
        let mut library = UiNode::new("inspector.material.library", UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                gap: 3.0,
                ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
            })
            .with_child(section_label(palette, "app.materials"));
        if entries.is_empty() {
            library = library.with_child(
                UiNode::new("inspector.material.library.empty", UiNodeKind::Label)
                    .with_text_key("app.material_library_empty")
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout::fit_content()),
            );
        } else {
            for (index, entry) in entries.iter().enumerate() {
                let selected = current_document.as_deref() == Some(entry.reference.as_str());
                library = library.with_child(
                    UiNode::new(
                        format!("inspector.material.pick.{index}"),
                        UiNodeKind::Button,
                    )
                    .with_class(if selected {
                        "inspector-button inspector-material-pick-active"
                    } else {
                        "inspector-button"
                    })
                    .with_layout(UiLayout {
                        flow: UiFlow::Row,
                        align_items: UiAlign::Center,
                        gap: 6.0,
                        padding: UiSpacing::xy(6.0, 2.0),
                        ..UiLayout::fixed(0.0, 36.0).with_width_mode(UiSizeMode::Fill)
                    })
                    .with_style(UiStyle {
                        fill: if selected {
                            tokens.surface_raised
                        } else {
                            tokens.surface_alt
                        },
                        border: if selected { tokens.accent } else { tokens.border },
                        text: tokens.text,
                        border_width: 1.0,
                        radius: 3.0,
                        opacity: 1.0,
                    })
                    .with_accessibility_selected(selected)
                    .focusable()
                    .with_event(UiEventBinding::command(
                        UiEventKind::Click,
                        format!("inspector.material.pick:{index}"),
                    ))
                    .with_child(
                        UiNode::new(
                            format!("inspector.material.pick.{index}.swatch"),
                            UiNodeKind::Panel,
                        )
                        .with_layout(UiLayout::fixed(24.0, 18.0))
                        .with_style(UiStyle {
                            fill: material_swatch_color(entry.asset.albedo),
                            border: tokens.border,
                            text: tokens.text,
                            border_width: 1.0,
                            radius: 3.0,
                            opacity: 1.0,
                        }),
                    )
                    .with_child(
                        UiNode::new(
                            format!("inspector.material.pick.{index}.name"),
                            UiNodeKind::Label,
                        )
                        .with_text_value(entry.name.clone())
                        .with_text_style(UiTextStyle::button(tokens.text))
                        .with_layout(UiLayout {
                            grow: 1.0,
                            ..UiLayout::fit_content().with_text_safe_area(true)
                        }),
                    )
                    .with_child(
                        UiNode::new(
                            format!("inspector.material.pick.{index}.reference"),
                            UiNodeKind::Label,
                        )
                        .with_text_value(entry.reference.clone())
                        .with_text_style(UiTextStyle::body(tokens.text_muted))
                        .with_text_overflow(UiTextOverflow::Ellipsis)
                        .with_layout(
                            UiLayout::fixed(110.0, 22.0).with_text_safe_area(true),
                        ),
                    ),
                );
            }
        }
        section = section.with_child(library);
    }

    if let Some(material) = &node.material {
        let asset = resolution
            .map(|value| &value.asset)
            .unwrap_or(&material.asset);
        let source = resolution.map(|value| value.source).unwrap_or({
            if material.path.is_some() {
                MaterialSourceView::Document
            } else {
                MaterialSourceView::Inline
            }
        });
        section = section
            .with_child(metadata_key_line(
                palette,
                "app.material_source",
                material_source_key(source),
            ))
            .with_child(metadata_line(
                palette,
                "app.material_document_path",
                resolved_document.or(document).unwrap_or("-"),
            ))
            .with_child(material_preview(palette, asset))
            .with_child(metadata_line(
                palette,
                "app.material_albedo",
                &material_albedo_hex(asset.albedo),
            ));
        if material.path.is_none() {
            let mut looks = UiNode::new("inspector.material.looks", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::RowWrap, gap: 4.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                });
            for (slug, label) in [
                ("glass","app.material_look_glass"), ("metal","app.material_look_metal"),
                ("matte","app.material_look_matte"), ("glow","app.material_look_glow"),
            ] {
                let key = format!("inspector.material.look.{slug}");
                looks = looks.with_child(action_button(palette, &key, label,
                    format!("inspector.material.look:{slug}:{node_id}")));
            }
            section = section.with_child(looks)
                .with_child(range_labeled(palette,"app.material_reflectance",
                    "inspector.material.factor.reflectance",asset.reflectance,0.,1.,0.01))
                .with_child(range_labeled(palette,"app.material_emissive_strength",
                    "inspector.material.factor.emissive_strength",asset.emissive_strength,0.,16.,0.1))
                .with_child(range_labeled(palette,"app.material_roughness",
                    "inspector.material.factor.roughness",asset.roughness,0.,1.,0.01))
                .with_child(range_labeled(palette,"app.material_metallic",
                    "inspector.material.factor.metallic",asset.metallic,0.,1.,0.01));
        } else {
            section = section
            .with_child(metadata_line(
                palette,
                "app.material_metallic",
                &format!("{:.2}", asset.metallic),
            ))
            .with_child(metadata_line(
                palette,
                "app.material_roughness",
                &format!("{:.2}", asset.roughness),
            ))
                .with_child(metadata_line(palette,"app.material_reflectance",&format!("{:.2}",asset.reflectance)))
                .with_child(metadata_line(palette,"app.material_emissive_strength",&format!("{:.2}",asset.emissive_strength)));
        }
        section = section
            .with_child(metadata_key_line(
                palette,
                "app.material_alpha_mode",
                material_alpha_mode_key(asset.alpha_mode),
            ))
            .with_child(metadata_key_line(
                palette,
                "app.material_billboard",
                match asset.billboard_mode {
                    raf_core::scene::MaterialBillboardMode::None => "app.material_billboard_none",
                    raf_core::scene::MaterialBillboardMode::Camera => {
                        "app.material_billboard_camera"
                    }
                    raf_core::scene::MaterialBillboardMode::CameraYaw => {
                        "app.material_billboard_camera_yaw"
                    }
                },
            ))
            .with_child(section_label(palette, "app.material_highlight"))
            .with_child(toggle_row(
                palette,
                "app.material_highlight_enabled",
                "inspector.material.highlight.enabled",
                asset.highlight.enabled,
            ))
            .with_child(metadata_line(
                palette,
                "app.material_highlight_color",
                &format!(
                    "#{:02X}{:02X}{:02X}",
                    linear_to_srgb_u8(asset.highlight.color[0]),
                    linear_to_srgb_u8(asset.highlight.color[1]),
                    linear_to_srgb_u8(asset.highlight.color[2])
                ),
            ))
            .with_child(range_labeled(
                palette,
                "app.material_highlight_intensity",
                "inspector.material.highlight.intensity",
                asset.highlight.intensity,
                0.0,
                8.0,
                0.1,
            ))
            .with_child(range_labeled(
                palette,
                "app.material_highlight_pulse_speed",
                "inspector.material.highlight.pulse_speed",
                asset.highlight.pulse_speed,
                0.0,
                16.0,
                0.1,
            ))
            .with_child(metadata_key_line(
                palette,
                "app.material_highlight_mode",
                match asset.highlight.mode {
                    raf_core::scene::HighlightMode::Emissive => {
                        "app.material_highlight_mode_emissive"
                    }
                    raf_core::scene::HighlightMode::Rim => "app.material_highlight_mode_rim",
                    raf_core::scene::HighlightMode::Hull => "app.material_highlight_mode_hull",
                },
            ));
        {
            let mut row = UiNode::new("inspector.material.billboard-row", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    compact: UiCompactMode::Wrap,
                    gap: 4.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                });
            for (slug, key) in [
                ("none", "app.material_billboard_none"),
                ("camera", "app.material_billboard_camera"),
                ("camera_yaw", "app.material_billboard_camera_yaw"),
            ] {
                let class = if asset.billboard_mode.slug() == slug {
                    "inspector-material-mode inspector-material-mode-active"
                } else {
                    "inspector-material-mode"
                };
                row = row.with_child(
                    UiNode::new(
                        format!("inspector.material.billboard-row.{slug}"),
                        UiNodeKind::Button,
                    )
                    .with_class(class)
                    .with_text_key(key)
                    .with_text_style(UiTextStyle::button(palette.tokens().text))
                    .with_layout(UiLayout::fit_content().with_text_safe_area(true))
                    .focusable()
                    .with_event(UiEventBinding::command(
                        UiEventKind::Click,
                        format!("inspector.material.billboard:{slug}:{node_id}"),
                    )),
                );
            }
            section = section.with_child(row);
        }
        {
            let mut row = UiNode::new("inspector.material.highlight-mode-row", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    compact: UiCompactMode::Wrap,
                    gap: 4.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                });
            for (slug, key) in [
                ("emissive", "app.material_highlight_mode_emissive"),
                ("rim", "app.material_highlight_mode_rim"),
                ("hull", "app.material_highlight_mode_hull"),
            ] {
                let class = if asset.highlight.mode.slug() == slug {
                    "inspector-material-mode inspector-material-mode-active"
                } else {
                    "inspector-material-mode"
                };
                row = row.with_child(
                    UiNode::new(
                        format!("inspector.material.highlight-mode-row.{slug}"),
                        UiNodeKind::Button,
                    )
                    .with_class(class)
                    .with_text_key(key)
                    .with_text_style(UiTextStyle::button(palette.tokens().text))
                    .with_layout(UiLayout::fit_content().with_text_safe_area(true))
                    .focusable()
                    .with_event(UiEventBinding::command(
                        UiEventKind::Click,
                        format!("inspector.material.highlight-mode:{slug}:{node_id}"),
                    )),
                );
            }
            section = section.with_child(row);
        }
        if resolution
            .and_then(|value| value.diagnostic.as_deref())
            .is_some()
        {
            section = section.with_child(
                UiNode::new("inspector.material.document.warning", UiNodeKind::Label)
                    .with_text_key("app.material_source_inline_fallback")
                    .with_tooltip_key("app.material_document_error_hint")
                    .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
                    .with_layout(UiLayout::fit_content()),
            );
        }
        section = section.with_child(section_label(palette, "app.material_textures"));
        for slot in MATERIAL_SLOT_UI {
            section = section.with_child(material_slot_dropdown(
                palette,
                slot,
                slot.slot.reference(asset),
                project_assets,
                open_dropdown,
            ));
        }
        if asset
            .texture_references()
            .any(|reference| reference.starts_with("embedded:"))
        {
            section = section.with_child(
                UiNode::new(
                    "inspector.material.texture.embedded-hint",
                    UiNodeKind::Label,
                )
                .with_text_key("app.material_texture_embedded_hint")
                .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
                .with_layout(UiLayout::fit_content()),
            );
        }
    }

    section
        .with_child(section_label(palette, "runtime.material_json"))
        .with_child(
            UiNode::text_input(
                "inspector.material.json",
                UiTextInput {
                    value_key: "inspector.material.json".into(),
                    placeholder_key: Some("runtime.material_hint".into()),
                    max_length: 32768,
                    multiline: false,
                    password: false,
                    submit_command: Some("inspector.material.commit".into()),
                },
            )
            .with_class("inspector-input")
            .with_tooltip_key("runtime.material_hint")
            .with_layout(UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill))
            .focusable(),
        )
}

pub(super) fn billboard_section(
    palette: StudioUiPalette,
    id: SceneNodeId,
    node: &raf_core::scene::SceneNode,
    project_assets: &[String],
) -> UiNode {
    let node_id = id.0;
    let mut section = UiNode::new("inspector.billboard", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "app.billboard_component"));
    let Some(component) = node.billboard.as_ref() else {
        return section.with_child(
            UiNode::new("inspector.billboard.status", UiNodeKind::Label)
                .with_text_key("app.billboard_status_absent")
                .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
                .with_layout(UiLayout::fit_content()),
        );
    };
    let asset = &component.snapshot;
    let texture_missing = !project_assets.is_empty()
        && !asset.texture.trim().is_empty()
        && !project_assets.iter().any(|row| row == &asset.texture);
    section = section
        .with_child(
            UiNode::new("inspector.billboard.status", UiNodeKind::Label)
                .with_text_key("app.billboard_status_attached")
                .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
                .with_layout(UiLayout::fit_content()),
        )
        .with_child(metadata_line(
            palette,
            "app.billboard_asset",
            &component.asset,
        ))
        .with_child(metadata_line(
            palette,
            "app.billboard_texture",
            &asset.texture,
        ));
    if texture_missing {
        section = section.with_child(
            UiNode::new("inspector.billboard.texture.warning", UiNodeKind::Label)
                .with_text_key("app.billboard_missing_texture")
                .with_tooltip_key("app.billboard_missing_texture")
                .with_text_style(UiTextStyle::body(palette.tokens().warning))
                .with_layout(UiLayout::fit_content()),
        );
    }
    section = section
        .with_child(metadata_line(
            palette,
            "app.billboard_size",
            &format!("{:.2} × {:.2} m", asset.size[0], asset.size[1]),
        ))
        .with_child(metadata_line(
            palette,
            "app.billboard_pivot",
            &format!("[{:.2}, {:.2}]", asset.pivot[0], asset.pivot[1]),
        ))
        .with_child(metadata_line(
            palette,
            "app.billboard_tint",
            &format!(
                "r={:.2} g={:.2} b={:.2} a={:.2}",
                asset.tint[0], asset.tint[1], asset.tint[2], asset.tint[3]
            ),
        ))
        .with_child(metadata_key_line(
            palette,
            "app.material_alpha_mode",
            material_alpha_mode_key(asset.alpha_mode),
        ))
        .with_child(metadata_line(
            palette,
            "app.billboard_alpha_cutoff",
            &format!("{:.2}", asset.alpha_cutoff),
        ))
        .with_child(toggle_row(
            palette,
            "app.billboard_visible",
            "inspector.billboard.visible",
            component.visible,
        ))
        .with_child(toggle_row(
            palette,
            "app.billboard_lit",
            "inspector.billboard.lit",
            asset.lit,
        ))
        .with_child(toggle_row(
            palette,
            "app.billboard_double_sided",
            "inspector.billboard.double_sided",
            asset.double_sided,
        ))
        .with_child(section_label(palette, "app.billboard_facing"));
    let mut facing_row = UiNode::new("inspector.billboard.facing-row", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            compact: UiCompactMode::Wrap,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        });
    for (slug, key) in [
        ("camera", "app.material_billboard_camera"),
        ("camera_yaw", "app.material_billboard_camera_yaw"),
    ] {
        let class = if asset.facing.slug() == slug {
            "inspector-material-mode inspector-material-mode-active"
        } else {
            "inspector-material-mode"
        };
        facing_row = facing_row.with_child(
            UiNode::new(
                format!("inspector.billboard.facing-row.{slug}"),
                UiNodeKind::Button,
            )
            .with_class(class)
            .with_text_key(key)
            .with_text_style(UiTextStyle::button(palette.tokens().text))
            .with_layout(UiLayout::fit_content().with_text_safe_area(true))
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("inspector.billboard.facing:{slug}:{node_id}"),
            )),
        );
    }
    section = section.with_child(facing_row);
    let mut alpha_row = UiNode::new("inspector.billboard.alpha-row", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            compact: UiCompactMode::Wrap,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        });
    for (slug, key) in [
        ("opaque", "app.material_alpha_opaque"),
        ("mask", "app.material_alpha_mask"),
        ("blend", "app.material_alpha_blend"),
    ] {
        let class = if asset.alpha_mode.gltf_label().eq_ignore_ascii_case(slug) {
            "inspector-material-mode inspector-material-mode-active"
        } else {
            "inspector-material-mode"
        };
        alpha_row = alpha_row.with_child(
            UiNode::new(
                format!("inspector.billboard.alpha-row.{slug}"),
                UiNodeKind::Button,
            )
            .with_class(class)
            .with_text_key(key)
            .with_text_style(UiTextStyle::button(palette.tokens().text))
            .with_layout(UiLayout::fit_content().with_text_safe_area(true))
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("inspector.billboard.alpha:{slug}:{node_id}"),
            )),
        );
    }
    section = section
        .with_child(alpha_row)
        .with_child(action_button(
            palette,
            "inspector.billboard.remove",
            "app.billboard_remove",
            format!("inspector.billboard.remove:{node_id}"),
        ));
    section
        .with_child(section_label(palette, "runtime.billboard_json"))
        .with_child(
            UiNode::text_input(
                "inspector.billboard.json",
                UiTextInput {
                    value_key: "inspector.billboard.json".into(),
                    placeholder_key: Some("runtime.billboard_hint".into()),
                    max_length: 32768,
                    multiline: false,
                    password: false,
                    submit_command: Some("inspector.billboard.commit".into()),
                },
            )
            .with_class("inspector-input")
            .with_tooltip_key("runtime.billboard_hint")
            .with_layout(UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill))
            .focusable(),
        )
}

fn material_source_key(source: MaterialSourceView) -> &'static str {
    match source {
        MaterialSourceView::Inline => "app.material_source_inline",
        MaterialSourceView::Document => "app.material_source_document",
        MaterialSourceView::InlineFallback => "app.material_source_inline_fallback",
    }
}

fn material_document_dropdown(
    palette: StudioUiPalette,
    current: Option<&str>,
    project_assets: &[String],
    open: Option<InspectorDropdown>,
) -> UiNode {
    let (options, selected_index) = material_document_options(current, project_assets);
    dropdown_field(
        palette,
        "inspector.material.document",
        "app.material_document_file",
        InspectorDropdown::MaterialDocument,
        open,
        options,
        selected_index,
    )
}

fn material_document_input(node_id: usize, current: Option<&str>) -> UiNode {
    UiNode::text_input(
        "inspector.material.document.text",
        UiTextInput {
            value_key: "inspector.material.document.text".into(),
            placeholder_key: Some("app.material_document_hint".into()),
            max_length: 512,
            multiline: false,
            password: false,
            submit_command: Some(format!("inspector.material.document.commit:{node_id}")),
        },
    )
    .with_class("inspector-input")
    .with_text_value(current.unwrap_or_default().to_string())
    .with_tooltip_key("app.material_document_hint")
    .with_layout(UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill))
    .focusable()
}

fn material_slot_dropdown(
    palette: StudioUiPalette,
    slot: MaterialSlotUi,
    current: Option<&str>,
    project_assets: &[String],
    open: Option<InspectorDropdown>,
) -> UiNode {
    let (options, selected_index) = material_texture_options(current, project_assets);
    dropdown_field(
        palette,
        &format!("inspector.material.texture.{}", slot.slug),
        slot.label_key,
        slot.dropdown,
        open,
        options,
        selected_index,
    )
}

fn material_document_options(
    current: Option<&str>,
    project_assets: &[String],
) -> (Vec<UiSelectOption>, usize) {
    let mut options = vec![UiSelectOption::new("", "app.material_document_none")];
    let mut seen = std::collections::HashSet::new();
    if let Some(current) =
        current.filter(|value| !value.is_empty() && is_safe_material_document_path(value))
    {
        seen.insert(current.to_string());
        options.push(UiSelectOption::new(current, current));
    }
    for asset in project_assets
        .iter()
        .filter(|asset| is_safe_material_document_path(asset))
    {
        if options.len() >= 513 {
            break;
        }
        if seen.insert(asset.clone()) {
            options.push(UiSelectOption::new(asset.clone(), asset.clone()));
        }
    }
    let selected = current.unwrap_or_default();
    let selected_index = options
        .iter()
        .position(|option| option.value == selected)
        .unwrap_or(0);
    (options, selected_index)
}

fn material_texture_options(
    current: Option<&str>,
    project_assets: &[String],
) -> (Vec<UiSelectOption>, usize) {
    let mut options = vec![UiSelectOption::new("", "app.no_texture")];
    let mut seen = std::collections::HashSet::new();
    if let Some(current) = current.filter(|value| !value.is_empty()) {
        if current.starts_with("embedded:") {
            let mut option = UiSelectOption::new(current, current);
            option.disabled = true;
            seen.insert(current.to_string());
            options.push(option);
        } else if is_supported_texture_path(current) {
            seen.insert(current.to_string());
            options.push(UiSelectOption::new(current, current));
        }
    }
    for asset in project_assets
        .iter()
        .filter(|asset| is_supported_texture_path(asset))
    {
        if options.len() >= 513 {
            break;
        }
        if seen.insert(asset.clone()) {
            options.push(UiSelectOption::new(asset.clone(), asset.clone()));
        }
    }
    let selected = current.unwrap_or_default();
    let selected_index = options
        .iter()
        .position(|option| option.value == selected)
        .unwrap_or(0);
    (options, selected_index)
}

fn is_safe_material_document_path(value: &str) -> bool {
    let normalized = value.replace('\\', "/");
    !normalized.is_empty()
        && !normalized.starts_with('/')
        && !normalized.contains(':')
        && !normalized
            .split('/')
            .any(|component| component.is_empty() || matches!(component, "." | ".."))
        && raf_assets::material_document::is_material_document_reference(&normalized)
}

fn material_preview(palette: StudioUiPalette, asset: &raf_core::scene::MaterialAsset) -> UiNode {
    let tokens = palette.tokens();
    let [r, g, b, _] = asset.albedo;
    let [er, eg, eb] = asset.emissive.map(|c| c * asset.emissive_strength);
    let source = format!("builtin://material/{r:.4}/{g:.4}/{b:.4}/{:.4}/{:.4}/{er:.4}/{eg:.4}/{eb:.4}/{:.4}", asset.metallic, asset.roughness, asset.reflectance);
    UiNode::new("inspector.material.preview.group", UiNodeKind::Panel)
        .with_layout(UiLayout { flow: UiFlow::Column, gap: 4.0, align_items: UiAlign::Center,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill) })
        .with_child(UiNode::image("inspector.material.preview.study", UiImage {
            options: Default::default(), source: UiImageSource::new(source), fit: UiImageFit::Contain, tint: None,
        }).with_layout(UiLayout::fixed(128.0, 64.0)).with_accessibility_label_key("app.material_study"))
        .with_child(UiNode::new("inspector.material.preview", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            ..UiLayout::fixed(0.0, 34.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("inspector.material.preview.swatch", UiNodeKind::Panel)
                .with_layout(UiLayout::fixed(46.0, 24.0))
                .with_style(UiStyle {
                    fill: material_swatch_color(asset.albedo),
                    border: tokens.border,
                    text: tokens.text,
                    border_width: 1.0,
                    radius: 3.0,
                    opacity: 1.0,
                }),
        )
        .with_child(
            UiNode::new("inspector.material.preview.label", UiNodeKind::Label)
                .with_text_key("app.material_preview")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fit_content()
                }),
        )
        .with_child(
            UiNode::new("inspector.material.preview.albedo", UiNodeKind::Label)
                .with_text_value(material_albedo_hex(asset.albedo))
                .with_text_style(UiTextStyle::button(tokens.text))
                .with_layout(UiLayout::fixed(78.0, 24.0).with_text_safe_area(true)),
        ))
}

fn material_swatch_color(albedo: [f32; 4]) -> [u8; 4] {
    [
        linear_to_srgb_u8(albedo[0]),
        linear_to_srgb_u8(albedo[1]),
        linear_to_srgb_u8(albedo[2]),
        ((albedo[3].clamp(0.0, 1.0) * 255.0).round() as u8).max(40),
    ]
}

fn material_albedo_hex(albedo: [f32; 4]) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        linear_to_srgb_u8(albedo[0]),
        linear_to_srgb_u8(albedo[1]),
        linear_to_srgb_u8(albedo[2])
    )
}

fn linear_to_srgb_u8(value: f32) -> u8 {
    let value = value.clamp(0.0, 1.0);
    let srgb = if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0).round().clamp(0.0, 255.0) as u8
}

pub(super) fn terrain_section(
    palette: StudioUiPalette,
    id: SceneNodeId,
    node: &raf_core::scene::SceneNode,
) -> UiNode {
    let node_id = id.0;
    let mut section = UiNode::new("inspector.terrain", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "app.terrain"))
        .with_child(
            UiNode::new("inspector.terrain.status", UiNodeKind::Label)
                .with_text_key(if node.terrain.is_some() {
                    "app.terrain_attached"
                } else {
                    "app.terrain_absent"
                })
                .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
                .with_layout(UiLayout::fit_content()),
        )
        .with_child(
            UiNode::new("inspector.terrain.buttons", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::RowWrap,
                    gap: 4.0,
                    ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
                })
                .with_child(action_button(
                    palette,
                    "inspector.terrain.attach",
                    "app.terrain_attach",
                    format!("inspector.terrain.attach:{node_id}"),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.terrain.remove",
                    "app.terrain_remove",
                    format!("inspector.terrain.remove:{node_id}"),
                )),
        );
    if let Some(terrain) = &node.terrain {
        section = section.with_child(metadata_line(
            palette,
            "app.terrain_asset",
            terrain.asset.as_str(),
        ));
    }
    section
        .with_child(section_label(palette, "runtime.terrain_json"))
        .with_child(
            UiNode::text_input(
                "inspector.terrain.json",
                UiTextInput {
                    value_key: "inspector.terrain.json".into(),
                    placeholder_key: Some("runtime.terrain_hint".into()),
                    max_length: 32768,
                    multiline: false,
                    password: false,
                    submit_command: Some("inspector.terrain.commit".into()),
                },
            )
            .with_class("inspector-input")
            .with_tooltip_key("runtime.terrain_hint")
            .with_layout(UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill))
            .focusable(),
        )
}

fn material_alpha_mode_key(mode: raf_core::scene::MaterialAlphaMode) -> &'static str {
    match mode {
        raf_core::scene::MaterialAlphaMode::Opaque => "app.material_alpha_opaque",
        raf_core::scene::MaterialAlphaMode::Mask => "app.material_alpha_mask",
        raf_core::scene::MaterialAlphaMode::Blend => "app.material_alpha_blend",
    }
}

pub(super) fn surface_section(
    palette: StudioUiPalette,
    id: SceneNodeId,
    node: &raf_core::scene::SceneNode,
) -> UiNode {
    let mut section = UiNode::new("inspector.surface", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "app.surface"))
        .with_child(toggle_row(
            palette,
            "commands.param.unlit",
            "inspector.surface.unlit",
            node.surface.unlit,
        ))
        .with_child(toggle_row(
            palette,
            "commands.param.double_sided",
            "inspector.surface.double_sided",
            node.surface.double_sided,
        ))
        .with_child(surface_tiling_row(palette, id, node.surface.texture_tiling))
        .with_child(surface_pivot_row(palette, id, node.pivot));
    if let Some(grid) = raf_core::scene::instance_grid::InstanceGrid::from_node(node) {
        let columns = grid.max_columns();
        let rows = grid.max_rows();
        section = section
            .with_child(section_label(palette, "app.grid_visual"))
            .with_child(range_labeled(palette, "app.grid_columns", "inspector.grid.instance_columns",
                grid.columns as f32, 1., columns, 1.))
            .with_child(range_labeled(palette, "app.grid_rows", "inspector.grid.instance_rows",
                grid.rows as f32, 1., rows, 1.));
        for (label, key, spacing) in [
            ("app.grid_spacing_x", "inspector.grid.instance_step_x", grid.step_x),
            ("app.grid_spacing_z", "inspector.grid.instance_step_z", grid.step_z),
        ] {
            let limit = spacing.abs().max(20.);
            section = section.with_child(range_labeled(palette, label, key, spacing, -limit, limit, 0.1));
        }
        section = section.with_child(action_button(palette, "inspector.grid.remove",
            "app.grid_remove", format!("inspector.grid.remove:{}", id.0)));
    } else if raf_core::scene::instance_grid::InstanceGrid::can_add(node) {
        section = section.with_child(action_button(palette, "inspector.grid.add",
            "app.grid_visual", format!("inspector.range:inspector.grid.instance_columns:2:{}", id.0))
            .with_tooltip_key("app.grid_hint"));
    }
    section
}

fn surface_tiling_row(palette: StudioUiPalette, id: SceneNodeId, tiling: [f32; 2]) -> UiNode {
    UiNode::new("inspector.surface.tiling", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "commands.param.tiling"))
        .with_child(surface_tiling_axis(palette, id, 0, "U", tiling[0]))
        .with_child(surface_tiling_axis(palette, id, 1, "V", tiling[1]))
}

fn surface_tiling_axis(
    palette: StudioUiPalette,
    id: SceneNodeId,
    axis: usize,
    label: &str,
    value: f32,
) -> UiNode {
    let next = |delta: f32| ((value + delta) * 100.0).round().clamp(25.0, 12_800.0) / 100.0;
    let axis_key = if axis == 0 { "x" } else { "y" };
    let command = |value: f32| {
        format!(
            "inspector.range:inspector.surface.tiling.{axis_key}:{value}:{}",
            id.0
        )
    };
    UiNode::new(
        format!("inspector.surface.tiling.{axis_key}"),
        UiNodeKind::Toolbar,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 4.0,
        ..UiLayout::fixed(0.0, 26.0).with_width_mode(UiSizeMode::Fill)
    })
    .with_child(
        UiNode::new(
            format!("inspector.surface.tiling.{axis_key}.label"),
            UiNodeKind::Label,
        )
        .with_text_value(label)
        .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
        .with_layout(UiLayout::fixed(18.0, 24.0)),
    )
    .with_child(surface_step_button(
        palette,
        format!("inspector.surface.tiling.{axis_key}.minus"),
        "-",
        command(next(-0.25)),
    ))
    .with_child(
        UiNode::new(
            format!("inspector.surface.tiling.{axis_key}.value"),
            UiNodeKind::Label,
        )
        .with_text_value(format!("{value:.2}"))
        .with_text_style(UiTextStyle::button(palette.tokens().text))
        .with_layout(UiLayout {
            grow: 1.0,
            min_size: [48.0, 24.0],
            ..UiLayout::fixed(0.0, 24.0)
        }),
    )
    .with_child(surface_step_button(
        palette,
        format!("inspector.surface.tiling.{axis_key}.plus"),
        "+",
        command(next(0.25)),
    ))
}

fn surface_step_button(
    palette: StudioUiPalette,
    id: String,
    label: &str,
    command: String,
) -> UiNode {
    UiNode::new(id, UiNodeKind::Button)
        .with_class("inspector-button")
        .with_layout(UiLayout::fixed(26.0, 24.0))
        .with_text_value(label)
        .with_text_style(UiTextStyle::button(palette.tokens().text))
        .focusable()
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

fn surface_pivot_row(
    palette: StudioUiPalette,
    id: SceneNodeId,
    pivot: raf_core::scene::PivotMode,
) -> UiNode {
    let mut buttons = UiNode::new("inspector.surface.pivot.buttons", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            gap: 4.0,
            ..UiLayout::fixed(0.0, 24.0).with_width_mode(UiSizeMode::Fill)
        });
    for (mode, label_key) in [
        (raf_core::scene::PivotMode::Center, "app.pivot_center"),
        (raf_core::scene::PivotMode::Base, "app.pivot_base"),
        (raf_core::scene::PivotMode::Corner, "app.pivot_corner"),
    ] {
        let active = mode == pivot;
        buttons = buttons.with_child(
            UiNode::new(
                format!("inspector.surface.pivot.{}", mode.slug()),
                UiNodeKind::Button,
            )
            .with_class("inspector-button")
            .with_layout(UiLayout {
                grow: 1.0,
                min_size: [0.0, 24.0],
                ..UiLayout::fixed(0.0, 24.0)
            })
            .with_text_key(label_key)
            .with_text_style(UiTextStyle::button(if active {
                palette.tokens().text
            } else {
                palette.tokens().text_muted
            }))
            .with_accessibility_selected(active)
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                format!("inspector.pivot:{}:{}", mode.slug(), id.0),
            )),
        );
    }
    UiNode::new("inspector.surface.pivot", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "app.pivot"))
        .with_child(buttons)
}

fn kind_label(kind: raf_core::scene::ColliderType) -> &'static str {
    match kind {
        raf_core::scene::ColliderType::None => "None",
        raf_core::scene::ColliderType::Aabb => "Aabb",
        raf_core::scene::ColliderType::ConvexHull => "ConvexHull",
        raf_core::scene::ColliderType::MeshCollider => "MeshCollider",
    }
}

fn collider_label_key(kind: raf_core::scene::ColliderType) -> &'static str {
    match kind {
        raf_core::scene::ColliderType::None => "app.collider_none",
        raf_core::scene::ColliderType::Aabb => "app.collider_aabb",
        raf_core::scene::ColliderType::ConvexHull => "app.collider_convex_hull",
        raf_core::scene::ColliderType::MeshCollider => "app.collider_mesh",
    }
}

fn body_type_label(kind: raf_core::scene::RigidBodyType) -> &'static str {
    match kind {
        raf_core::scene::RigidBodyType::Static => "Static",
        raf_core::scene::RigidBodyType::Dynamic => "Dynamic",
        raf_core::scene::RigidBodyType::Kinematic => "Kinematic",
    }
}

fn body_type_label_key(kind: raf_core::scene::RigidBodyType) -> &'static str {
    match kind {
        raf_core::scene::RigidBodyType::Static => "app.body_static",
        raf_core::scene::RigidBodyType::Dynamic => "app.body_dynamic",
        raf_core::scene::RigidBodyType::Kinematic => "app.body_kinematic",
    }
}
