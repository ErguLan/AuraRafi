//! Quick Start uses the same validated environment patches as Lighting and CLI.
use super::*;
use raf_core::environment::{environment_presets, EnvironmentPreset, EnvironmentSettings};

pub(super) const QUALITY: [&str; 4] = [
    "starter.light",
    "starter.balanced",
    "starter.high",
    "starter.ultra",
];
pub(super) const LOOKS: [&str; 22] = [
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
    "tropical",
    "sunset_city",
    "rainy_night",
    "fantasy",
    "desert",
    "winter",
    "dark_industrial",
];

pub(super) fn preset(index: usize) -> Option<&'static EnvironmentPreset> {
    let id = *LOOKS.get(index.checked_sub(1)?)?;
    environment_presets().iter().find(|look| look.id == id)
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    pub(super) look: usize,
    pub(super) quality: usize,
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

    pub(super) fn pick(&mut self, index: usize) -> bool {
        if index != 0 && preset(index).is_none() {
            return false;
        }
        self.look = index;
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
        let diffuse = matches!(
            style,
            "realistic"
                | "urban"
                | "commercial_interior"
                | "architecture"
                | "natural"
                | "cinematic"
                | "winter"
                | "dark_industrial"
                | "sunset_city"
                | "tropical"
        );
        let atmosphere = matches!(
            style,
            "golden_hour"
                | "horror"
                | "cinematic"
                | "natural"
                | "fantasy"
                | "rainy_night"
                | "dark_industrial"
                | "sunset_city"
                | "winter"
        ) || fog_look;
        patch.insert(
            "planar_reflections".into(),
            (ultra
                && matches!(
                    style,
                    "commercial_interior" | "architecture" | "neon_night" | "rainy_night"
                ))
            .into(),
        );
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
}

#[test]
fn starter_graphics_presets_are_atomic_and_budgeted() {
    let env = EnvironmentSettings::default();
    let mut choice = Selection::default();
    assert!(choice.resolve(&env).unwrap().is_none());
    for look in 1..=LOOKS.len() {
        assert!(choice.pick(look));
        for quality in 0..QUALITY.len() {
            choice.quality = quality;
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
    assert!(!choice.pick(usize::MAX));
    assert!(choice.pick(0));
    assert!(choice.resolve(&env).unwrap().is_none());
}
