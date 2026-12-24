//! Overlap detection for retained surfaces.
//!
//! Anchored and absolute surfaces declare an exact extent, so the retained
//! model can report an interface that covers another one without waiting for
//! the renderer. The same report tells a flexible surface how far it has to
//! move up to clear the overlap.

use crate::geometry::UiRect;
use crate::layout::UiPositionMode;
use crate::node::UiNode;

/// A surface that moves up to clear an overlap.
pub const PUSH_ON_OVERLAP: &str = "push-on-overlap";
/// A responsive surface that keeps its position even when it overlaps.
pub const NO_PUSH_ON_OVERLAP: &str = "no-push-on-overlap";
/// A surface that reports an overlap as a runtime warning.
pub const REPORT_OVERLAP: &str = "report-overlap";

/// One overlapping pair of surfaces.
#[derive(Debug, Clone, PartialEq)]
pub struct UiOverlap {
    pub node: String,
    pub other: String,
    /// Overlap width and height in logical pixels.
    pub overlap: [f32; 2],
}

/// One surface that has to move up.
#[derive(Debug, Clone, PartialEq)]
pub struct UiPushUp {
    pub node: String,
    /// Logical pixels the surface moves up.
    pub offset: f32,
}

/// Overlap report for one retained surface.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UiOverlapReport {
    pub overlaps: Vec<UiOverlap>,
    pub pushes: Vec<UiPushUp>,
}

impl UiOverlapReport {
    /// True when a surface that asked for overlap reports is covered.
    pub fn reports(&self, node: &str) -> bool {
        self.overlaps
            .iter()
            .any(|overlap| overlap.node == node || overlap.other == node)
    }
}

/// Declared extent of a node inside its parent.
pub fn declared_rect(node: &UiNode, parent: &UiRect) -> UiRect {
    if let Some(anchor) = node.layout.anchored {
        return anchor.resolve(*parent, &node.layout);
    }
    if let Some(rect) = node.layout.rect {
        if node.layout.position_mode == UiPositionMode::Absolute {
            return UiRect::new(
                parent.x + rect.x,
                parent.y + rect.y,
                rect.width,
                rect.height,
            );
        }
        return rect;
    }
    UiRect::new(
        parent.x,
        parent.y,
        node.layout.basis[0].max(0.),
        node.layout.basis[1].max(0.),
    )
}

/// True when the surface opts into the push-up behavior.
pub fn pushes_on_overlap(node: &UiNode) -> bool {
    if node.classes.iter().any(|class| class == NO_PUSH_ON_OVERLAP) {
        return false;
    }
    node.classes.iter().any(|class| class == PUSH_ON_OVERLAP) || !node.layout.responsive.is_empty()
}

/// True when the surface asks for overlap warnings.
pub fn reports_overlap(node: &UiNode) -> bool {
    node.classes.iter().any(|class| class == REPORT_OVERLAP)
}

fn intersects(a: &UiRect, b: &UiRect) -> Option<[f32; 2]> {
    let width = (a.right().min(b.right()) - a.x.max(b.x)).max(0.);
    let height = (a.bottom().min(b.bottom()) - a.y.max(b.y)).max(0.);
    (width > 0. && height > 0.).then_some([width, height])
}

/// Reports the overlaps of the top level surfaces of a retained root.
pub fn report(root: &UiNode, viewport: [f32; 2]) -> UiOverlapReport {
    let mut report = UiOverlapReport::default();
    let parent = UiRect::new(0., 0., viewport[0], viewport[1]);
    let children: Vec<&UiNode> = root.children.iter().filter(|child| !child.hidden).collect();
    for (index, child) in children.iter().enumerate() {
        let rect = declared_rect(child, &parent);
        if rect.width <= 0. || rect.height <= 0. {
            continue;
        }
        for other in children.iter().take(index) {
            let other_rect = declared_rect(other, &parent);
            if other_rect.width <= 0. || other_rect.height <= 0. {
                continue;
            }
            let Some(overlap) = intersects(&rect, &other_rect) else {
                continue;
            };
            report.overlaps.push(UiOverlap {
                node: child.id.clone(),
                other: other.id.clone(),
                overlap,
            });
            // The surface that opts into the push-up moves up until it clears
            // the other one.
            if pushes_on_overlap(child) && !pushes_on_overlap(other) {
                report.pushes.push(UiPushUp {
                    node: child.id.clone(),
                    offset: overlap[1],
                });
            } else if pushes_on_overlap(other) {
                report.pushes.push(UiPushUp {
                    node: other.id.clone(),
                    offset: overlap[1],
                });
            }
        }
    }
    report
}

/// Moves a surface up by the requested offset.
pub fn push_up(node: &mut UiNode, offset: f32) {
    if offset <= 0. {
        return;
    }
    if let Some(anchor) = node.layout.anchored.as_mut() {
        anchor.offset[1] += offset;
        return;
    }
    if let Some(rect) = node.layout.rect.as_mut() {
        rect.y -= offset;
    }
}
