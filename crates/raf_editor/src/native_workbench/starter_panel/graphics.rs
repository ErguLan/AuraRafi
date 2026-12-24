//! Quick Start uses the same validated environment patches as Lighting and CLI.
use super::*;
use raf_core::environment::{environment_presets, EnvironmentPreset, EnvironmentSettings};

const QUALITY: [&str; 4] = [
    "starter.light",
    "starter.balanced",
    "starter.high",
    "starter.ultra",
];
const LOOKS: [&str; 15] = [
    "vivid",
    "playful",
    "natural",
    "cinematic",
    "realistic",
    "urban",
    "commercial_interior",
    "architecture",
    "golden_hour",
    "neon_night",
    "horror",
    "stylized",
    "neutral_studio",
    "smoke_bomb",
    "dense_fog",
];

fn preset(index: usize) -> Option<&'static EnvironmentPreset> {
    let id = *LOOKS.get(index.checked_sub(1)?)?;
    environment_presets().iter().find(|look| look.id == id)
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    look: usize,
    quality: usize,
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            look: 0,
            quality: 1,
        }
    }
}

impl Selection {
    pub(super) fn selected(self) -> bool {
        self.look != 0
    }

    pub(super) fn pick(&mut self, page: Page, index: usize) -> bool {
        match page {
            Page::Graphics if index == 0 || preset(index).is_some() => self.look = index,
            Page::Quality if self.selected() && index < QUALITY.len() => self.quality = index,
            _ => return false,
        }
        true
    }

    pub(super) fn resolve(
        self,
        current: &EnvironmentSettings,
    ) -> Result<Option<EnvironmentSettings>, String> {
        if !self.selected() {
            return Ok(None);
        }
        let mut patch = preset(self.look).ok_or("starter.graphics")?.patch.clone();
        let resolution = [256, 512, 1024, 1024][self.quality];
        patch.insert("shadows.resolution".into(), resolution.into());
        patch.insert("near_cascade".into(), (self.quality >= 2).into());
        patch.insert(
            "auto_exposure".into(),
            (self.quality == 3
                && matches!(
                    LOOKS[self.look - 1],
                    "realistic" | "architecture" | "commercial_interior" | "cinematic"
                ))
            .into(),
        );
        patch.insert("temporal".into(), (self.quality == 3).into());
        let style = LOOKS[self.look - 1];
        let ultra = self.quality == 3;
        let fog_look = matches!(style, "smoke_bomb" | "dense_fog");
        let diffuse = matches!(style, "realistic" | "urban" | "commercial_interior"
            | "architecture" | "natural" | "cinematic");
        let atmosphere = matches!(style, "golden_hour" | "horror" | "cinematic" | "natural")
            || fog_look;
        patch.insert("ssao".into(), (ultra && (diffuse || atmosphere)).into());
        patch.insert("screen_gi".into(), (ultra && diffuse).into());
        // Fog looks keep their signature effect from Balanced upward while
        // Light stays within the affordable budget. Preset bloom follows the
        // same quality-zero rule below.
        patch.insert(
            "volumetric_fog".into(),
            ((ultra && atmosphere) || (fog_look && self.quality >= 1)).into(),
        );
        if self.quality == 0 {
            patch.insert("sky.cloud_cover".into(), 0.into());
            patch.insert("bloom".into(), 0.into());
            patch.insert("edge_filter".into(), false.into());
            patch.insert("shadows.soft_filter".into(), false.into());
        }
        current.patched(&patch).map(Some)
    }

    pub(super) fn rows(
        self,
        root: UiNode,
        kit: &raf_ui::components::UiComponents,
        w: f32,
    ) -> UiNode {
        let choice = |key: &str, value: &str| {
            kit.choice_row(
                key,
                key,
                value,
                w,
                raf_ui::UiAction::Command { name: key.into() },
            )
        };
        let root = root.with_child(choice(
            "starter.graphics",
            preset(self.look).map_or("starter.unchanged", |look| look.name_key.as_str()),
        ));
        if self.selected() {
            root.with_child(choice("starter.quality", QUALITY[self.quality]))
        } else {
            root
        }
    }

    pub(super) fn menu(self, mut root: UiNode, page: Page, w: f32) -> UiNode {
        root = root.with_child(action(w, "back", "starter.cancel", false));
        if page == Page::Quality {
            for (i, key) in QUALITY.iter().enumerate() {
                root = root.with_child(
                    action(w, &format!("pick.{i}"), key, self.quality == i)
                        .with_tooltip_key(format!("{key}_hint")),
                );
            }
            return root;
        }
        // Keep the full catalog visible in the normal viewport. Narrow
        // canvases retain a single scrollable column with full-width targets.
        let columns = if w >= 245. { 2 } else { 1 };
        let item_width = if columns == 2 { (w - 6.) * 0.5 } else { w };
        for start in (0..=LOOKS.len()).step_by(columns) {
            let mut line = UiNode::new(format!("starter.graphics.row.{start}"), UiNodeKind::Panel)
                .with_layout(row(w, 42.));
            for i in start..(start + columns).min(LOOKS.len() + 1) {
                if i == 0 {
                    line = line.with_child(action(
                        item_width,
                        "pick.0",
                        "starter.unchanged",
                        !self.selected(),
                    ));
                    continue;
                }
                let Some(look) = preset(i) else { continue };
                let key = format!("pick.{i}");
                let selected = self.look == i;
                let ink = if selected { [15, 33, 60, 255] } else { INK };
                let mut strip = UiNode::new(format!("starter.{key}.palette"), UiNodeKind::Panel)
                    .with_layout(row(item_width - 12., 8.));
                let env = &look.settings;
                for (n, [r, g, b]) in [env.sky.top_color, env.sky.horizon_color, env.sun.color]
                    .into_iter()
                    .enumerate()
                {
                    strip = strip.with_child(
                        UiNode::new(format!("starter.{key}.swatch.{n}"), UiNodeKind::Panel)
                            .with_layout(UiLayout::fixed(((item_width - 16.) / 3.).max(1.), 8.))
                            .with_style(fill([r, g, b, 255], 2.)),
                    );
                }
                let tile = button(&key, &look.name_key, item_width, 42.)
                    .with_layout(UiLayout {
                        flow: UiFlow::Column,
                        align_items: UiAlign::Center,
                        justify_content: UiJustify::Center,
                        gap: 3.,
                        ..UiLayout::fixed(item_width, 42.)
                    })
                    .with_tooltip_key(look.description_key.clone())
                    .with_style(fill(if selected { BLUE } else { SURFACE }, 8.))
                    .with_child(strip)
                    .with_child(
                        label(
                            &format!("starter.{key}.label"),
                            &look.name_key,
                            item_width - 8.,
                            UiTextStyle::label(ink),
                        )
                        .with_text_overflow(raf_ui::UiTextOverflow::Ellipsis),
                    );
                line = line.with_child(tile);
            }
            root = root.with_child(line);
        }
        root
    }
}

#[test]
fn starter_graphics_presets_are_atomic_and_budgeted() {
    let env = EnvironmentSettings::default();
    let mut choice = Selection::default();
    assert!(choice.resolve(&env).unwrap().is_none());
    for look in 1..=LOOKS.len() {
        assert!(choice.pick(Page::Graphics, look));
        for quality in 0..QUALITY.len() {
            assert!(choice.pick(Page::Quality, quality));
            let settings = choice.resolve(&env).unwrap().unwrap();
            settings.validate().unwrap();
            assert_eq!(settings.temporal, quality == 3);
            assert_eq!(settings.near_cascade, quality >= 2);
            assert_eq!(
                settings.sky.top_color,
                preset(look).unwrap().settings.sky.top_color
            );
            let style = LOOKS[look - 1];
            if matches!(style, "smoke_bomb" | "dense_fog") {
                assert_eq!(settings.volumetric_fog, quality >= 1, "{style}");
                if quality > 0 {
                    assert!(settings.bloom > 0.);
                }
            }
            if quality == 0 {
                assert!(!settings.edge_filter && settings.bloom == 0.);
                assert!(!settings.volumetric_fog);
            }
        }
    }
    assert!(!choice.pick(Page::Graphics, usize::MAX));
    assert!(choice.pick(Page::Graphics, 0));
    assert!(choice.resolve(&env).unwrap().is_none());
}
