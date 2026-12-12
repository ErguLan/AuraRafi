//! Terrain workspace sections presented by the bottom dock panel.

/// Sections of the Terrain panel. Each section owns one authoring concern so
/// the panel never shows a single flat form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainPanelSection {
    Asset,
    Sculpt,
    Paint,
    Region,
    Debug,
}

impl TerrainPanelSection {
    pub const ALL: [Self; 5] = [
        Self::Asset,
        Self::Sculpt,
        Self::Paint,
        Self::Region,
        Self::Debug,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Asset => "asset",
            Self::Sculpt => "sculpt",
            Self::Paint => "paint",
            Self::Region => "region",
            Self::Debug => "debug",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Asset => "terrain.section.asset",
            Self::Sculpt => "terrain.section.sculpt",
            Self::Paint => "terrain.section.paint",
            Self::Region => "terrain.section.region",
            Self::Debug => "terrain.section.debug",
        }
    }

    pub const fn command(self) -> &'static str {
        match self {
            Self::Asset => "terrain.panel.section.asset",
            Self::Sculpt => "terrain.panel.section.sculpt",
            Self::Paint => "terrain.panel.section.paint",
            Self::Region => "terrain.panel.section.region",
            Self::Debug => "terrain.panel.section.debug",
        }
    }

    /// True when the section edits the height field.
    pub const fn is_sculpting(self) -> bool {
        matches!(self, Self::Sculpt | Self::Paint)
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let normalized = slug.trim().to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|section| section.slug() == normalized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_are_unique_and_parseable() {
        for section in TerrainPanelSection::ALL {
            assert_eq!(
                TerrainPanelSection::from_slug(section.slug()),
                Some(section)
            );
        }
    }
}
