//! Turns the points drawn on the pad into strokes that fit their own box.

use super::Strokes;

/// Takes the lines drawn on the pad, in pad units, and a pen width in the same units. Drops
/// empty lines, trims to the box around all points grown by half the pen width, and gives the
/// points in that box (see [`Strokes`]).
pub fn strokes_from_points(lines: &[Vec<[f32; 2]>], pen_width: f32) -> Result<Strokes, String> {
    let lines: Vec<&Vec<[f32; 2]>> = lines.iter().filter(|l| !l.is_empty()).collect();
    let points = || lines.iter().flat_map(|l| l.iter());
    if points().any(|p| !p[0].is_finite() || !p[1].is_finite()) || !pen_width.is_finite() {
        return Err("The drawing could not be read.".into());
    }
    let Some(first) = points().next() else {
        return Err("Draw on the pad first.".into());
    };
    let (mut min, mut max) = (*first, *first);
    for p in points() {
        min = [min[0].min(p[0]), min[1].min(p[1])];
        max = [max[0].max(p[0]), max[1].max(p[1])];
    }
    let half = pen_width.max(0.0) / 2.0;
    let (left, top) = (min[0] - half, min[1] - half);
    let (width, height) = (max[0] - min[0] + 2.0 * half, max[1] - min[1] + 2.0 * half);
    if width <= 0.0 || height <= 0.0 {
        return Err("The drawing is too small.".into());
    }
    let lines = lines
        .iter()
        .map(|line| {
            line.iter()
                .map(|p| [(p[0] - left) / width, (p[1] - top) / height])
                .collect()
        })
        .collect();
    Ok(Strokes {
        aspect: width / height,
        width: pen_width.max(0.0) / height,
        lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    type Lines = Vec<Vec<[f32; 2]>>;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn fits_the_ink_in_its_own_box() {
        // (lines, pen width, aspect, width, first point)
        let cases: [(Lines, f32, f32, f32, [f32; 2]); 4] = [
            // A line from (10, 20) to (110, 20), pen 4: a 104 x 4 box.
            (
                vec![vec![[10.0, 20.0], [110.0, 20.0]]],
                4.0,
                26.0,
                1.0,
                [2.0 / 104.0, 0.5],
            ),
            // Two lines; the empty one is dropped.
            (
                vec![vec![[0.0, 0.0]], vec![], vec![[30.0, 10.0]]],
                0.0,
                3.0,
                0.0,
                [0.0, 0.0],
            ),
            // One dot, pen 2: a 2 x 2 box with the dot in the middle.
            (vec![vec![[50.0, 50.0]]], 2.0, 1.0, 1.0, [0.5, 0.5]),
            // A square of 8, pen 2: a 10 x 10 box.
            (
                vec![vec![[0.0, 0.0], [8.0, 0.0], [8.0, 8.0]]],
                2.0,
                1.0,
                0.2,
                [0.1, 0.1],
            ),
        ];
        for (lines, pen, aspect, width, first) in cases {
            let strokes = strokes_from_points(&lines, pen).unwrap();
            assert!(close(strokes.aspect, aspect), "{lines:?}: aspect {}", strokes.aspect);
            assert!(close(strokes.width, width), "{lines:?}: width {}", strokes.width);
            let p = strokes.lines[0][0];
            assert!(close(p[0], first[0]) && close(p[1], first[1]), "{lines:?}: {p:?}");
            assert!(strokes.lines.iter().all(|l| !l.is_empty()));
            let inside = strokes
                .lines
                .iter()
                .flatten()
                .flatten()
                .all(|v| (0.0..=1.0).contains(v));
            assert!(inside, "{lines:?}");
        }
    }

    #[test]
    fn refuses_a_pad_without_ink() {
        let cases: [(Lines, f32); 4] = [
            (vec![], 3.0),
            (vec![vec![], vec![]], 3.0),
            (vec![vec![[5.0, 5.0]]], 0.0),
            (vec![vec![[f32::NAN, 5.0]]], 3.0),
        ];
        for (lines, pen) in cases {
            assert!(strokes_from_points(&lines, pen).is_err(), "{lines:?}");
        }
    }
}
