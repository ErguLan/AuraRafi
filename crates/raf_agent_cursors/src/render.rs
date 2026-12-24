//! Procedural software renderer for the layered overlay buffer.
//!
//! Pixels are stored as premultiplied BGRA (top-down DIB layout) so the
//! Windows layer can copy the buffer directly with `UpdateLayeredWindow`.
//! All visuals, including the bitmap label font, are generated in code; no
//! image decoder or text font dependency is required.

use crate::scene::{smoothstep, AgentCursor, ClickRing, Rgba, Scene};
use std::time::Instant;

pub struct Frame<'a> {
    pub width: usize,
    pub height: usize,
    pixels: &'a mut [u8],
}

impl<'a> Frame<'a> {
    pub fn new(width: usize, height: usize, pixels: &'a mut [u8]) -> Self {
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    fn width_i32(&self) -> i32 {
        self.width as i32
    }

    fn height_i32(&self) -> i32 {
        self.height as i32
    }

    /// Source-over blend of a straight-alpha color with an extra coverage
    /// multiplier into the premultiplied BGRA destination.
    fn blend(&mut self, x: i32, y: i32, color: Rgba, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width_i32() || y >= self.height_i32() {
            return;
        }
        let coverage = coverage.clamp(0.0, 1.0);
        if coverage <= 0.0 {
            return;
        }
        let sa = (color.a as f32 / 255.0) * coverage;
        if sa <= 0.0 {
            return;
        }
        let index = ((y as usize) * self.width + x as usize) * 4;
        let sr = (color.r as f32 / 255.0) * sa;
        let sg = (color.g as f32 / 255.0) * sa;
        let sb = (color.b as f32 / 255.0) * sa;
        let inv = 1.0 - sa;
        let out_b = sb + (self.pixels[index] as f32 / 255.0) * inv;
        let out_g = sg + (self.pixels[index + 1] as f32 / 255.0) * inv;
        let out_r = sr + (self.pixels[index + 2] as f32 / 255.0) * inv;
        let out_a = sa + (self.pixels[index + 3] as f32 / 255.0) * inv;
        self.pixels[index] = (out_b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        self.pixels[index + 1] = (out_g.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        self.pixels[index + 2] = (out_r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        self.pixels[index + 3] = (out_a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    }
}

const WHITE: Rgba = Rgba {
    r: 248,
    g: 250,
    b: 253,
    a: 255,
};
const OUTLINE_DARK: Rgba = Rgba {
    r: 10,
    g: 12,
    b: 16,
    a: 245,
};
const TEXT_FILL: Rgba = Rgba {
    r: 246,
    g: 249,
    b: 252,
    a: 255,
};
const TEXT_OUTLINE: Rgba = Rgba {
    r: 7,
    g: 9,
    b: 13,
    a: 235,
};
const CHIP_FILL: Rgba = Rgba {
    r: 11,
    g: 14,
    b: 20,
    a: 214,
};

pub fn draw_scene(frame: &mut Frame<'_>, scene: &Scene, now: Instant) {
    frame.clear();
    let width = frame.width as f32;
    let height = frame.height as f32;
    if width <= 1.0 || height <= 1.0 {
        return;
    }
    let scene_time = now
        .saturating_duration_since(scene.started_at())
        .as_secs_f32();

    // Expanding click rings sit behind labels and pointers.
    for cursor in &scene.cursors {
        if let Some(ring) = cursor.ring {
            draw_click_ring(frame, &ring, now, width, height, cursor.color);
        }
    }

    let cursor_px_limit = (width - 30.0).max(0.0);
    let cursor_py_limit = (height - 42.0).max(0.0);

    // Labels are above the pointer whenever there is room; at the default
    // top-left position they move just below the pointer to stay visible.
    for cursor in &scene.cursors {
        let base = cursor.position_at(now);
        let (drift_x, drift_y) = cursor.drift_pixels(now, scene_time);
        let px = (base[0] * width + drift_x).clamp(0.0, cursor_px_limit);
        let py = (base[1] * height + drift_y).clamp(0.0, cursor_py_limit);
        draw_label(frame, cursor, px, py, width, height);
    }

    // Crisp triangular pointers render last so they stay on top of chips.
    for cursor in &scene.cursors {
        let base = cursor.position_at(now);
        let (drift_x, drift_y) = cursor.drift_pixels(now, scene_time);
        let px = (base[0] * width + drift_x).clamp(0.0, cursor_px_limit);
        let py = (base[1] * height + drift_y).clamp(0.0, cursor_py_limit);
        let scale = cursor.pulse_scale(now);
        draw_cursor_triangle(frame, px, py, scale, cursor.color);
    }
}

fn draw_label(
    frame: &mut Frame<'_>,
    cursor: &AgentCursor,
    px: f32,
    py: f32,
    width: f32,
    height: f32,
) {
    const SCALE: usize = 2;
    let label = cursor.label_text();
    let max_text_px = (frame.width as f32 - 24.0).max(12.0) as usize;
    let fitted = fit_label(&label, max_text_px, SCALE);
    let text_w = text_width(&fitted, SCALE) as f32;
    let chip_w = text_w + 16.0;
    let chip_h = 14.0 + 8.0;
    let chip_x = px.min((width - chip_w - 4.0).max(4.0)).max(4.0).round();
    let above_y = py - chip_h - 8.0;
    let chip_y = if above_y >= 4.0 {
        above_y.round()
    } else {
        (py + 32.0)
            .clamp(4.0, (height - chip_h - 4.0).max(4.0))
            .round()
    };

    let border = Rgba {
        r: cursor.color.r,
        g: cursor.color.g,
        b: cursor.color.b,
        a: 238,
    };
    draw_round_rect(
        frame,
        chip_x,
        chip_y,
        chip_x + chip_w,
        chip_y + chip_h,
        6.0,
        border,
    );
    draw_round_rect(
        frame,
        chip_x + 1.25,
        chip_y + 1.25,
        chip_x + chip_w - 1.25,
        chip_y + chip_h - 1.25,
        4.5,
        CHIP_FILL,
    );
    draw_text_outlined(
        frame,
        chip_x as i32 + 8,
        chip_y as i32 + 4,
        &fitted,
        SCALE as i32,
        TEXT_FILL,
        TEXT_OUTLINE,
    );
}

fn fit_label(text: &str, max_text_px: usize, scale: usize) -> String {
    if text_width(text, scale) <= max_text_px {
        return text.to_string();
    }
    let max_cells = (max_text_px / scale).max(1);
    let suffix = "...";
    let suffix_cells = suffix.len() * 6 - 1;
    if max_cells <= suffix_cells {
        let dots = ((max_cells + 1) / 6).max(1);
        return ".".repeat(dots.min(3));
    }
    let mut out = String::new();
    for ch in text.chars() {
        let candidate_cells = (out.chars().count() + 1 + suffix.len()) * 6 - 1;
        if candidate_cells > max_cells {
            break;
        }
        out.push(ch);
    }
    out.push_str(suffix);
    out
}

fn text_width(text: &str, scale: usize) -> usize {
    let count = text.chars().count();
    if count == 0 {
        0
    } else {
        (count * 6 - 1) * scale
    }
}

fn draw_text_outlined(
    frame: &mut Frame<'_>,
    x: i32,
    y: i32,
    text: &str,
    scale: i32,
    fill: Rgba,
    outline: Rgba,
) {
    let mut cells: Vec<(i32, i32)> = Vec::new();
    let mut cursor_x = 0i32;
    for ch in text.chars() {
        let rows = glyph_for(ch);
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..5 {
                if (bits >> (4 - col)) & 1 != 0 {
                    cells.push((x + (cursor_x + col) * scale, y + row as i32 * scale));
                }
            }
        }
        cursor_x += 6;
    }
    for &(cx, cy) in &cells {
        fill_rect(frame, cx - 1, cy - 1, scale + 2, scale + 2, outline);
    }
    for &(cx, cy) in &cells {
        fill_rect(frame, cx, cy, scale, scale, fill);
    }
}

fn fill_rect(frame: &mut Frame<'_>, x: i32, y: i32, w: i32, h: i32, color: Rgba) {
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + w).min(frame.width_i32());
    let y1 = (y + h).min(frame.height_i32());
    for py in y0..y1 {
        for px in x0..x1 {
            frame.blend(px, py, color, 1.0);
        }
    }
}

fn rounded_rect_sdf(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = ((x1 - x0) * 0.5 - radius).max(0.0);
    let hy = ((y1 - y0) * 0.5 - radius).max(0.0);
    let qx = (px - cx).abs() - hx;
    let qy = (py - cy).abs() - hy;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - radius
}

#[allow(clippy::too_many_arguments)]
fn draw_round_rect(
    frame: &mut Frame<'_>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
    color: Rgba,
) {
    let left = x0.floor() as i32;
    let top = y0.floor() as i32;
    let right = x1.ceil() as i32;
    let bottom = y1.ceil() as i32;
    for py in top..=bottom {
        for px in left..=right {
            let sample_x = px as f32 + 0.5;
            let sample_y = py as f32 + 0.5;
            let sdf = rounded_rect_sdf(sample_x, sample_y, x0, y0, x1, y1, radius);
            let coverage = (0.5 - sdf).clamp(0.0, 1.0);
            if coverage > 0.0 {
                frame.blend(px, py, color, coverage);
            }
        }
    }
}

fn draw_click_ring(
    frame: &mut Frame<'_>,
    ring: &ClickRing,
    now: Instant,
    width: f32,
    height: f32,
    color: Rgba,
) {
    let elapsed = now.saturating_duration_since(ring.start);
    if elapsed >= ring.duration {
        return;
    }
    let t = (elapsed.as_secs_f32() / ring.duration.as_secs_f32()).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(2);
    let (start_radius, end_radius, thickness, base_alpha, show_dot) = if ring.strong {
        (5.0, 30.0, 2.4, 1.0, true)
    } else {
        (3.0, 15.0, 1.6, 0.82, false)
    };
    let radius = start_radius + (end_radius - start_radius) * ease;
    let fade = (1.0 - t).powf(1.5) * base_alpha;
    let cx = ring.center[0] * width;
    let cy = ring.center[1] * height;
    draw_ring(frame, cx, cy, radius, thickness + 1.6, WHITE, fade * 0.62);
    let colored = Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: 255,
    };
    draw_ring(frame, cx, cy, radius, thickness, colored, fade);
    if show_dot {
        let dot_radius = 2.6 * (1.0 - t * 0.6);
        draw_disc(frame, cx, cy, dot_radius, colored, fade * 0.88);
        draw_disc(frame, cx, cy, dot_radius * 0.42, WHITE, fade);
    }
}

fn draw_ring(
    frame: &mut Frame<'_>,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    color: Rgba,
    alpha: f32,
) {
    if alpha <= 0.0 || radius <= 0.0 {
        return;
    }
    let half = thickness * 0.5;
    let extent = radius + half + 1.5;
    let x0 = (cx - extent).floor() as i32;
    let y0 = (cy - extent).floor() as i32;
    let x1 = (cx + extent).ceil() as i32;
    let y1 = (cy + extent).ceil() as i32;
    for py in y0..=y1 {
        for px in x0..=x1 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let distance = (dx * dx + dy * dy).sqrt();
            let cov = (half + 0.5 - (distance - radius).abs()).clamp(0.0, 1.0);
            if cov > 0.0 {
                frame.blend(px, py, color, cov * alpha);
            }
        }
    }
}

fn draw_disc(frame: &mut Frame<'_>, cx: f32, cy: f32, radius: f32, color: Rgba, alpha: f32) {
    if alpha <= 0.0 || radius <= 0.0 {
        return;
    }
    let extent = radius + 1.0;
    let x0 = (cx - extent).floor() as i32;
    let y0 = (cy - extent).floor() as i32;
    let x1 = (cx + extent).ceil() as i32;
    let y1 = (cy + extent).ceil() as i32;
    for py in y0..=y1 {
        for px in x0..=x1 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let distance = (dx * dx + dy * dy).sqrt();
            let cov = (radius + 0.5 - distance).clamp(0.0, 1.0);
            if cov > 0.0 {
                frame.blend(px, py, color, cov * alpha);
            }
        }
    }
}

const CURSOR_POINTS: [(f32, f32); 3] = [(0.0, 0.0), (1.4, 28.0), (24.0, 20.5)];

fn triangle_inside_distance(x: f32, y: f32, points: [(f32, f32); 3]) -> f32 {
    let (a, b, c) = (points[0], points[1], points[2]);
    let orientation = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let sign = if orientation >= 0.0 { 1.0 } else { -1.0 };
    let edges = [(a, b), (b, c), (c, a)];
    let mut distance = f32::INFINITY;
    for (v0, v1) in edges {
        let ex = v1.0 - v0.0;
        let ey = v1.1 - v0.1;
        let length = (ex * ex + ey * ey).sqrt().max(0.0001);
        let cross = ex * (y - v0.1) - ey * (x - v0.0);
        distance = distance.min(cross * sign / length);
    }
    distance
}

fn draw_cursor_triangle(frame: &mut Frame<'_>, px: f32, py: f32, scale: f32, color: Rgba) {
    let scale = scale.max(0.5);
    let x0 = (px - 4.0 * scale).floor() as i32;
    let y0 = (py - 4.0 * scale).floor() as i32;
    let x1 = (px + 26.0 * scale).ceil() as i32;
    let y1 = (py + 31.0 * scale).ceil() as i32;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let sample_x = x as f32 + 0.5;
            let sample_y = y as f32 + 0.5;
            let lx = (sample_x - px) / scale;
            let ly = (sample_y - py) / scale;
            if !(-4.0..=27.0).contains(&lx) || !(-4.0..=32.0).contains(&ly) {
                continue;
            }
            let d = triangle_inside_distance(lx, ly, CURSOR_POINTS);
            if d < -3.0 {
                continue;
            }
            let dark = smoothstep(-2.6, -1.6, d);
            let white = smoothstep(-0.6, 0.4, d);
            let fill = smoothstep(2.2, 3.2, d);
            if dark > 0.0 {
                frame.blend(x, y, OUTLINE_DARK, dark);
            }
            if white > 0.0 {
                frame.blend(x, y, WHITE, white);
            }
            if fill > 0.0 {
                let t = (ly / 28.0).clamp(0.0, 1.0);
                let shade = 1.09 - 0.17 * t;
                let lit = Rgba {
                    r: (color.r as f32 * shade).clamp(0.0, 255.0).round() as u8,
                    g: (color.g as f32 * shade).clamp(0.0, 255.0).round() as u8,
                    b: (color.b as f32 * shade).clamp(0.0, 255.0).round() as u8,
                    a: 255,
                };
                frame.blend(x, y, lit, fill);
            }
        }
    }
}

fn normalize_char(ch: char) -> char {
    match ch {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'A',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'É' | 'È' | 'Ê' | 'Ë' => 'E',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' => 'O',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
        'ñ' => 'n',
        'Ñ' => 'N',
        'ç' => 'c',
        'Ç' => 'C',
        '·' => '·',
        other => other,
    }
}

fn glyph_for(ch: char) -> [u8; 7] {
    let normalized = normalize_char(ch);
    glyph_rows(normalized).unwrap_or([
        0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b00000, 0b00100,
    ])
}

/// 5x7 bitmap font covering printable ASCII plus the middle dot used by the
/// label contract. Rows are top-to-bottom, five bits wide (bit 4 = left).
fn glyph_rows(ch: char) -> Option<[u8; 7]> {
    let rows = match ch {
        ' ' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000,
        ],
        '!' => [
            0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100,
        ],
        '"' => [
            0b01010, 0b01010, 0b01010, 0b00000, 0b00000, 0b00000, 0b00000,
        ],
        '#' => [
            0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010,
        ],
        '$' => [
            0b00100, 0b01111, 0b10100, 0b01110, 0b00101, 0b11110, 0b00100,
        ],
        '%' => [
            0b11000, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b00011,
        ],
        '&' => [
            0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101,
        ],
        '\'' => [
            0b00100, 0b00100, 0b01000, 0b00000, 0b00000, 0b00000, 0b00000,
        ],
        '(' => [
            0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010,
        ],
        ')' => [
            0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000,
        ],
        '*' => [
            0b00000, 0b00100, 0b10101, 0b01110, 0b10101, 0b00100, 0b00000,
        ],
        '+' => [
            0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000,
        ],
        ',' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b01000,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        '.' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00100,
        ],
        '/' => [
            0b00001, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b10000,
        ],
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        ':' => [
            0b00000, 0b00100, 0b00000, 0b00000, 0b00000, 0b00100, 0b00000,
        ],
        ';' => [
            0b00000, 0b00100, 0b00000, 0b00000, 0b00000, 0b00100, 0b01000,
        ],
        '<' => [
            0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010,
        ],
        '=' => [
            0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000,
        ],
        '>' => [
            0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000,
        ],
        '?' => [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b00000, 0b00100,
        ],
        '@' => [
            0b01110, 0b10001, 0b10111, 0b10101, 0b10111, 0b10000, 0b01110,
        ],
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'D' => [
            0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'J' => [
            0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '[' => [
            0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110,
        ],
        '\\' => [
            0b10000, 0b10000, 0b01000, 0b00100, 0b00010, 0b00001, 0b00001,
        ],
        ']' => [
            0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110,
        ],
        '^' => [
            0b00100, 0b01010, 0b10001, 0b00000, 0b00000, 0b00000, 0b00000,
        ],
        '_' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111,
        ],
        '`' => [
            0b00100, 0b00010, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000,
        ],
        'a' => [
            0b00000, 0b00000, 0b01110, 0b00001, 0b01111, 0b10001, 0b01111,
        ],
        'b' => [
            0b10000, 0b10000, 0b10110, 0b11001, 0b10001, 0b10001, 0b11110,
        ],
        'c' => [
            0b00000, 0b00000, 0b01110, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'd' => [
            0b00001, 0b00001, 0b01101, 0b10011, 0b10001, 0b10001, 0b01111,
        ],
        'e' => [
            0b00000, 0b00000, 0b01110, 0b10001, 0b11111, 0b10000, 0b01110,
        ],
        'f' => [
            0b00110, 0b01001, 0b01000, 0b11110, 0b01000, 0b01000, 0b01000,
        ],
        'g' => [
            0b00000, 0b01111, 0b10001, 0b10001, 0b01111, 0b00001, 0b01110,
        ],
        'h' => [
            0b10000, 0b10000, 0b10110, 0b11001, 0b10001, 0b10001, 0b10001,
        ],
        'i' => [
            0b00100, 0b00000, 0b01100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'j' => [
            0b00010, 0b00000, 0b00110, 0b00010, 0b00010, 0b10010, 0b01100,
        ],
        'k' => [
            0b10000, 0b10000, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010,
        ],
        'l' => [
            0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'm' => [
            0b00000, 0b00000, 0b11010, 0b10101, 0b10101, 0b10001, 0b10001,
        ],
        'n' => [
            0b00000, 0b00000, 0b10110, 0b11001, 0b10001, 0b10001, 0b10001,
        ],
        'o' => [
            0b00000, 0b00000, 0b01110, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'p' => [
            0b00000, 0b00000, 0b11110, 0b10001, 0b11110, 0b10000, 0b10000,
        ],
        'q' => [
            0b00000, 0b00000, 0b01101, 0b10011, 0b01111, 0b00001, 0b00001,
        ],
        'r' => [
            0b00000, 0b00000, 0b10110, 0b11001, 0b10000, 0b10000, 0b10000,
        ],
        's' => [
            0b00000, 0b00000, 0b01111, 0b10000, 0b01110, 0b00001, 0b11110,
        ],
        't' => [
            0b01000, 0b01000, 0b11110, 0b01000, 0b01000, 0b01001, 0b00110,
        ],
        'u' => [
            0b00000, 0b00000, 0b10001, 0b10001, 0b10001, 0b10011, 0b01101,
        ],
        'v' => [
            0b00000, 0b00000, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'w' => [
            0b00000, 0b00000, 0b10001, 0b10001, 0b10101, 0b10101, 0b01010,
        ],
        'x' => [
            0b00000, 0b00000, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001,
        ],
        'y' => [
            0b00000, 0b00000, 0b10001, 0b10001, 0b01111, 0b00001, 0b01110,
        ],
        'z' => [
            0b00000, 0b00000, 0b11111, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
        '{' => [
            0b00110, 0b00100, 0b00100, 0b01000, 0b00100, 0b00100, 0b00110,
        ],
        '|' => [
            0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        '}' => [
            0b01100, 0b00100, 0b00100, 0b00010, 0b00100, 0b00100, 0b01100,
        ],
        '~' => [
            0b00000, 0b00000, 0b01000, 0b10101, 0b00010, 0b00000, 0b00000,
        ],
        '·' => [
            0b00000, 0b00000, 0b00000, 0b00100, 0b00000, 0b00000, 0b00000,
        ],
        _ => return None,
    };
    Some(rows)
}
