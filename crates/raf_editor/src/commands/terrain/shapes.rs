use super::*;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ShapeInput {
    pub(super) mode: &'static str,
    pub(super) points: Vec<[f32; 2]>,
    pub(super) closed: bool,
}

impl ShapeInput {
    pub(super) fn json(&self) -> Value {
        json!({
            "mode": self.mode,
            "points": self.points.len(),
            "closed": self.closed,
        })
    }
}

fn parse_shape_points_value(value: &Value, label: &str) -> Result<Vec<[f32; 2]>, String> {
    let array = value
        .as_array()
        .ok_or_else(|| format!("{label} must be an array of [x, z] points."))?;
    let mut points = Vec::with_capacity(array.len());
    for (index, point) in array.iter().enumerate() {
        let pair = if let Some(pair) = point.as_array().filter(|pair| pair.len() == 2) {
            let x = pair[0]
                .as_f64()
                .ok_or_else(|| format!("{label}[{index}].x must be a number."))? as f32;
            let z = pair[1]
                .as_f64()
                .ok_or_else(|| format!("{label}[{index}].z must be a number."))? as f32;
            [x, z]
        } else if let Some(object) = point.as_object() {
            let x = object
                .get("x")
                .and_then(Value::as_f64)
                .ok_or_else(|| format!("{label}[{index}].x must be a number."))? as f32;
            let z = object
                .get("z")
                .and_then(Value::as_f64)
                .ok_or_else(|| format!("{label}[{index}].z must be a number."))? as f32;
            [x, z]
        } else {
            return Err(format!("{label}[{index}] must be [x, z]."));
        };
        if !pair[0].is_finite() || !pair[1].is_finite() {
            return Err(format!("{label}[{index}] must be finite."));
        }
        points.push(pair);
    }
    Ok(points)
}

fn parse_shape_text(text: &str, label: &str) -> Result<Vec<[f32; 2]>, String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| format!("{label} must be a JSON array of [x, z] points: {error}"))?;
    parse_shape_points_value(&value, label)
}

fn parse_shape_container(value: &Value, label: &str) -> Result<Option<Vec<[f32; 2]>>, String> {
    if value.is_null() || value.is_boolean() || value.is_number() {
        return Ok(None);
    }
    if let Some(text) = value.as_str() {
        let trimmed = text.trim();
        if trimmed.starts_with('[') {
            return parse_shape_text(trimmed, label).map(Some);
        }
        if trimmed.starts_with('{') {
            let parsed: Value = serde_json::from_str(trimmed)
                .map_err(|error| format!("{label} must be valid JSON: {error}"))?;
            if let Some(object) = parsed.as_object() {
                if let Some(points) = object.get("points") {
                    return parse_shape_points_value(points, label).map(Some);
                }
            }
            return Ok(None);
        }
        return Ok(None);
    }
    if value.is_array() {
        return parse_shape_points_value(value, label).map(Some);
    }
    if let Some(object) = value.as_object() {
        if let Some(points) = object.get("points") {
            return parse_shape_points_value(points, label).map(Some);
        }
    }
    Ok(None)
}

fn raw_shape_points(
    command: &ParsedCommand,
    name: &str,
    allow_plain_string: bool,
) -> Result<Option<Vec<[f32; 2]>>, String> {
    if let Some(value) = command.structured_arg(name) {
        if let Some(points) = parse_shape_container(value, name)? {
            return Ok(Some(points));
        }
        if !allow_plain_string && value.is_string() {
            let text = value.as_str().unwrap_or_default().trim();
            if !text.is_empty() {
                return Err(format!(
                    "{name} must be an array of [x, z] points or a JSON array string."
                ));
            }
        }
    }
    if let Some(text) = command.arg(name) {
        let trimmed = text.trim();
        if trimmed.starts_with('[') {
            return parse_shape_text(trimmed, name).map(Some);
        }
        if trimmed.starts_with('{') {
            if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                if let Some(points) = parse_shape_container(&parsed, name)? {
                    return Ok(Some(points));
                }
            }
        }
        if !allow_plain_string && !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("true") && !trimmed.eq_ignore_ascii_case("false") {
            return Err(format!(
                "{name} must be an array of [x, z] points or a JSON array string."
            ));
        }
    }
    Ok(None)
}

pub(super) fn detect_polygon_shape(command: &ParsedCommand) -> Result<Option<ShapeInput>, String> {
    for (name, mode) in [("polygon", "polygon"), ("lasso", "lasso")] {
        if let Some(points) = raw_shape_points(command, name, false)? {
            let closed = bool_arg(command, &["closed"])?.unwrap_or(true);
            return Ok(Some(ShapeInput {
                mode,
                points,
                closed,
            }));
        }
    }
    Ok(None)
}

pub(super) fn detect_path_shape(command: &ParsedCommand) -> Result<Option<ShapeInput>, String> {
    for name in ["stroke_path", "polyline", "line", "path"] {
        let allow_plain_string = name == "path";
        if let Some(points) = raw_shape_points(command, name, allow_plain_string)? {
            let closed = bool_arg(command, &["closed"])?.unwrap_or(false);
            return Ok(Some(ShapeInput {
                mode: "path",
                points,
                closed,
            }));
        }
    }
    Ok(None)
}

pub(super) fn validate_polygon_points(points: &[[f32; 2]], label: &str) -> Result<(), String> {
    if points.len() < 3 {
        return Err(format!(
            "{label} needs at least 3 finite points; received {}.",
            points.len()
        ));
    }
    let mut area = 0.0f64;
    for (index, point) in points.iter().enumerate() {
        if !point[0].is_finite() || !point[1].is_finite() {
            return Err(format!("{label} point {index} must be finite."));
        }
        let next = points[(index + 1) % points.len()];
        area += (point[0] as f64 * next[1] as f64) - (next[0] as f64 * point[1] as f64);
    }
    if area.abs() * 0.5 <= 1.0e-4 {
        return Err(format!("{label} has zero area."));
    }
    Ok(())
}

pub(super) fn path_dab_points(
    points: &[[f32; 2]],
    closed: bool,
    spacing: f32,
) -> Vec<[f32; 2]> {
    if points.is_empty() {
        return Vec::new();
    }
    if points.len() == 1 {
        return vec![points[0]];
    }
    let spacing = if spacing.is_finite() && spacing > 0.0 {
        spacing.max(0.001)
    } else {
        0.25
    };
    let segment_count = if closed {
        points.len()
    } else {
        points.len() - 1
    };
    let mut dabs: Vec<[f32; 2]> = Vec::new();
    for index in 0..segment_count {
        let a = points[index];
        let b = points[(index + 1) % points.len()];
        let dx = b[0] - a[0];
        let dz = b[1] - a[1];
        let length = (dx * dx + dz * dz).sqrt();
        if !length.is_finite() || length <= 1.0e-6 {
            continue;
        }
        let steps = ((length / spacing).ceil() as usize).max(1);
        for step in 0..steps {
            let t = step as f32 / steps as f32;
            let point = [a[0] + dx * t, a[1] + dz * t];
            if dabs
                .last()
                .is_none_or(|last| (last[0] - point[0]).abs() > 1.0e-5 || (last[1] - point[1]).abs() > 1.0e-5)
            {
                dabs.push(point);
            }
        }
    }
    if closed {
        if dabs.is_empty() {
            dabs.push(points[0]);
        }
    } else if let Some(last) = points.last().copied() {
        if dabs
            .last()
            .is_none_or(|current| (current[0] - last[0]).abs() > 1.0e-5 || (current[1] - last[1]).abs() > 1.0e-5)
        {
            dabs.push(last);
        }
    }
    dabs
}

pub(super) fn polygon_dab_points(
    points: &[[f32; 2]],
    spacing: f32,
) -> Vec<[f32; 2]> {
    if points.len() < 3 {
        return Vec::new();
    }
    let spacing = if spacing.is_finite() && spacing > 0.0 {
        spacing.max(0.05)
    } else {
        1.0
    };
    let bounds = TerrainRegionShape::bounds_for_points(points);
    let mut dabs = Vec::new();
    let mut z = bounds.min_z;
    while z <= bounds.max_z + 1.0e-4 {
        let mut x = bounds.min_x;
        while x <= bounds.max_x + 1.0e-4 {
            if raf_core::terrain::point_in_polygon(points, x, z) {
                dabs.push([x, z]);
            }
            x += spacing;
        }
        z += spacing;
    }
    if dabs.is_empty() {
        let count = points.len() as f32;
        let centroid = [
            points.iter().map(|point| point[0]).sum::<f32>() / count,
            points.iter().map(|point| point[1]).sum::<f32>() / count,
        ];
        if raf_core::terrain::point_in_polygon(points, centroid[0], centroid[1]) {
            dabs.push(centroid);
        }
    }
    dabs
}

pub(super) fn clip_polygon_bounds(
    points: &[[f32; 2]],
    clip: TerrainRegionBounds,
    label: &str,
) -> Result<TerrainRegionBounds, String> {
    validate_polygon_points(points, label)?;
    let polygon_bounds = TerrainRegionShape::bounds_for_points(points);
    intersect_bounds(polygon_bounds, clip).ok_or_else(|| {
        format!("{label} does not overlap the editable terrain region bounds.")
    })
}
