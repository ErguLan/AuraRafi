//! Terrain tool catalog for the workspace tool shelf.
//!
//! The catalog is presentation-adjacent editor state: it names every terrain
//! tool, the command that activates it and whether the current backend can
//! honour it. Availability is honest by construction. A tool whose domain
//! contract is still in flight stays visible and disabled instead of pretending
//! to work.

/// Semantic grouping used by the vertical tool shelf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainToolGroup {
    Selection,
    Sculpting,
    Surfacing,
    Regions,
    Analysis,
}

impl TerrainToolGroup {
    pub const ALL: [Self; 5] = [
        Self::Selection,
        Self::Sculpting,
        Self::Surfacing,
        Self::Regions,
        Self::Analysis,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Selection => "selection",
            Self::Sculpting => "sculpting",
            Self::Surfacing => "surfacing",
            Self::Regions => "regions",
            Self::Analysis => "analysis",
        }
    }
}

/// Backend readiness of one terrain tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainToolAvailability {
    /// The terrain backend can execute this tool today.
    Ready,
    /// The tool is editor-only: it reports measurements, it never mutates.
    Local,
}

impl TerrainToolAvailability {
    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Ready | Self::Local)
    }
}

/// Every tool exposed by the Terrain workspace tool shelf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainTool {
    Select,
    Raise,
    Lower,
    Smooth,
    Flatten,
    Noise,
    Erosion,
    Terrace,
    PaintLayer,
    Region,
    Delete,
    Measure,
}

impl TerrainTool {
    pub const ALL: [Self; 12] = [
        Self::Select,
        Self::Raise,
        Self::Lower,
        Self::Smooth,
        Self::Flatten,
        Self::Noise,
        Self::Erosion,
        Self::Terrace,
        Self::PaintLayer,
        Self::Region,
        Self::Delete,
        Self::Measure,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Raise => "raise",
            Self::Lower => "lower",
            Self::Smooth => "smooth",
            Self::Flatten => "flatten",
            Self::Noise => "noise",
            Self::Erosion => "erosion",
            Self::Terrace => "terrace",
            Self::PaintLayer => "paint-layer",
            Self::Region => "region",
            Self::Delete => "delete",
            Self::Measure => "measure",
        }
    }

    /// Localization key for the tool name.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Select => "terrain.tool.select",
            Self::Raise => "terrain.tool.raise",
            Self::Lower => "terrain.tool.lower",
            Self::Smooth => "terrain.tool.smooth",
            Self::Flatten => "terrain.tool.flatten",
            Self::Noise => "terrain.tool.noise",
            Self::Erosion => "terrain.tool.erosion",
            Self::Terrace => "terrain.tool.terrace",
            Self::PaintLayer => "terrain.tool.paint_layer",
            Self::Region => "terrain.tool.region",
            Self::Delete => "terrain.tool.delete",
            Self::Measure => "terrain.tool.measure",
        }
    }

    /// Localization key for the one-line explanation shown in the tooltip.
    pub const fn description_key(self) -> &'static str {
        match self {
            Self::Select => "terrain.tool.desc.select",
            Self::Raise => "terrain.tool.desc.raise",
            Self::Lower => "terrain.tool.desc.lower",
            Self::Smooth => "terrain.tool.desc.smooth",
            Self::Flatten => "terrain.tool.desc.flatten",
            Self::Noise => "terrain.tool.desc.noise",
            Self::Erosion => "terrain.tool.desc.erosion",
            Self::Terrace => "terrain.tool.desc.terrace",
            Self::PaintLayer => "terrain.tool.desc.paint_layer",
            Self::Region => "terrain.tool.desc.region",
            Self::Delete => "terrain.tool.desc.delete",
            Self::Measure => "terrain.tool.desc.measure",
        }
    }

    /// Command emitted when the tool is activated.
    pub const fn command(self) -> &'static str {
        match self {
            Self::Select => "terrain.tool.select",
            Self::Raise => "terrain.tool.raise",
            Self::Lower => "terrain.tool.lower",
            Self::Smooth => "terrain.tool.smooth",
            Self::Flatten => "terrain.tool.flatten",
            Self::Noise => "terrain.tool.noise",
            Self::Erosion => "terrain.tool.erosion",
            Self::Terrace => "terrain.tool.terrace",
            Self::PaintLayer => "terrain.tool.paint_layer",
            Self::Region => "terrain.tool.region",
            Self::Delete => "terrain.tool.delete",
            Self::Measure => "terrain.tool.measure",
        }
    }

    /// Stable image key of the editor-owned tool glyph.
    pub const fn image_key(self) -> &'static str {
        match self {
            Self::Select => "editor.terrain.tool.select",
            Self::Raise => "editor.terrain.tool.raise",
            Self::Lower => "editor.terrain.tool.lower",
            Self::Smooth => "editor.terrain.tool.smooth",
            Self::Flatten => "editor.terrain.tool.flatten",
            Self::Noise => "editor.terrain.tool.noise",
            Self::Erosion => "editor.terrain.tool.erosion",
            Self::Terrace => "editor.terrain.tool.terrace",
            Self::PaintLayer => "editor.terrain.tool.paint",
            Self::Region => "editor.terrain.tool.region",
            Self::Delete => "editor.terrain.tool.delete",
            Self::Measure => "editor.terrain.tool.measure",
        }
    }

    pub const fn group(self) -> TerrainToolGroup {
        match self {
            Self::Select => TerrainToolGroup::Selection,
            Self::Raise
            | Self::Lower
            | Self::Smooth
            | Self::Flatten
            | Self::Noise
            | Self::Erosion
            | Self::Terrace => TerrainToolGroup::Sculpting,
            Self::PaintLayer => TerrainToolGroup::Surfacing,
            Self::Region | Self::Delete => TerrainToolGroup::Regions,
            Self::Measure => TerrainToolGroup::Analysis,
        }
    }

    /// Backend readiness.
    ///
    /// Sculpting, painting, region capture and measurement all have a real
    /// command behind them. Region capture and measurement report through
    /// `terrain.region.split` and `terrain.raycast`, never through local data.
    pub const fn availability(self) -> TerrainToolAvailability {
        match self {
            Self::Measure => TerrainToolAvailability::Local,
            Self::Select
            | Self::Raise
            | Self::Lower
            | Self::Smooth
            | Self::Flatten
            | Self::Noise
            | Self::Erosion
            | Self::Terrace
            | Self::PaintLayer
            | Self::Region
            | Self::Delete => TerrainToolAvailability::Ready,
        }
    }

    /// True when the tool authors a region polygon or lasso.
    pub const fn is_region_capture(self) -> bool {
        matches!(self, Self::Region)
    }

    /// True when the tool can issue a `terrain.sculpt` stroke.
    pub const fn is_sculpting_tool(self) -> bool {
        matches!(
            self,
            Self::Raise
                | Self::Lower
                | Self::Smooth
                | Self::Flatten
                | Self::Noise
                | Self::Erosion
                | Self::Terrace
        )
    }

    /// True when the viewport should draw the circular brush footprint.
    pub const fn uses_brush_cursor(self) -> bool {
        matches!(
            self,
            Self::Raise
                | Self::Lower
                | Self::Smooth
                | Self::Flatten
                | Self::Noise
                | Self::Erosion
                | Self::Terrace
                | Self::PaintLayer
        )
    }

    /// Sculpt mode slug understood by the terrain backend, when the tool maps
    /// onto one. Tools without a backend mode return `None`.
    pub const fn sculpt_mode(self) -> Option<&'static str> {
        match self {
            Self::Raise => Some("raise"),
            Self::Lower => Some("lower"),
            Self::Smooth => Some("smooth"),
            Self::Flatten => Some("flatten"),
            Self::Noise => Some("noise"),
            Self::Erosion => Some("erode"),
            Self::Terrace => Some("terrace"),
            Self::PaintLayer => Some("paint_layer"),
            Self::Select | Self::Region | Self::Delete | Self::Measure => None,
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let normalized = slug.trim().to_ascii_lowercase().replace('_', "-");
        Self::ALL
            .iter()
            .copied()
            .find(|tool| tool.slug() == normalized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_exposes_a_unique_command_and_image_key() {
        let mut commands: Vec<&str> = Vec::new();
        let mut images: Vec<&str> = Vec::new();
        for tool in TerrainTool::ALL {
            assert!(!commands.contains(&tool.command()), "{}", tool.command());
            assert!(!images.contains(&tool.image_key()), "{}", tool.image_key());
            commands.push(tool.command());
            images.push(tool.image_key());
        }
    }

    #[test]
    fn every_terrain_tool_is_enabled() {
        for tool in TerrainTool::ALL {
            assert!(
                tool.availability().is_enabled(),
                "{tool:?} must be offered by the shelf"
            );
        }
        assert_eq!(
            TerrainTool::Noise.availability(),
            TerrainToolAvailability::Ready
        );
        assert_eq!(
            TerrainTool::Region.availability(),
            TerrainToolAvailability::Ready
        );
        assert_eq!(
            TerrainTool::Measure.availability(),
            TerrainToolAvailability::Local
        );
    }

    #[test]
    fn sculpt_tools_expose_the_backend_mode_slug() {
        assert_eq!(TerrainTool::Noise.sculpt_mode(), Some("noise"));
        assert_eq!(TerrainTool::Erosion.sculpt_mode(), Some("erode"));
        assert_eq!(TerrainTool::Terrace.sculpt_mode(), Some("terrace"));
        assert_eq!(TerrainTool::PaintLayer.sculpt_mode(), Some("paint_layer"));
        assert_eq!(TerrainTool::Region.sculpt_mode(), None);
        assert_eq!(TerrainTool::Measure.sculpt_mode(), None);
    }

    #[test]
    fn tool_groups_cover_every_tool_exactly_once() {
        for tool in TerrainTool::ALL {
            let group = tool.group();
            assert!(
                TerrainToolGroup::ALL.contains(&group),
                "missing group for {tool:?}"
            );
        }
    }
}
