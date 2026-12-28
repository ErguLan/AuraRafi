//! Graphics Studio keeps the preview controls in place while the body scrolls.
use super::studio::{Studio, Tab};
use super::*;
use raf_core::environment::{environment_property, EnvironmentPropertyKind};
use raf_ui::{
    UiImage, UiImageFit, UiImageSource, UiPointerButton, UiRange, UiTextOverflow, UiToggle,
};

const DARK: [u8; 4] = [29, 30, 34, 255];
const ACTIVE: [u8; 4] = [70, 48, 32, 255];

fn bar(id: &str, w: f32, h: f32) -> UiNode {
    UiNode::new(id, UiNodeKind::Toolbar).with_layout(row(w, h))
}
fn caption(id: &str, key: &str, w: f32) -> UiNode {
    label(id, key, w, UiTextStyle::label(MUTED))
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_tooltip_key(key)
}
fn picture(id: &str, source: String, w: f32, h: f32) -> UiNode {
    UiNode::image(
        id,
        UiImage {
            options: Default::default(),
            source: UiImageSource::new(source),
            fit: UiImageFit::Contain,
            tint: None,
        },
    )
    .with_layout(UiLayout::fixed(w, h))
}
fn control(command: &str, key: &str, active: bool) -> UiNode {
    let event = if command == "studio.compare" {
        UiEventKind::PointerDown(UiPointerButton::Primary)
    } else {
        UiEventKind::Click
    };
    UiNode::new(command, UiNodeKind::Button)
        .focusable()
        .with_accessibility_label_key(key)
        .with_accessibility_selected(active)
        .with_tooltip_key(key)
        .with_event(UiEventBinding::command(event, command.to_owned()))
        .with_style(if active {
            UiStyle {
                border: ACCENT,
                border_width: 1.5,
                ..fill(ACTIVE, 7.)
            }
        } else {
            fill(SURFACE, 7.)
        })
}
fn studio_button(w: f32, command: &str, title_key: &str, active: bool, height: f32) -> UiNode {
    let primary = command == "studio.done";
    let color = if primary {
        DARK
    } else if active {
        ACCENT
    } else {
        INK
    };
    let button = control(command, title_key, active)
        .with_layout(UiLayout {
            justify_content: UiJustify::Center,
            ..row(w, height)
        })
        .with_child(
            label(
                &format!("{command}.label"),
                title_key,
                (w - 8.).max(1.),
                UiTextStyle::button(color),
            )
            .with_text_overflow(UiTextOverflow::Ellipsis),
        );
    if primary {
        button.with_style(fill(ACCENT, 7.))
    } else {
        button
    }
}
fn choices(w: f32, prefix: &str, keys: &[&str], active: usize) -> UiNode {
    let size = ((w + 4.) / keys.len() as f32 - 4.).max(1.);
    bar(prefix, w, 28.).with_children(keys.iter().enumerate().map(|(i, key)| {
        studio_button(size, &format!("{prefix}.{i}"), key, active == i, 28.).with_tooltip_key(
            if prefix == "studio.quality" {
                [
                    "starter.light_hint",
                    "starter.balanced_hint",
                    "starter.high_hint",
                    "starter.ultra_hint",
                ][i]
            } else {
                key
            },
        )
    }))
}

impl Studio {
    pub(super) fn surface(
        &self,
        palette: StudioUiPalette,
        canvas: EditorRect,
    ) -> (UiSurface, EditorRect) {
        let margin = 10f32.min(canvas.width * 0.03).min(canvas.height * 0.03);
        let left = if canvas.width >= 390. { 50. } else { margin };
        let width = (canvas.width - left - margin).clamp(1., 380.);
        let height = (canvas.height - 2. * margin).clamp(1., 576.);
        let rect = EditorRect::new(
            canvas.x + left,
            canvas.y + canvas.height - height - margin,
            width,
            height,
        );
        let w = (width - 20.).max(1.);
        let compact = height < 285.;
        let (tab, id) = match self.tab {
            Tab::Styles => (0, "styles"),
            Tab::Light => (1, "light"),
            Tab::Effects => (2, "effects"),
            Tab::Materials => (3, "materials"),
        };
        let mut heading = bar("studio.heading", w, 26.).with_child(label(
            "studio.title",
            "studio.title",
            if w > 245. { w - 130. } else { w - 30. },
            UiTextStyle::panel_title(INK),
        ));
        if w > 245. {
            let stat = if let Some(ms) = self.gpu {
                bar("studio.meter", 90., 18.)
                    .with_child(caption("studio.gpu", "studio.gpu", 45.))
                    .with_child(
                        UiNode::new("studio.meter.value", UiNodeKind::Label)
                            .with_text_value(format!("{ms:.1}"))
                            .with_layout(UiLayout::fixed(43., 18.))
                            .with_text_style(UiTextStyle::label(INK)),
                    )
            } else {
                caption("studio.live", "studio.live", 90.)
            };
            heading = heading.with_child(stat);
        }
        heading = heading.with_child(
            control("studio.cancel", "starter.close", false)
                .with_layout(UiLayout::fixed(26., 26.))
                .with_icon(
                    UiIcon::new(UiIconId::Close)
                        .with_size(UiIconSize::Small)
                        .with_tint(INK),
                ),
        );
        let tw = if compact { (w - 14.).max(1.) } else { w };
        let mut tabs = bar("studio.tabs", tw, 28.);
        for (i, cmd) in [
            "studio.styles",
            "studio.light",
            "studio.effects",
            "studio.materials",
        ]
        .iter()
        .enumerate()
        {
            tabs = tabs.with_child(studio_button((tw - 12.) / 4., cmd, cmd, tab == i, 28.));
        }
        let quality = choices(
            tw,
            "studio.quality",
            &graphics::QUALITY,
            self.choice.quality,
        );
        let status = if self.conflict {
            "studio.conflict"
        } else if self.compare {
            "studio.before"
        } else if self.limited {
            "studio.limited"
        } else if !self.edits.is_empty() || self.applied_material || self.rig != 0 {
            "studio.custom"
        } else {
            graphics::preset(self.choice.look)
                .map_or("starter.unchanged", |p| p.description_key.as_str())
        };
        let info = label(
            "studio.info",
            status,
            w,
            UiTextStyle::label(if self.limited || self.conflict {
                ACCENT
            } else {
                MUTED
            }),
        )
        .with_tooltip_key(status)
        .with_text_overflow(UiTextOverflow::Ellipsis);
        let mut root = UiNode::new("studio.panel", UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                overflow: UiOverflow::Clip,
                padding: UiSpacing::same(10.),
                gap: 6.,
                ..UiLayout::fixed(width, height)
            })
            .with_style(UiStyle {
                border: [80, 81, 88, 255],
                border_width: 1.,
                ..fill(DARK, 12.)
            });
        let content_w = (w - 14.).max(1.);
        let body_h = if compact { height - 90. } else { height - 182. };
        let mut body = UiNode::scroll_view(format!("studio.scroll.{id}"), UiScrollAxis::Vertical)
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                overflow: UiOverflow::ScrollY,
                gap: 6.,
                padding: UiSpacing {
                    right: 14.,
                    ..UiSpacing::same(0.)
                },
                ..UiLayout::fixed(w, body_h.max(1.))
            });
        root = root.with_child(heading);
        if compact {
            // Keep all commands accessible even when the bottom dock is expanded.
            body = body
                .with_child(tabs)
                .with_child(quality)
                .with_child(info.with_layout(UiLayout::fixed(content_w, 18.)));
        } else {
            root = root.with_child(tabs).with_child(quality).with_child(info);
        }
        body = match self.tab {
            Tab::Styles => self.gallery(body, content_w),
            Tab::Light => self.light_controls(body, content_w),
            Tab::Effects => self.effects(body, content_w),
            Tab::Materials => self.material_controls(body, content_w),
        };
        let b = ((w - 12.) / 3.).max(1.);
        let footer = bar("studio.footer", w, 32.)
            .with_child(
                studio_button(b, "studio.compare", "studio.compare", self.compare, 32.)
                    .with_tooltip_key("studio.hold"),
            )
            .with_child(studio_button(
                b,
                "studio.restore",
                "studio.restore",
                false,
                32.,
            ))
            .with_child(studio_button(b, "studio.done", "studio.done", false, 32.));
        (
            UiSurface::new("studio", palette, root.with_child(body).with_child(footer)),
            rect,
        )
    }

    fn gallery(&self, mut body: UiNode, w: f32) -> UiNode {
        let columns = if w >= 265. { 2 } else { 1 };
        let width = (w + 6.) / columns as f32 - 6.;
        let h = ((width - 10.) * 0.5).min(80.);
        for start in (1..=graphics::LOOKS.len()).step_by(columns) {
            let mut line = bar(&format!("studio.row.{start}"), w, h + 32.);
            for index in start..start + columns {
                let Some(preset) = graphics::preset(index) else {
                    continue;
                };
                let id = format!("studio.look.{index}");
                let active = self.choice.look == index;
                let card = control(&id, &preset.name_key, active)
                    .with_tooltip_key(&preset.description_key)
                    .with_layout(UiLayout {
                        flow: UiFlow::Column,
                        padding: UiSpacing::same(5.),
                        align_items: UiAlign::Center,
                        gap: 4.,
                        ..UiLayout::fixed(width, h + 32.)
                    })
                    .with_child(picture(
                        &format!("{id}.image"),
                        format!("builtin://look/{}", preset.id),
                        width - 10.,
                        h,
                    ))
                    .with_child(
                        label(
                            &format!("{id}.name"),
                            &preset.name_key,
                            width - 12.,
                            UiTextStyle::button(if active { ACCENT } else { INK }),
                        )
                        .with_text_overflow(UiTextOverflow::Ellipsis),
                    );
                line = line.with_child(card);
            }
            body = body.with_child(line);
        }
        body
    }

    fn light_controls(&self, body: UiNode, w: f32) -> UiNode {
        let mut body = body
            .with_child(caption("studio.rig.help", "studio.rig.help", w))
            .with_child(choices(
                w,
                "studio.rig",
                &[
                    "studio.none",
                    "studio.shop",
                    "studio.studio",
                    "studio.street",
                ],
                self.rig,
            ))
            .with_child(studio_button(
                w,
                "studio.keep_time",
                "studio.keep_time",
                self.keep_time,
                28.,
            ));
        if self.rig > 0 {
            body = body.with_child(studio_button(
                w,
                "studio.cast",
                "studio.cast",
                self.cast,
                28.,
            ));
        }
        body = self.properties(
            body,
            w,
            &[
                "sun.enabled",
                "sun.azimuth",
                "sun.elevation",
                "sun.intensity",
                "sun.disk_visible",
                "sun.angular_radius",
                "sun.halo",
                "ambient_intensity",
                "sky.haze",
                "sky.cloud_cover",
                "shadows.enabled",
            ],
        );
        let mut res = bar("studio.resolution", w, 28.);
        for n in [256, 512, 1024] {
            let id = format!("studio.res.{n}");
            res = res.with_child(
                control(
                    &id,
                    "lighting.shadow_resolution",
                    self.env.shadows.resolution == n as f32,
                )
                .with_layout(UiLayout {
                    justify_content: UiJustify::Center,
                    ..row((w - 8.) / 3., 28.)
                })
                .with_child(
                    UiNode::new(format!("{id}.value"), UiNodeKind::Label)
                        .with_text_value(n.to_string())
                        .with_text_style(UiTextStyle::button(INK))
                        .with_layout(UiLayout::fixed(36., 18.)),
                ),
            );
        }
        body = body
            .with_child(caption("studio.res.label", "lighting.shadow_resolution", w))
            .with_child(res);
        self.properties(
            body,
            w,
            &[
                "shadows.distance",
                "shadows.strength",
                "shadows.bias",
                "shadows.soft_filter",
                "near_cascade",
            ],
        )
    }

    fn effects(&self, body: UiNode, w: f32) -> UiNode {
        let body = self.properties(
            body,
            w,
            &[
                "exposure",
                "auto_exposure",
                "filmic",
                "bloom",
                "contrast",
                "saturation",
                "vibrance",
                "warmth",
                "lift",
                "edge_filter",
                "sky_reflections",
                "thin_glass",
            ],
        );
        self.properties(
            body.with_child(caption("studio.cost", "studio.cost", w)),
            w,
            &[
                "temporal",
                "ssao",
                "screen_gi",
                "volumetric_fog",
                "planar_reflections",
                "reflection_height",
            ],
        )
    }

    fn properties(&self, mut body: UiNode, w: f32, paths: &[&str]) -> UiNode {
        for &path in paths {
            if self.keep_time && matches!(path, "sun.azimuth" | "sun.elevation") {
                continue;
            }
            if !self.env.filmic
                && matches!(
                    path,
                    "bloom" | "contrast" | "saturation" | "vibrance" | "warmth" | "lift"
                )
            {
                continue;
            }
            if !self.env.planar_reflections && path == "reflection_height" {
                continue;
            }
            let (Ok(def), Ok(v)) = (environment_property(path), self.env.get_property(path)) else {
                continue;
            };
            let id = format!("studio.env.{path}");
            let control = match def.kind {
                EnvironmentPropertyKind::Bool => bar(&format!("{id}.row"), w, 28.)
                    .with_child(caption(&format!("{id}.label"), def.label, w - 52.))
                    .with_child(
                        UiNode::toggle(&id, UiToggle::new(&id, v.as_bool().unwrap_or(false)))
                            .with_accessibility_label_key(def.label)
                            .focusable()
                            .with_layout(UiLayout::fixed(42., 24.)),
                    ),
                EnvironmentPropertyKind::Number {
                    min,
                    max,
                    display_scale,
                    step,
                } => {
                    let n = v.as_f64().unwrap_or_default() as f32;
                    let (lo, hi) = if path == "reflection_height" {
                        (min.max(-20.).min(n), max.min(20.).max(n))
                    } else {
                        (min, max)
                    };
                    slider(
                        w,
                        &id,
                        def.label,
                        n * display_scale,
                        lo * display_scale,
                        hi * display_scale,
                        step,
                    )
                }
                _ => continue,
            };
            body = body.with_child(control);
        }
        body
    }

    fn material_controls(&self, mut body: UiNode, w: f32) -> UiNode {
        let Some(m) = &self.material else {
            return body.with_child(
                label("studio.empty", "studio.empty", w, UiTextStyle::body(MUTED))
                    .with_layout(UiLayout::fixed(w, 88.)),
            );
        };
        let [r, g, b, _] = m.albedo;
        let [er, eg, eb] = m.emissive.map(|v| v * m.emissive_strength);
        let source = format!(
            "builtin://material/{r:.4}/{g:.4}/{b:.4}/{:.4}/{:.4}/{er:.4}/{eg:.4}/{eb:.4}/{:.4}",
            m.metallic, m.roughness, m.reflectance
        );
        body = body.with_child(picture("studio.material.preview", source, w, 80.));
        let mut looks = bar("studio.material.looks", w, 28.);
        for slug in ["glass", "metal", "matte", "glow"] {
            looks = looks.with_child(studio_button(
                (w - 12.) / 4.,
                &format!("studio.surface.{slug}"),
                &format!("app.material_look_{slug}"),
                self.surface == Some(slug),
                28.,
            ));
        }
        body = body.with_child(looks);
        for (name, n, max) in [
            ("metallic", m.metallic, 1.),
            ("roughness", m.roughness, 1.),
            ("reflectance", m.reflectance, 1.),
            ("emissive_strength", m.emissive_strength, 16.),
        ] {
            body = body.with_child(slider(
                w,
                &format!("studio.factor.{name}"),
                &format!("app.material_{name}"),
                n,
                0.,
                max,
                0.01,
            ));
        }
        body
    }
}
fn slider(w: f32, id: &str, key: &str, n: f32, min: f32, max: f32, step: f32) -> UiNode {
    UiNode::new(format!("{id}.group"), UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            ..UiLayout::fixed(w, 42.)
        })
        .with_child(
            bar(&format!("{id}.row"), w, 18.)
                .with_child(caption(&format!("{id}.label"), key, w - 65.))
                .with_child(
                    UiNode::new(format!("{id}.number"), UiNodeKind::Label)
                        .with_text_value(format!("{n:.2}"))
                        .with_text_style(UiTextStyle::label(INK))
                        .with_layout(UiLayout::fixed(62., 18.)),
                ),
        )
        .with_child(
            UiNode::range(id, UiRange::new(id, n, min, max, step))
                .with_accessibility_label_key(key)
                .focusable()
                .with_layout(UiLayout::fixed(w, 24.)),
        )
}
