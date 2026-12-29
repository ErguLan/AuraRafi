//! One-shot, non-blocking Game setup anchored to the live scene viewport.
mod graphics;
mod studio;
mod studio_ui;
use super::{
    EditorRect, NativeGameWorkbench, NativeWorkbenchIntent, Project, SceneGraph, SessionId,
};
use crate::native_editor_runtime::NativeEditorRuntime;
use raf_core::project::starter::{Starter, CAMERAS, JUMPS, STYLES, WORLD_SIZES};
use raf_render::api_graphic_basic::ui_surface::{StudioUiPalette, UiSurface};
use raf_ui::{
    UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon, UiIconId, UiIconSize, UiJustify,
    UiLayout, UiNode, UiNodeKind, UiOverflow, UiScrollAxis, UiSpacing, UiStyle, UiTextStyle,
};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Main,
    Settings,
    Camera,
    Style,
    Jump,
    World,
}
pub(super) struct Panel {
    pub(super) session: SessionId,
    draft: Starter,
    graphics: graphics::Selection,
    studio: Option<studio::Studio>,
    page: Page,
    failed: bool,
}
impl NativeGameWorkbench {
    pub(crate) fn mount_starter(&mut self, show: bool, side: bool) {
        self.starter = show.then(|| Panel {
            session: self.active_session_id(),
            graphics: graphics::Selection::default(),
            studio: None,
            draft: Starter {
                camera: if side { 3 } else { 0 },
                ..Starter::suggested()
            },
            page: Page::Main,
            failed: false,
        });
        self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
    }
    pub(super) fn starter_action(&mut self, key: &str, intents: &mut Vec<NativeWorkbenchIntent>) {
        let session = self.active_session_id();
        let Some(panel) = self.starter.as_mut().filter(|p| p.session == session) else {
            return;
        };
        let d = &mut panel.draft;
        match key {
            "back" if d.confirm => d.confirm = false,
            "back" if panel.page == Page::Main => d.confirm = true,
            "back" if panel.page == Page::Settings => panel.page = Page::Main,
            "back" if panel.page == Page::World => panel.page = Page::Main,
            "back" => panel.page = Page::Settings,
            "close" => d.confirm = true,
            "cancel" => d.confirm = false,
            "skip" => self.starter = None,
            "player" => d.player = !d.player,
            "proximity" => d.proximity = !d.proximity,
            "physics_props" => d.physics_props = !d.physics_props,
            "ai_npc" => d.ai_npc = !d.ai_npc,
            "inventory" => d.inventory = !d.inventory,
            "movement" => d.movement = !d.movement,
            "respawn" => d.respawn = !d.respawn,
            "ragdoll" => d.ragdoll = !d.ragdoll,

            "options" => panel.page = Page::Settings,
            "camera" => panel.page = Page::Camera,
            "style" => panel.page = Page::Style,
            "jump" => panel.page = Page::Jump,
            "world" => panel.page = Page::World,
            "apply"
                if !d.player
                    && !d.proximity
                    && !d.physics_props
                    && !d.ai_npc
                    && !d.inventory
                    && d.world == 0 =>
            {
                self.starter = None;
            }
            "apply" => intents.push(NativeWorkbenchIntent::ApplyStarter),
            _ => {
                let Some(("pick", raw)) = key.split_once('.') else {
                    return;
                };
                let Ok(index) = raw.parse::<usize>() else {
                    return;
                };

                match panel.page {
                    Page::Camera if index < CAMERAS.len() => {
                        d.camera = index;
                        panel.page = Page::Settings;
                    }
                    Page::Style if index < STYLES.len() => {
                        d.style = index;
                        panel.page = Page::Settings;
                    }
                    Page::Jump if index < JUMPS.len() => {
                        d.jump = index;
                        panel.page = Page::Settings;
                    }
                    Page::World if index < WORLD_SIZES.len() => {
                        d.world = index;
                        panel.page = Page::Main;
                    }
                    _ => return,
                }
            }
        }
        self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
    }
    pub(crate) fn apply_starter(
        &mut self,
        runtime: &mut NativeEditorRuntime,
        scene: &mut SceneGraph,
        project: &Project,
    ) -> Option<bool> {
        let session = self.active_session_id();
        let draft = self
            .starter
            .as_ref()
            .filter(|p| p.session == session)?
            .draft;
        let objects = draft.player
            || draft.proximity
            || draft.physics_props
            || draft.ai_npc
            || draft.inventory;
        let world_changed = draft.world_needs_resize();
        // Graphics Studio owns its own history entry. Applying gameplay
        // later must not reapply a preset over custom lighting adjustments.
        if !objects && !world_changed {
            self.starter = None;
            return None;
        }
        let staged = if objects {
            draft.prepare_scene(scene, project)
        } else {
            Ok(scene.clone())
        };
        let mut next = match staged {
            Ok(next) => next,
            Err(error) => {
                tracing::warn!(%error,"Could not apply Game starter");
                if let Some(panel) = self.starter.as_mut().filter(|p| p.session == session) {
                    panel.failed = true;
                }
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
                return None;
            }
        };
        if world_changed {
            let mut args = std::collections::BTreeMap::new();
            args.insert("extent".to_string(), draft.world_extent().to_string());
            let mut params = serde_json::Map::new();
            params.insert(
                "extent".to_string(),
                serde_json::Value::String(draft.world_extent().to_string()),
            );
            if let Some(size_m) = draft.world_size_m() {
                args.insert("size_m".to_string(), size_m.to_string());
                params.insert("size_m".to_string(), serde_json::json!(size_m));
            }
            let parsed = crate::commands::ParsedCommand {
                raw: "terrain.world.resize".to_string(),
                name: "terrain.world.resize".to_string(),
                args,
                positional: Vec::new(),
                structured_args: Some(serde_json::Value::Object(params)),
            };
            let output = crate::commands::terrain::execute_with_scene(
                &parsed,
                Some(project.path.as_path()),
                &mut next,
            );
            if output.level == crate::commands::CommandLevel::Error
                || output.json.get("ok").and_then(serde_json::Value::as_bool) == Some(false)
            {
                let error = output
                    .lines
                    .first()
                    .cloned()
                    .unwrap_or_else(|| output.title.clone());
                tracing::warn!(%error,"Could not resize Game starter world");
                if let Some(panel) = self.starter.as_mut().filter(|p| p.session == session) {
                    panel.failed = true;
                }
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
                return None;
            }
        }
        runtime.record_scene_change(std::mem::replace(scene, next), scene);
        if draft.inventory {
            if let Err(error) = mount_satchel_interface(project) {
                tracing::warn!(%error, "Could not mount starter satchel interface");
            }
        }
        if world_changed {
            runtime.game_viewport_mut().invalidate_terrain_preview();
        }
        self.starter = None;
        self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
        if objects || world_changed {
            self.refresh_asset_catalog();
        }
        objects.then_some(draft.proximity)
    }
}
const INK: [u8; 4] = [239, 244, 255, 255];
const MUTED: [u8; 4] = [187, 188, 195, 255];
const ACCENT: [u8; 4] = [255, 167, 80, 255];
const SURFACE: [u8; 4] = [49, 51, 57, 255];
fn fill(color: [u8; 4], radius: f32) -> UiStyle {
    UiStyle {
        fill: color,
        radius,
        ..UiStyle::transparent()
    }
}
fn label(id: &str, key: &str, width: f32, style: UiTextStyle) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(style)
        .with_layout(UiLayout::fixed(width.max(1.), 18.))
}
fn row(w: f32, h: f32) -> UiLayout {
    UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        justify_content: UiJustify::SpaceBetween,
        ..UiLayout::fixed(w, h)
    }
}
fn button(key: &str, title: &str, w: f32, h: f32) -> UiNode {
    UiNode::new(format!("starter.{key}"), UiNodeKind::Button)
        .focusable()
        .with_accessibility_label_key(title)
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            format!("starter.{key}"),
        ))
        .with_layout(UiLayout {
            padding: UiSpacing::xy(10., 0.),
            ..row(w, h)
        })
        .with_style(fill(SURFACE, 8.))
}
fn action(w: f32, key: &str, title: &str, primary: bool) -> UiNode {
    button(key, title, w, 32.)
        .with_layout(UiLayout {
            justify_content: UiJustify::Center,
            ..row(w, 32.)
        })
        .with_style(fill(if primary { ACCENT } else { SURFACE }, 8.))
        .with_child(label(
            &format!("starter.{key}.label"),
            title,
            w - 20.,
            UiTextStyle::button(if primary { [15, 33, 60, 255] } else { INK }),
        ))
}
impl Panel {
    pub(super) fn surface(
        &self,
        palette: StudioUiPalette,
        canvas: EditorRect,
    ) -> (UiSurface, EditorRect) {
        if let Some(studio) = &self.studio {
            return studio.surface(palette, canvas);
        }
        let d = self.draft;
        let has_selection = d.player || d.proximity || d.physics_props || d.ai_npc || d.inventory;
        let has_changes = has_selection || d.world != 0;
        let mut kit = raf_ui::components::UiComponents::for_palette(palette);
        kit.tokens.surface_alt = SURFACE;
        kit.tokens.text = INK;
        kit.tokens.text_muted = MUTED;
        kit.tokens.accent = ACCENT;
        kit.tokens.border = [91, 108, 137, 255];
        kit.tokens.chrome = None;
        let toggle = |w, key: &str, value, hint: bool| {
            let id = format!("starter.{key}");
            kit.switch_row(
                &id,
                &id,
                hint.then(|| format!("{id}_hint")).as_deref(),
                value,
                w,
                raf_ui::UiAction::Command { name: id.clone() },
            )
        };
        let margin = 12_f32.min(canvas.width * 0.04).min(canvas.height * 0.04);
        let available_width = (canvas.width - margin * 2.).max(1.);
        let (title, base): (&str, f32) = if d.confirm {
            ("starter.exit", 156.)
        } else {
            match self.page {
                Page::Main => (
                    "starter.title",
                    428. + if d.player { 38. } else { 0. }
                        + if self.graphics.selected() { 38. } else { 0. },
                ),
                Page::Settings => ("starter.options", 344.),
                Page::Jump => ("starter.leap", 326.),
                Page::Style => ("starter.pace", 212.),
                Page::Camera => ("starter.cam", 288.),
                Page::World => ("starter.world_size", 250.),
            }
        };
        let desired = base + if self.failed { 24. } else { 0. };
        let height = desired.min((canvas.height - 2. * margin).max(1.));
        let scroll = height < desired;
        let gutter = if scroll { 14. } else { 0. };
        let width = available_width.min(282. + gutter);
        let w = (width - 24. - gutter).max(1.);
        let rect = EditorRect::new(
            canvas.x + margin,
            canvas.y + canvas.height - height - margin,
            width,
            height,
        );
        let mut root = if scroll {
            UiNode::scroll_view("starter.panel", UiScrollAxis::Vertical)
        } else {
            UiNode::new("starter.panel", UiNodeKind::Panel)
        }
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            overflow: if scroll {
                UiOverflow::ScrollY
            } else {
                UiOverflow::Clip
            },
            padding: UiSpacing {
                right: 12. + gutter,
                ..UiSpacing::same(12.)
            },
            gap: 6.,
            ..UiLayout::fixed(width, height)
        })
        .with_style(UiStyle {
            border: [73, 74, 81, 255],
            border_width: 1.,
            ..fill([30, 31, 36, 253], 15.)
        });
        let close = if d.confirm { "cancel" } else { "close" };
        let header = UiNode::new("starter.heading", UiNodeKind::Toolbar)
            .with_layout(row(w, 26.))
            .with_child(label(
                "starter.heading.text",
                title,
                w - 30.,
                UiTextStyle::panel_title(INK),
            ))
            .with_child(
                button(close, "starter.close", 26., 26.)
                    .with_layout(UiLayout::fixed(26., 26.))
                    .with_icon(
                        UiIcon::new(UiIconId::Close)
                            .with_size(UiIconSize::Small)
                            .with_tint(INK),
                    ),
            );
        root = root.with_child(header);
        if self.failed {
            root = root.with_child(label(
                "starter.error",
                "starter.failed",
                w,
                UiTextStyle::label([255, 185, 164, 255]),
            ));
        }
        if d.confirm {
            root = root
                .with_child(label(
                    "starter.keep",
                    "starter.keep",
                    w,
                    UiTextStyle::body(MUTED),
                ))
                .with_child(action(w, "skip", "starter.skip", false))
                .with_child(action(w, "back", "starter.cancel", true));
        } else {
            match self.page {
                Page::Main => {
                    root = self.graphics.rows(root, &kit, w).with_child(kit.choice_row(
                        "starter.world",
                        "starter.world_size",
                        &format!("starter.world{}", d.world),
                        w,
                        raf_ui::UiAction::Command {
                            name: "starter.world".into(),
                        },
                    ));
                    root = root.with_child(toggle(w, "player", d.player, true));
                    if d.player {
                        root = root.with_child(
                            button("options", "starter.options", w, 32.)
                                .with_child(label(
                                    "starter.customize",
                                    "starter.options",
                                    w - 52.,
                                    UiTextStyle::button(ACCENT),
                                ))
                                .with_child(
                                    UiNode::new("starter.next", UiNodeKind::Label)
                                        .with_layout(UiLayout::fixed(16., 16.))
                                        .with_icon(
                                            UiIcon::new(UiIconId::ChevronRight)
                                                .with_size(UiIconSize::Small)
                                                .with_tint(ACCENT),
                                        ),
                                ),
                        );
                    }
                    root = root
                        .with_child(toggle(w, "proximity", d.proximity, true))
                        .with_child(toggle(w, "physics_props", d.physics_props, true))
                        .with_child(toggle(w, "ai_npc", d.ai_npc, true))
                        .with_child(toggle(w, "inventory", d.inventory, true))
                        .with_child(action(
                            w,
                            "apply",
                            if has_changes {
                                "starter.apply"
                            } else {
                                "starter.empty"
                            },
                            true,
                        ));
                }
                Page::Settings => {
                    root = root
                        .with_child(toggle(w, "movement", d.movement, false))
                        .with_child(toggle(w, "respawn", d.respawn, false))
                        .with_child(toggle(w, "ragdoll", d.ragdoll, true));
                    for (key, name, index) in [
                        ("camera", "starter.cam", d.camera),
                        ("style", "starter.pace", d.style),
                        ("jump", "starter.leap", d.jump),
                    ] {
                        let id = format!("starter.{key}");
                        root = root.with_child(kit.choice_row(
                            &id,
                            name,
                            &format!("{id}{index}"),
                            w,
                            raf_ui::UiAction::Command { name: id.clone() },
                        ));
                    }
                    root = root.with_child(action(w, "back", "starter.done", true));
                }
                page => {
                    let (kind, count, selected) = match page {
                        Page::Camera => ("camera", CAMERAS.len(), d.camera),
                        Page::Jump => ("jump", JUMPS.len(), d.jump),
                        Page::World => ("world", WORLD_SIZES.len(), d.world),
                        _ => ("style", STYLES.len(), d.style),
                    };
                    for i in 0..count {
                        root = root.with_child(action(
                            w,
                            &format!("pick.{i}"),
                            &format!("starter.{kind}{i}"),
                            selected == i,
                        ));
                    }
                    root = root.with_child(action(w, "back", "starter.cancel", false));
                }
            }
        }
        (UiSurface::new("starter", palette, root), rect)
    }
}

#[test]
fn quick_start_graphics_has_distinct_localized_targets() {
    use raf_render::api_graphic_basic::ui_surface::CpuUiSurfaceHost;
    for language in [raf_core::Language::English, raf_core::Language::Spanish] {
        let mut panel = Panel {
            session: SessionId::new(),
            draft: Starter::suggested(),
            graphics: graphics::Selection::default(),
            studio: None,
            page: Page::Main,
            failed: false,
        };
        panel.graphics.pick(7);
        for gallery in [false, true] {
            if gallery {
                panel.studio = Some(studio::Studio::new(
                    &SceneGraph::new(),
                    &[],
                    false,
                    panel.graphics,
                ));
            }
            let (surface, rect) = panel.surface(
                StudioUiPalette::IndustrialDark,
                EditorRect::new(0., 0., 800., 600.),
            );
            let mut host = CpuUiSurfaceHost::new(surface, [0; 4]);
            let size = [rect.width as u32, rect.height as u32];
            let frame = host.render(size, |key| raf_core::i18n::t(key, language));
            let regions = &frame.frame.hit_regions;
            let mut previous = Vec::<raf_ui::UiRect>::new();
            let keys = if gallery {
                [
                    "studio.look.1",
                    "studio.look.2",
                    "studio.compare",
                    "studio.restore",
                    "studio.done",
                ]
                .as_slice()
            } else {
                ["starter.graphics", "starter.quality", "starter.apply"].as_slice()
            };
            for &key in keys {
                let hit = regions
                    .iter()
                    .find(|r| r.id == key && r.interactive)
                    .unwrap_or_else(|| panic!("missing {key}"));
                let r = hit.rect;
                assert!(
                    r.x >= 0.
                        && r.y >= 0.
                        && r.width >= 40.
                        && r.height >= 24.
                        && r.x + r.width <= rect.width + 0.5
                        && r.y + r.height <= rect.height + 0.5,
                    "{key} outside panel {r:?}"
                );
                assert!(
                    previous.iter().all(|p| p.x + p.width <= r.x
                        || r.x + r.width <= p.x
                        || p.y + p.height <= r.y
                        || r.y + r.height <= p.y),
                    "overlap at {key}"
                );
                previous.push(r);
            }
        }
    }
}

fn mount_satchel_interface(project: &Project) -> Result<(), String> {
    let sessions = raf_core::session::ProjectSessionRegistry::load_or_legacy(
        &project.path,
        project.project_type,
    );
    let session = sessions.active().ok_or("starter.session")?;
    session
        .ensure_storage(&project.path)
        .map_err(|error| error.to_string())?;
    let path = crate::ui_document_store::document_path(&project.path, &session.ui_document_file)?;
    let mut document = if path.is_file() {
        crate::ui_document_store::load(&path)?
    } else {
        raf_ui::UiDocument::blank("Satchel")
    };
    if document.mounts.is_empty() {
        document.mounts.push(raf_ui::game_ui::UiMount::default());
    }
    if document.root.find("satchel_rail").is_none() {
        let rail = UiNode::new("satchel_rail", UiNodeKind::Panel).with_child(
            UiNode::new("satchel_hint", UiNodeKind::Label).with_text_value("I  satchel"),
        );
        let panel = UiNode::new("satchel_panel", UiNodeKind::Panel)
            .with_child(
                UiNode::new("satchel_title", UiNodeKind::Label).with_text_value("Field satchel"),
            )
            .with_child(UiNode::new("satchel_weight", UiNodeKind::Label).with_text_value("Load"))
            .with_child(UiNode::new("satchel_slot_0", UiNodeKind::Label).with_text_value("01"))
            .with_child(UiNode::new("satchel_slot_1", UiNodeKind::Label).with_text_value("02"))
            .with_child(UiNode::new("satchel_slot_2", UiNodeKind::Label).with_text_value("03"))
            .with_child(UiNode::new("satchel_slot_3", UiNodeKind::Label).with_text_value("04"));
        document.root = document.root.with_child(rail).with_child(panel);
    }
    crate::ui_document_store::save(&path, &document)
}
