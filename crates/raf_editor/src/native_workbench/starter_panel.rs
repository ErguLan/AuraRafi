//! One-shot, non-blocking Game setup anchored to the live scene viewport.
mod graphics;
use super::{
    EditorRect, NativeGameWorkbench, NativeWorkbenchIntent, Project, SceneGraph, SessionId,
};
use crate::native_editor_runtime::NativeEditorRuntime;
use raf_core::project::starter::{Starter, CAMERAS, JUMPS, STYLES};
use raf_render::api_graphic_basic::ui_surface::{StudioUiPalette, UiSurface};
use raf_ui::{
    UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon, UiIconId, UiIconSize, UiJustify,
    UiLayout, UiNode, UiNodeKind, UiOverflow, UiScrollAxis, UiSpacing, UiStyle, UiTextStyle,
};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Main,
    Graphics,
    Quality,
    Settings,
    Camera,
    Style,
    Jump,
}
pub(super) struct Panel {
    pub(super) session: SessionId,
    draft: Starter,
    graphics: graphics::Selection,
    page: Page,
    failed: bool,
}
impl NativeGameWorkbench {
    pub(crate) fn mount_starter(&mut self, show: bool, side: bool) {
        self.starter = show.then(|| Panel {
            session: self.active_session_id(),
            graphics: graphics::Selection::default(),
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
            "back" if matches!(panel.page, Page::Settings | Page::Graphics | Page::Quality) => {
                panel.page = Page::Main
            }
            "back" => panel.page = Page::Settings,
            "close" => d.confirm = true,
            "cancel" => d.confirm = false,
            "skip" => self.starter = None,
            "player" => d.player = !d.player,
            "proximity" => d.proximity = !d.proximity,
            "physics_props" => d.physics_props = !d.physics_props,
            "ai_npc" => d.ai_npc = !d.ai_npc,
            "movement" => d.movement = !d.movement,
            "respawn" => d.respawn = !d.respawn,
            "graphics" => panel.page = Page::Graphics,
            "quality" if panel.graphics.selected() => panel.page = Page::Quality,
            "options" => panel.page = Page::Settings,
            "camera" => panel.page = Page::Camera,
            "style" => panel.page = Page::Style,
            "jump" => panel.page = Page::Jump,
            "apply"
                if !d.player
                    && !d.proximity
                    && !d.physics_props
                    && !d.ai_npc
                    && !panel.graphics.selected() =>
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
                if panel.graphics.pick(panel.page, index) {
                    panel.page = Page::Main;
                } else {
                    match panel.page {
                        Page::Camera if index < CAMERAS.len() => d.camera = index,
                        Page::Style if index < STYLES.len() => d.style = index,
                        Page::Jump if index < JUMPS.len() => d.jump = index,
                        _ => return,
                    }
                    panel.page = Page::Settings;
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
        let panel = self.starter.as_mut().filter(|p| p.session == session)?;
        let draft = panel.draft;
        let objects = draft.player || draft.proximity || draft.physics_props || draft.ai_npc;
        let staged = panel
            .graphics
            .resolve(scene.environment())
            .and_then(|look| {
                let mut next = if objects {
                    draft.prepare_scene(scene, project)?
                } else {
                    scene.clone()
                };
                if let Some(settings) = look {
                    next.set_environment(settings);
                }
                Ok(next)
            });
        match staged {
            Ok(next) => {
                runtime.record_scene_change(std::mem::replace(scene, next), scene);
                self.starter = None;
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
                if objects {
                    self.refresh_asset_catalog();
                }
                objects.then_some(draft.proximity)
            }
            Err(error) => {
                tracing::warn!(%error,"Could not apply Game starter");
                panel.failed = true;
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1);
                None
            }
        }
    }
}
const INK: [u8; 4] = [239, 244, 255, 255];
const MUTED: [u8; 4] = [176, 194, 224, 255];
const BLUE: [u8; 4] = [143, 191, 255, 255];
const SURFACE: [u8; 4] = [42, 58, 85, 255];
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
        .with_style(fill(if primary { BLUE } else { SURFACE }, 8.))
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
        let d = self.draft;
        let has_selection =
            d.player || d.proximity || d.physics_props || d.ai_npc || self.graphics.selected();
        let mut kit = raf_ui::components::UiComponents::for_palette(palette);
        kit.tokens.surface_alt = SURFACE;
        kit.tokens.text = INK;
        kit.tokens.text_muted = MUTED;
        kit.tokens.accent = BLUE;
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
                    352. + if d.player { 38. } else { 0. }
                        + if self.graphics.selected() { 38. } else { 0. },
                ),
                Page::Graphics => ("starter.graphics", 434.),
                Page::Quality => ("starter.quality", 266.),
                Page::Settings => ("starter.options", 288.),
                Page::Jump => ("starter.leap", 326.),
                Page::Style => ("starter.pace", 212.),
                Page::Camera => ("starter.cam", 288.),
            }
        };
        let desired = base + if self.failed { 24. } else { 0. };
        let height = desired.min((canvas.height - 2. * margin).max(1.));
        let scroll = height < desired || (self.page == Page::Graphics && available_width < 269.);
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
            border: [77, 103, 145, 255],
            border_width: 1.,
            ..fill([23, 35, 55, 251], 15.)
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
                    root = self
                        .graphics
                        .rows(root, &kit, w)
                        .with_child(toggle(w, "player", d.player, true));
                    if d.player {
                        root = root.with_child(
                            button("options", "starter.options", w, 32.)
                                .with_child(label(
                                    "starter.customize",
                                    "starter.options",
                                    w - 52.,
                                    UiTextStyle::button(BLUE),
                                ))
                                .with_child(
                                    UiNode::new("starter.next", UiNodeKind::Label)
                                        .with_layout(UiLayout::fixed(16., 16.))
                                        .with_icon(
                                            UiIcon::new(UiIconId::ChevronRight)
                                                .with_size(UiIconSize::Small)
                                                .with_tint(BLUE),
                                        ),
                                ),
                        );
                    }
                    root = root
                        .with_child(toggle(w, "proximity", d.proximity, true))
                        .with_child(toggle(w, "physics_props", d.physics_props, true))
                        .with_child(toggle(w, "ai_npc", d.ai_npc, true))
                        .with_child(action(
                            w,
                            "apply",
                            if has_selection {
                                "starter.apply"
                            } else {
                                "starter.empty"
                            },
                            true,
                        ));
                }
                Page::Graphics | Page::Quality => {
                    root = self.graphics.menu(root, self.page, w);
                }
                Page::Settings => {
                    root = root
                        .with_child(toggle(w, "movement", d.movement, false))
                        .with_child(toggle(w, "respawn", d.respawn, false));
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
            page: Page::Graphics,
            failed: false,
        };
        for (page, count) in [(Page::Graphics, 14), (Page::Quality, 4), (Page::Main, 0)] {
            panel.page = page;
            let (surface, rect) = panel.surface(
                StudioUiPalette::IndustrialDark,
                EditorRect::new(0., 0., 800., 600.),
            );
            let mut host = CpuUiSurfaceHost::new(surface, [0; 4]);
            let size = [rect.width as u32, rect.height as u32];
            let frame = host.render(size, |key| raf_core::i18n::t(key, language));
            let regions = &frame.frame.hit_regions;
            let mut previous = Vec::<raf_ui::UiRect>::new();
            let keys = if page == Page::Main {
                vec![
                    "starter.graphics".to_owned(),
                    "starter.quality".to_owned(),
                    "starter.apply".to_owned(),
                ]
            } else {
                (0..count)
                    .map(|index| format!("starter.pick.{index}"))
                    .collect()
            };
            for key in keys {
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
            assert!(panel.graphics.pick(Page::Graphics, 7));
        }
    }
}
