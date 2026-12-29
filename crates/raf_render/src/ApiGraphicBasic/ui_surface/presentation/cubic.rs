//! Subdivide only where a cubic bends more than a quarter physical pixel.
//! Work on the stack and emit directly into the retained stroke list.
type Point = [f32; 2];

pub(super) fn flatten(points: [Point; 4], scale: f32, mut emit: impl FnMut(Point, Point)) {
    visit(points, (0.25 / scale.clamp(1., 4.)).powi(2), 0, &mut emit);
}

fn mid(a: Point, b: Point) -> Point {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}

fn visit([a, b, c, d]: [Point; 4], tolerance: f32, depth: u8, emit: &mut impl FnMut(Point, Point)) {
    let dx = d[0] - a[0];
    let dy = d[1] - a[1];
    let inv = (dx * dx + dy * dy).max(f32::EPSILON).recip();
    // Measure against the finite chord to handle loops and reversed tangents.
    let near = |p: Point| {
        let x = p[0] - a[0];
        let y = p[1] - a[1];
        let t = ((x * dx + y * dy) * inv).clamp(0., 1.);
        (x - t * dx).powi(2) + (y - t * dy).powi(2) <= tolerance
    };
    if depth == 9 || (near(b) && near(c)) {
        if a != d {
            emit(a, d);
        }
        return;
    }
    let ab = mid(a, b);
    let bc = mid(b, c);
    let cd = mid(c, d);
    let left = mid(ab, bc);
    let right = mid(bc, cd);
    let joint = mid(left, right);
    visit([a, ab, left, joint], tolerance, depth + 1, emit);
    visit([joint, right, cd, d], tolerance, depth + 1, emit);
}

#[test]
fn vector_stroke_cubic_follows_dpi_and_preserves_joints() {
    let path = [[0., 0.], [120., 0.], [60., 80.], [180., 80.]];
    let count = |scale| {
        let mut cursor = path[0];
        let mut n = 0;
        flatten(path, scale, |a, b| {
            assert_eq!(a, cursor);
            cursor = b;
            n += 1;
        });
        assert_eq!(cursor, path[3]);
        n
    };
    assert!(count(2.) > count(1.));
    let mut n = 0;
    flatten([[0., 0.], [1., 0.], [10., 0.], [999., 0.]], 4., |_, _| {
        n += 1
    });
    assert_eq!(n, 1);
}
