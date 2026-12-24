//! UV chart packing, rasterization, seam dilation and PNG-agnostic page
//! buffers.
//!
//! A node that has a usable, non-overlapping UV0 layout keeps that layout as a
//! single chart. Nodes without UVs (editable meshes) or with overlapping UV
//! islands fall back to one planar chart per triangle. Charts are shelf-packed
//! inside a per-node block with [`TEXEL_PADDING`] texels of gutter, and blocks
//! are shelf-packed into fixed-size atlas pages. This guarantees deterministic
//! placement and no node-rect overlap.

use glam::{Vec2, Vec3};

use super::bvh::Bvh;
use super::sampling::{cosine_hemisphere, hammersley};
use super::scene_soup::{evaluate_direct_light, SceneSoup, SoupTriangle};
use super::{
    BakeBudgets, BakeControl, BakeError, BakePhase, BakeSettings, TEXEL_PADDING,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartMode {
    /// Use the node's UV0 layout normalized into the chart rectangle.
    Uv,
    /// Use a per-triangle dominant-axis planar projection.
    Triangle { triangle: usize },
}

#[derive(Debug, Clone, Copy)]
pub struct Chart {
    pub mode: ChartMode,
    /// Inner content rectangle `[x, y, width, height]` in page pixels.
    pub rect: [u32; 4],
    pub uv_origin: Vec2,
    pub uv_size: Vec2,
}

#[derive(Debug, Clone)]
pub struct NodePlacement {
    pub node: usize,
    pub page: u32,
    /// Node block rectangle `[x, y, width, height]`, including chart gutters.
    pub rect: [u32; 4],
    pub charts: Vec<Chart>,
}

#[derive(Debug, Clone)]
pub struct AtlasPlan {
    pub page_size: u32,
    pub page_count: u32,
    pub nodes: Vec<NodePlacement>,
    pub covered_texels: u64,
    pub allocated_texels: u64,
}

struct Block {
    node: usize,
    width: u32,
    height: u32,
    charts: Vec<Chart>,
}

struct SizedChart {
    chart: Chart,
    width: u32,
    height: u32,
}

pub fn plan_atlas(
    soup: &SceneSoup,
    settings: &BakeSettings,
    budgets: &BakeBudgets,
    control: &BakeControl,
) -> Result<AtlasPlan, BakeError> {
    settings.validate().map_err(BakeError::invalid)?;
    budgets.validate().map_err(BakeError::invalid)?;
    let page = settings.atlas_page_size;
    let mut blocks = Vec::with_capacity(soup.nodes.len());
    for (node_index, node) in soup.nodes.iter().enumerate() {
        control.check()?;
        let start = node.triangle_start;
        let end = start + node.triangle_count;
        let triangles = soup
            .triangles
            .get(start..end)
            .ok_or_else(|| BakeError::invalid("Soup node triangle range is invalid."))?;
        if triangles.is_empty() {
            continue;
        }
        blocks.push(build_node_block(node_index, triangles, start, settings)?);
        control.report(
            BakePhase::Packing,
            node_index as u64 + 1,
            soup.nodes.len() as u64,
        );
    }
    if blocks.is_empty() {
        return Err(BakeError::invalid("No UV charts could be generated."));
    }

    blocks.sort_by(|left, right| {
        right
            .height
            .cmp(&left.height)
            .then_with(|| right.width.cmp(&left.width))
            .then_with(|| left.node.cmp(&right.node))
    });

    let mut placements: Vec<NodePlacement> = Vec::with_capacity(blocks.len());
    let mut page_index = 0u32;
    let mut cursor_x = 0u32;
    let mut cursor_y = 0u32;
    let mut row_height = 0u32;
    let mut covered_texels = 0u64;
    for block in blocks {
        if block.width == 0 || block.height == 0 || block.width > page || block.height > page {
            return Err(BakeError::budget(format!(
                "Node chart block {}x{} does not fit a {page}x{page} page. Increase atlas_page_size or lower texels_per_meter.",
                block.width, block.height
            )));
        }
        if cursor_x + block.width > page {
            cursor_x = 0;
            cursor_y = cursor_y.saturating_add(row_height);
            row_height = 0;
        }
        if cursor_y + block.height > page {
            page_index = page_index.saturating_add(1);
            cursor_x = 0;
            cursor_y = 0;
            row_height = 0;
        }
        if page_index >= budgets.max_pages {
            return Err(BakeError::budget(format!(
                "Atlas needs more than {} pages at {page}x{page}.",
                budgets.max_pages
            )));
        }
        let mut charts = block.charts;
        for chart in &mut charts {
            chart.rect[0] += cursor_x;
            chart.rect[1] += cursor_y;
            covered_texels = covered_texels.saturating_add(chart_pixels(chart));
        }
        placements.push(NodePlacement {
            node: block.node,
            page: page_index,
            rect: [cursor_x, cursor_y, block.width, block.height],
            charts,
        });
        cursor_x = cursor_x.saturating_add(block.width);
        row_height = row_height.max(block.height);
    }
    let page_count = page_index + 1;
    let allocated_texels = u64::from(page_count)
        .saturating_mul(u64::from(page))
        .saturating_mul(u64::from(page));
    Ok(AtlasPlan {
        page_size: page,
        page_count,
        nodes: placements,
        covered_texels,
        allocated_texels,
    })
}

fn build_node_block(
    node: usize,
    triangles: &[SoupTriangle],
    triangle_start: usize,
    settings: &BakeSettings,
) -> Result<Block, BakeError> {
    let page = settings.atlas_page_size;
    let max_content = page.saturating_sub(TEXEL_PADDING * 2).max(1);
    let (uv_min, uv_max, uv_area_valid) = uv_bounds(triangles);
    let overlap = uv_layout_overlaps(triangles);
    let single_chart = uv_area_valid && !overlap;
    let area_3d: f32 = triangles.iter().map(triangle_area).sum();
    let density = settings.texels_per_meter;

    let mut sized = Vec::new();
    if single_chart {
        let uv_size = uv_max - uv_min;
        let target_pixels = (area_3d * density * density).max(1.0);
        let uv_area = (uv_size.x * uv_size.y).max(1.0e-9);
        let scale = (target_pixels / uv_area).sqrt();
        if !scale.is_finite() || scale <= 0.0 {
            return Err(BakeError::invalid("Node UV chart has a non-finite scale."));
        }
        let width = ((uv_size.x * scale).ceil() as u32).clamp(1, max_content);
        let height = ((uv_size.y * scale).ceil() as u32).clamp(1, max_content);
        sized.push(SizedChart {
            chart: Chart {
                mode: ChartMode::Uv,
                rect: [0, 0, width, height],
                uv_origin: uv_min,
                uv_size,
            },
            width,
            height,
        });
    } else {
        for (local_index, triangle) in triangles.iter().enumerate() {
            let area = triangle_area(triangle);
            let side = ((area.sqrt() * density).ceil() as u32)
                .max(2)
                .clamp(2, max_content);
            sized.push(SizedChart {
                chart: Chart {
                    mode: ChartMode::Triangle {
                        triangle: triangle_start + local_index,
                    },
                    rect: [0, 0, side, side],
                    uv_origin: Vec2::ZERO,
                    uv_size: Vec2::ONE,
                },
                width: side,
                height: side,
            });
        }
    }

    // Shelf-pack charts inside the node block. Sorting by height then original
    // chart index keeps adjacent triangles together and placement stable.
    let mut order: Vec<usize> = (0..sized.len()).collect();
    order.sort_by(|left, right| {
        sized[*right]
            .height
            .cmp(&sized[*left].height)
            .then_with(|| left.cmp(right))
    });
    let mut cursor_x = 0u32;
    let mut cursor_y = 0u32;
    let mut row_height = 0u32;
    let mut block_width = 0u32;
    for index in order {
        let chart = &mut sized[index];
        let allocated_width = chart.width + TEXEL_PADDING * 2;
        let allocated_height = chart.height + TEXEL_PADDING * 2;
        if allocated_width > page {
            return Err(BakeError::budget(format!(
                "A chart is {allocated_width} texels wide; the page is {page}."
            )));
        }
        if cursor_x + allocated_width > page {
            cursor_x = 0;
            cursor_y = cursor_y.saturating_add(row_height);
            row_height = 0;
        }
        if cursor_y + allocated_height > page {
            return Err(BakeError::budget(format!(
                "Node chart block exceeds a {page}x{page} page."
            )));
        }
        chart.chart.rect = [
            cursor_x + TEXEL_PADDING,
            cursor_y + TEXEL_PADDING,
            chart.width,
            chart.height,
        ];
        cursor_x = cursor_x.saturating_add(allocated_width);
        row_height = row_height.max(allocated_height);
        block_width = block_width.max(cursor_x);
    }
    let block_height = cursor_y.saturating_add(row_height);
    Ok(Block {
        node,
        width: block_width,
        height: block_height,
        charts: sized.into_iter().map(|entry| entry.chart).collect(),
    })
}

fn chart_pixels(chart: &Chart) -> u64 {
    u64::from(chart.rect[2]).saturating_mul(u64::from(chart.rect[3]))
}

fn uv_bounds(triangles: &[SoupTriangle]) -> (Vec2, Vec2, bool) {
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for triangle in triangles {
        let area = (Vec2::from(triangle.uvs[1]) - Vec2::from(triangle.uvs[0]))
            .perp_dot(Vec2::from(triangle.uvs[2]) - Vec2::from(triangle.uvs[0]))
            .abs()
            * 0.5;
        if !area.is_finite() || area <= 1.0e-10 {
            return (min, max, false);
        }
        for uv in triangle.uvs {
            let uv = Vec2::from(uv);
            if !uv.is_finite() {
                return (min, max, false);
            }
            min = min.min(uv);
            max = max.max(uv);
        }
    }
    (min, max, (max - min).min_element() > 1.0e-6)
}

fn triangle_area(triangle: &SoupTriangle) -> f32 {
    (triangle.positions[1] - triangle.positions[0])
        .cross(triangle.positions[2] - triangle.positions[0])
        .length()
        * 0.5
}

fn uv_layout_overlaps(triangles: &[SoupTriangle]) -> bool {
    let mut boxes: Vec<([f32; 2], [f32; 2], usize)> = Vec::with_capacity(triangles.len());
    for (index, triangle) in triangles.iter().enumerate() {
        let mut min = [f32::INFINITY; 2];
        let mut max = [f32::NEG_INFINITY; 2];
        for uv in triangle.uvs {
            for axis in 0..2 {
                min[axis] = min[axis].min(uv[axis]);
                max[axis] = max[axis].max(uv[axis]);
            }
        }
        boxes.push((min, max, index));
    }
    boxes.sort_by(|left, right| {
        left.0[0]
            .total_cmp(&right.0[0])
            .then_with(|| left.0[1].total_cmp(&right.0[1]))
            .then_with(|| left.2.cmp(&right.2))
    });
    let mut active: Vec<usize> = Vec::new();
    let mut comparisons = 0usize;
    for position in 0..boxes.len() {
        let (min, max, index) = boxes[position];
        active.retain(|candidate| boxes[*candidate].1[0] >= min[0] - 1.0e-6);
        for candidate in &active {
            let (other_min, other_max, other_index) = boxes[*candidate];
            if min[0] > other_max[0] + 1.0e-6
                || other_min[0] > max[0] + 1.0e-6
                || min[1] > other_max[1] + 1.0e-6
                || other_min[1] > max[1] + 1.0e-6
            {
                continue;
            }
            comparisons += 1;
            if comparisons > 200_000 {
                // Conservatively fall back to per-triangle charts instead of
                // spending an unbounded amount of time on pathological UVs.
                return true;
            }
            if triangles_overlap(&triangles[index], &triangles[other_index]) {
                return true;
            }
        }
        active.push(position);
    }
    false
}

fn triangles_overlap(left: &SoupTriangle, right: &SoupTriangle) -> bool {
    let left_uv = left.uvs.map(Vec2::from);
    let right_uv = right.uvs.map(Vec2::from);
    for point in left_uv {
        if point_in_triangle(point, right_uv) {
            return true;
        }
    }
    for point in right_uv {
        if point_in_triangle(point, left_uv) {
            return true;
        }
    }
    let left_centroid = (left_uv[0] + left_uv[1] + left_uv[2]) / 3.0;
    let right_centroid = (right_uv[0] + right_uv[1] + right_uv[2]) / 3.0;
    if point_in_triangle(left_centroid, right_uv)
        || point_in_triangle(right_centroid, left_uv)
    {
        return true;
    }
    for left_edge in 0..3 {
        for right_edge in 0..3 {
            if segments_cross(
                left_uv[left_edge],
                left_uv[(left_edge + 1) % 3],
                right_uv[right_edge],
                right_uv[(right_edge + 1) % 3],
            ) {
                return true;
            }
        }
    }
    false
}

fn point_in_triangle(point: Vec2, triangle: [Vec2; 3]) -> bool {
    let area = (triangle[1] - triangle[0]).perp_dot(triangle[2] - triangle[0]);
    if area.abs() <= 1.0e-9 {
        return false;
    }
    let w0 = (triangle[2] - triangle[1]).perp_dot(point - triangle[1]) / area;
    let w1 = (triangle[0] - triangle[2]).perp_dot(point - triangle[2]) / area;
    let w2 = (triangle[1] - triangle[0]).perp_dot(point - triangle[0]) / area;
    w0 > 1.0e-5 && w1 > 1.0e-5 && w2 > 1.0e-5
}

fn segments_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let ab_c = (b - a).perp_dot(c - a);
    let ab_d = (b - a).perp_dot(d - a);
    let cd_a = (d - c).perp_dot(a - c);
    let cd_b = (d - c).perp_dot(b - c);
    ((ab_c > 1.0e-6 && ab_d < -1.0e-6) || (ab_c < -1.0e-6 && ab_d > 1.0e-6))
        && ((cd_a > 1.0e-6 && cd_b < -1.0e-6) || (cd_a < -1.0e-6 && cd_b > 1.0e-6))
}

#[derive(Debug, Clone)]
pub struct PageBuffers {
    pub width: u32,
    pub height: u32,
    pub radiance: Vec<[f32; 3]>,
    pub visibility: Vec<f32>,
    pub covered: Vec<bool>,
}

impl PageBuffers {
    fn new(width: u32, height: u32) -> Result<Self, BakeError> {
        let count = u64::from(width)
            .checked_mul(u64::from(height))
            .ok_or_else(|| BakeError::budget("Atlas page size overflows the texel counter."))?;
        let count = usize::try_from(count)
            .map_err(|_| BakeError::budget("Atlas page does not fit this platform."))?;
        Ok(Self {
            width,
            height,
            radiance: vec![[0.0; 3]; count],
            visibility: vec![0.0; count],
            covered: vec![false; count],
        })
    }

    pub fn radiance_rgba8(&self, range: f32) -> Vec<u8> {
        let mut output = Vec::with_capacity(self.radiance.len() * 4);
        for color in &self.radiance {
            output.extend_from_slice(&super::encode::encode_rgbm8(*color, range));
        }
        output
    }

    pub fn visibility_bytes(&self, settings: &BakeSettings) -> Vec<u8> {
        match settings.visibility.encoding {
            super::VisibilityEncoding::R8 => self
                .visibility
                .iter()
                .map(|value| quantize_visibility(*value))
                .collect(),
            super::VisibilityEncoding::Rgba8 => {
                let mut output = Vec::with_capacity(self.visibility.len() * 4);
                let channel = settings.visibility.channel.index();
                for value in &self.visibility {
                    let mut pixel = [0u8; 4];
                    pixel[3] = 255;
                    pixel[channel] = quantize_visibility(*value);
                    if channel != 0 {
                        // Keep RGB-only inspection meaningful without turning
                        // alpha into a second visibility copy.
                        pixel[0] = pixel[0].max(1);
                    }
                    output.extend_from_slice(&pixel);
                }
                output
            }
        }
    }
}

fn quantize_visibility(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub fn rasterize(
    soup: &SceneSoup,
    plan: &AtlasPlan,
    settings: &BakeSettings,
    bvh: &Bvh,
    budgets: &BakeBudgets,
    control: &BakeControl,
) -> Result<Vec<PageBuffers>, BakeError> {
    if plan.allocated_texels > budgets.max_texels {
        return Err(BakeError::budget(format!(
            "Atlas allocates {} texels; the limit is {}.",
            plan.allocated_texels, budgets.max_texels
        )));
    }
    let page_pixels = u64::from(plan.page_size)
        .saturating_mul(u64::from(plan.page_size));
    let estimated_memory = page_pixels
        .saturating_mul(u64::from(plan.page_count))
        .saturating_mul(32);
    if estimated_memory > budgets.max_memory_bytes {
        return Err(BakeError::budget(format!(
            "Atlas raster buffers need about {estimated_memory} bytes; the limit is {}.",
            budgets.max_memory_bytes
        )));
    }
    let estimated_rays = plan
        .covered_texels
        .saturating_mul(u64::from(settings.sky_rays) + 2 * u64::from(settings.bounce_rays));
    if estimated_rays > budgets.max_rays {
        return Err(BakeError::budget(format!(
            "Sky and indirect lighting would trace {estimated_rays} rays; the limit is {}.",
            budgets.max_rays
        )));
    }

    let mut pages = Vec::with_capacity(plan.page_count as usize);
    for _ in 0..plan.page_count {
        pages.push(PageBuffers::new(plan.page_size, plan.page_size)?);
    }
    let total_nodes = plan.nodes.len().max(1) as u64;
    for (index, placement) in plan.nodes.iter().enumerate() {
        control.check()?;
        let page = pages
            .get_mut(placement.page as usize)
            .ok_or_else(|| BakeError::invalid("Atlas placement references a missing page."))?;
        for chart in &placement.charts {
            control.check()?;
            match chart.mode {
                ChartMode::Uv => {
                    let node = soup
                        .nodes
                        .get(placement.node)
                        .ok_or_else(|| BakeError::invalid("Atlas node index is invalid."))?;
                    let start = node.triangle_start;
                    let end = start + node.triangle_count;
                    let triangles = soup
                        .triangles
                        .get(start..end)
                        .ok_or_else(|| BakeError::invalid("Atlas triangle range is invalid."))?;
                    for triangle in triangles {
                        rasterize_triangle(
                            page, chart, Some(triangle), triangle, soup, settings, bvh, control,
                        )?;
                    }
                }
                ChartMode::Triangle { triangle } => {
                    let triangle = soup.triangles.get(triangle).ok_or_else(|| {
                        BakeError::invalid("Atlas chart references a missing triangle.")
                    })?;
                    rasterize_triangle(
                        page, chart, None, triangle, soup, settings, bvh, control,
                    )?;
                }
            }
        }
        control.report(BakePhase::Rasterizing, index as u64 + 1, total_nodes);
    }

    for page in &mut pages {
        control.check()?;
        dilate_seams(page, settings.seam_dilation);
    }
    Ok(pages)
}

#[allow(clippy::too_many_arguments)]
fn rasterize_triangle(
    page: &mut PageBuffers,
    chart: &Chart,
    uv_source: Option<&SoupTriangle>,
    triangle: &SoupTriangle,
    soup: &SceneSoup,
    settings: &BakeSettings,
    bvh: &Bvh,
    control: &BakeControl,
) -> Result<(), BakeError> {
    let local_uvs = match (chart.mode, uv_source) {
        (ChartMode::Uv, Some(source)) => {
            let mut uvs = [Vec2::ZERO; 3];
            for (slot, uv) in source.uvs.iter().enumerate() {
                let normalized = (Vec2::from(*uv) - chart.uv_origin) / chart.uv_size;
                uvs[slot] = normalized;
            }
            uvs
        }
        _ => projected_uvs(triangle),
    };
    let to_pixel = |uv: Vec2| {
        Vec2::new(
            chart.rect[0] as f32 + uv.x * chart.rect[2] as f32,
            chart.rect[1] as f32 + (1.0 - uv.y) * chart.rect[3] as f32,
        )
    };
    let p0 = to_pixel(local_uvs[0]);
    let p1 = to_pixel(local_uvs[1]);
    let p2 = to_pixel(local_uvs[2]);
    let area = (p1 - p0).perp_dot(p2 - p0);
    if !area.is_finite() || area.abs() <= 1.0e-6 {
        return Ok(());
    }
    let min_x = p0.min(p1).min(p2).x.floor().max(chart.rect[0] as f32) as i64;
    let max_x = (p0.max(p1).max(p2).x.ceil().min((chart.rect[0] + chart.rect[2]) as f32))
        as i64;
    let min_y = p0.min(p1).min(p2).y.floor().max(chart.rect[1] as f32) as i64;
    let max_y = (p0.max(p1).max(p2).y.ceil().min((chart.rect[1] + chart.rect[3]) as f32))
        as i64;
    if max_x <= min_x || max_y <= min_y {
        return Ok(());
    }
    let face = (triangle.positions[1] - triangle.positions[0])
        .cross(triangle.positions[2] - triangle.positions[0])
        .normalize_or(Vec3::Y);
    let mut pixels_since_check = 0u32;
    for y in min_y..max_y {
        for x in min_x..max_x {
            pixels_since_check += 1;
            if pixels_since_check >= 4096 {
                pixels_since_check = 0;
                control.check()?;
            }
            let sample = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let w0 = (p2 - p1).perp_dot(sample - p1) / area;
            let w1 = (p0 - p2).perp_dot(sample - p2) / area;
            let w2 = (p1 - p0).perp_dot(sample - p0) / area;
            if w0 < -1.0e-4 || w1 < -1.0e-4 || w2 < -1.0e-4 {
                continue;
            }
            let sum = w0 + w1 + w2;
            if sum.abs() <= 1.0e-9 {
                continue;
            }
            let weights = [w0 / sum, w1 / sum, w2 / sum];
            let index = y as usize * page.width as usize + x as usize;
            if page.covered[index] {
                continue;
            }
            let position = triangle.positions[0] * weights[0]
                + triangle.positions[1] * weights[1]
                + triangle.positions[2] * weights[2];
            let normal = (triangle.normals[0] * weights[0]
                + triangle.normals[1] * weights[1]
                + triangle.normals[2] * weights[2])
                .normalize_or(face);
            let visibility = if settings.sky_rays == 0 {
                1.0
            } else {
                let mut visible = 0.0f32;
                let origin = position + normal * 1.0e-3;
                for ray in 0..settings.sky_rays {
                    let direction = cosine_hemisphere(
                        hammersley(ray, settings.sky_rays),
                        normal,
                    );
                    if !bvh.occluded(origin, direction, f32::MAX) {
                        visible += 1.0;
                    }
                }
                visible / settings.sky_rays as f32
            };
            let mut irradiance = evaluate_direct_light(&soup.lights, position, normal);
            if settings.bounce_rays > 0 {
                let bounce = super::indirect::diffuse(soup, bvh, position, normal, settings.bounce_rays);
                irradiance = (Vec3::from_array(irradiance) + bounce).to_array();
            }
            let radiance = [
                triangle.material.albedo[0] * irradiance[0] + triangle.material.emissive[0],
                triangle.material.albedo[1] * irradiance[1] + triangle.material.emissive[1],
                triangle.material.albedo[2] * irradiance[2] + triangle.material.emissive[2],
            ];
            page.radiance[index] = radiance;
            page.visibility[index] = visibility;
            page.covered[index] = true;
        }
    }
    Ok(())
}

fn projected_uvs(triangle: &SoupTriangle) -> [Vec2; 3] {
    let normal = (triangle.positions[1] - triangle.positions[0])
        .cross(triangle.positions[2] - triangle.positions[0])
        .abs();
    let axis = if normal.x >= normal.y && normal.x >= normal.z {
        0
    } else if normal.y >= normal.z {
        1
    } else {
        2
    };
    let project = |position: Vec3| match axis {
        0 => Vec2::new(position.z, position.y),
        1 => Vec2::new(position.x, position.z),
        _ => Vec2::new(position.x, position.y),
    };
    let points = triangle.positions.map(project);
    let min = points[0].min(points[1]).min(points[2]);
    let max = points[0].max(points[1]).max(points[2]);
    let size = (max - min).max(Vec2::splat(1.0e-9));
    points.map(|point| (point - min) / size)
}

pub fn dilate_seams(page: &mut PageBuffers, passes: u32) {
    if passes == 0 || page.width < 3 || page.height < 3 {
        return;
    }
    let mut updates: Vec<(usize, [f32; 3], f32)> = Vec::new();
    for _ in 0..passes {
        updates.clear();
        for y in 1..page.height - 1 {
            for x in 1..page.width - 1 {
                let index = y as usize * page.width as usize + x as usize;
                if page.covered[index] {
                    continue;
                }
                let mut color = [0.0f32; 3];
                let mut visibility = 0.0f32;
                let mut count = 0u32;
                for offset_y in -1i32..=1 {
                    for offset_x in -1i32..=1 {
                        if offset_x == 0 && offset_y == 0 {
                            continue;
                        }
                        let neighbour_x = (x as i32 + offset_x) as u32;
                        let neighbour_y = (y as i32 + offset_y) as u32;
                        let neighbour =
                            neighbour_y as usize * page.width as usize + neighbour_x as usize;
                        if !page.covered[neighbour] {
                            continue;
                        }
                        color[0] += page.radiance[neighbour][0];
                        color[1] += page.radiance[neighbour][1];
                        color[2] += page.radiance[neighbour][2];
                        visibility += page.visibility[neighbour];
                        count += 1;
                    }
                }
                if count > 0 {
                    let inverse = 1.0 / count as f32;
                    updates.push((
                        index,
                        [
                            color[0] * inverse,
                            color[1] * inverse,
                            color[2] * inverse,
                        ],
                        visibility * inverse,
                    ));
                }
            }
        }
        if updates.is_empty() {
            break;
        }
        for (index, color, visibility) in &updates {
            page.radiance[*index] = *color;
            page.visibility[*index] = *visibility;
            page.covered[*index] = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::scene_soup::{
        MaterialSample, SceneSoup, SoupNode, SoupTriangle,
    };
    use crate::lighting::BakeBudgets;
    use uuid::Uuid;

    fn triangle(node: u32, offset: f32) -> SoupTriangle {
        SoupTriangle {
            positions: [
                Vec3::new(offset, 0.0, 0.0),
                Vec3::new(offset + 1.0, 0.0, 0.0),
                Vec3::new(offset, 1.0, 0.0),
            ],
            normals: [Vec3::Z; 3],
            uvs: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            material: MaterialSample::default(),
            node,
        }
    }

    fn soup_with_nodes(count: usize) -> SceneSoup {
        let mut soup = SceneSoup::default();
        for node_index in 0..count {
            let start = soup.triangles.len();
            soup.triangles.push(triangle(node_index as u32, node_index as f32 * 2.0));
            soup.nodes.push(SoupNode {
                uuid: Uuid::from_u128(node_index as u128 + 1),
                name: format!("Node {node_index}"),
                mesh_hash: "0".repeat(32),
                material_hash: "0".repeat(32),
                triangle_start: start,
                triangle_count: 1,
                min: Vec3::ZERO,
                max: Vec3::ONE,
            });
        }
        soup
    }

    #[test]
    fn charts_respect_padding_bounds_and_do_not_overlap() {
        let soup = soup_with_nodes(4);
        let mut settings = BakeSettings::default();
        settings.atlas_page_size = 128;
        settings.texels_per_meter = 16.0;
        let budgets = BakeBudgets::default();
        let control = BakeControl::new();
        let plan = plan_atlas(&soup, &settings, &budgets, &control).unwrap();
        assert!(plan.page_count >= 1);
        for placement in &plan.nodes {
            let [x, y, width, height] = placement.rect;
            assert!(x + width <= settings.atlas_page_size);
            assert!(y + height <= settings.atlas_page_size);
            for chart in &placement.charts {
                let [chart_x, chart_y, chart_width, chart_height] = chart.rect;
                assert!(chart_x >= x + TEXEL_PADDING);
                assert!(chart_y >= y + TEXEL_PADDING);
                assert!(chart_x + chart_width + TEXEL_PADDING <= x + width);
                assert!(chart_y + chart_height + TEXEL_PADDING <= y + height);
            }
        }
        for left in 0..plan.nodes.len() {
            for right in left + 1..plan.nodes.len() {
                if plan.nodes[left].page != plan.nodes[right].page {
                    continue;
                }
                let a = plan.nodes[left].rect;
                let b = plan.nodes[right].rect;
                let separated = a[0] + a[2] <= b[0]
                    || b[0] + b[2] <= a[0]
                    || a[1] + a[3] <= b[1]
                    || b[1] + b[3] <= a[1];
                assert!(separated, "node rects overlap: {a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn overlapping_triangle_uvs_fall_back_to_separate_charts() {
        let mut soup = soup_with_nodes(1);
        // Two identical UV triangles under one node must not be packed as one
        // overlapping chart.
        let second = triangle(0, 2.0);
        soup.triangles.push(second);
        soup.nodes[0].triangle_count = 2;
        let mut settings = BakeSettings::default();
        settings.atlas_page_size = 128;
        let plan = plan_atlas(&soup, &settings, &BakeBudgets::default(), &BakeControl::new())
            .expect("plan");
        assert_eq!(plan.nodes[0].charts.len(), 2);
        assert!(matches!(
            plan.nodes[0].charts[0].mode,
            ChartMode::Triangle { .. }
        ));
    }

    #[test]
    fn page_budget_rejects_an_oversized_atlas() {
        let soup = soup_with_nodes(12);
        let mut settings = BakeSettings::default();
        settings.atlas_page_size = 64;
        settings.texels_per_meter = 64.0;
        let budgets = BakeBudgets {
            max_pages: 1,
            ..BakeBudgets::default()
        };
        let error = plan_atlas(&soup, &settings, &budgets, &BakeControl::new())
            .expect_err("oversized atlas");
        assert_eq!(error.kind, crate::lighting::BakeErrorKind::BudgetExceeded);
    }

    #[test]
    fn dilation_fills_gutters_without_touching_covered_texels() {
        let mut page = PageBuffers::new(8, 8).unwrap();
        let center = 3 * 8 + 3;
        page.radiance[center] = [1.0, 0.5, 0.25];
        page.visibility[center] = 0.5;
        page.covered[center] = true;
        dilate_seams(&mut page, 2);
        assert!(page.covered[center]);
        assert_eq!(page.radiance[center], [1.0, 0.5, 0.25]);
        let neighbour = 3 * 8 + 4;
        assert!(page.covered[neighbour]);
        assert!((page.visibility[neighbour] - 0.5).abs() < 1.0e-6);
    }
}
