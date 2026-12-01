//! Simple Stupid Funnel Algorithm (SSFA) for string pulling a portal corridor.
//!
//! Portals must be supplied in travel order with `left` and `right` chosen
//! consistently for that direction. The returned polyline starts at `start`,
//! hugs portal corners and ends at `end`.

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::math::{approx_eq_vec3, cross2, xz};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FunnelOptions {
    pub epsilon: f32,
    pub include_start_end: bool,
}

impl Default for FunnelOptions {
    fn default() -> Self {
        Self {
            epsilon: 1.0e-4,
            include_start_end: true,
        }
    }
}

/// One portal with sides already oriented for the travel direction.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FunnelPortal {
    pub left: Vec3,
    pub right: Vec3,
}

impl FunnelPortal {
    pub fn new(left: Vec3, right: Vec3) -> Self {
        Self { left, right }
    }
}

#[inline]
fn tri_area(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    cross2(b - a, c - a)
}

/// Runs the funnel algorithm over an oriented portal sequence.
pub fn funnel(
    start: Vec3,
    portals: &[FunnelPortal],
    end: Vec3,
    options: FunnelOptions,
) -> Vec<Vec3> {
    let eps = options.epsilon.max(0.0);
    let mut points: Vec<Vec3> = Vec::with_capacity(portals.len() + 2);
    if options.include_start_end {
        points.push(start);
    }

    if portals.is_empty() {
        if options.include_start_end && !approx_eq_vec3(start, end) {
            points.push(end);
        }
        return points;
    }

    let mut apex = start;
    let mut left = start;
    let mut right = start;
    let mut index = 0usize;
    let mut guard = 0usize;
    let max_guard = portals.len() * 4 + 8;

    while index < portals.len() {
        guard += 1;
        if guard > max_guard {
            break;
        }
        let portal = portals[index];
        if approx_eq_vec3(portal.left, portal.right) {
            index += 1;
            continue;
        }
        let left2 = xz(portal.left);
        let right2 = xz(portal.right);
        let apex2 = xz(apex);
        let left_current = xz(left);
        let right_current = xz(right);

        // Tighten the right side.
        if tri_area(apex2, right_current, right2) <= eps {
            if approx_eq_vec3(apex, right) || tri_area(apex2, left_current, right2) > eps {
                right = portal.right;
            } else {
                if options.include_start_end || !points.is_empty() {
                    points.push(left);
                }
                apex = left;
                left = apex;
                right = apex;
                continue;
            }
        }

        // Tighten the left side.
        if tri_area(apex2, left_current, left2) >= -eps {
            if approx_eq_vec3(apex, left) || tri_area(apex2, right_current, left2) < -eps {
                left = portal.left;
            } else {
                if options.include_start_end || !points.is_empty() {
                    points.push(right);
                }
                apex = right;
                left = apex;
                right = apex;
                continue;
            }
        }
        index += 1;
    }

    if options.include_start_end || !points.is_empty() {
        points.push(end);
    }
    // Remove exact repeats created by portal corners lying on the endpoints.
    let mut deduped = Vec::with_capacity(points.len());
    for point in points {
        if deduped
            .last()
            .map(|last| !approx_eq_vec3(*last, point))
            .unwrap_or(true)
        {
            deduped.push(point);
        }
    }
    deduped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_corridor_stays_straight() {
        let portals = vec![
            FunnelPortal::new(Vec3::new(-1.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 1.0)),
            FunnelPortal::new(Vec3::new(-1.0, 0.0, 3.0), Vec3::new(1.0, 0.0, 3.0)),
        ];
        let points = funnel(
            Vec3::new(0.0, 0.0, 0.0),
            &portals,
            Vec3::new(0.0, 0.0, 4.0),
            FunnelOptions::default(),
        );
        assert_eq!(points.len(), 2);
        assert!(approx_eq_vec3(points[0], Vec3::ZERO));
        assert!(approx_eq_vec3(points[1], Vec3::new(0.0, 0.0, 4.0)));
    }

    #[test]
    fn corner_is_pulled_taut() {
        // Dogleg corridor: both portals keep the same left/right sides. A
        // straight start-to-end segment would clip the first portal edge, so
        // the funnel must expose the inner corner.
        let portals = vec![
            FunnelPortal::new(Vec3::new(1.0, 0.0, 2.0), Vec3::new(-1.0, 0.0, 2.0)),
            FunnelPortal::new(Vec3::new(5.0, 0.0, 6.0), Vec3::new(3.0, 0.0, 6.0)),
        ];
        let points = funnel(
            Vec3::new(0.0, 0.0, 0.0),
            &portals,
            Vec3::new(5.0, 0.0, 8.0),
            FunnelOptions::default(),
        );
        assert!(points.len() >= 3, "expected a corner, got {points:?}");
        assert!(
            points
                .iter()
                .any(|point| (point.x - 1.0).abs() < 1.0e-3 && (point.z - 2.0).abs() < 1.0e-3),
            "expected inner corner (1, 2), got {points:?}"
        );
        let length: f32 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
        let direct = Vec3::new(0.0, 0.0, 0.0).distance(Vec3::new(5.0, 0.0, 8.0));
        assert!(length > direct);
        assert!(length < 14.0);
    }

    #[test]
    fn empty_portals_returns_direct_segment() {
        let points = funnel(Vec3::ZERO, &[], Vec3::X, FunnelOptions::default());
        assert_eq!(points, vec![Vec3::ZERO, Vec3::X]);
    }
}
