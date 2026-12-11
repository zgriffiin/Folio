//! Where the mark being placed is on its page: moving it, resizing it and its first place. All
//! sizes are points of the page as shown, from its top-left corner.

use eframe::egui::{Pos2, Rect, Vec2, vec2};

/// The least height of a mark, so it can always be grabbed.
pub const MIN_HEIGHT: f32 = 12.0;
/// The width of a signature and of initials put in the middle of the view, in points.
pub const SIGNATURE_WIDTH: f32 = 160.0;
pub const INITIALS_WIDTH: f32 = 60.0;

/// `rect` moved so that it lies on a page of size `page`.
pub fn clamp_into(rect: Rect, page: Vec2) -> Rect {
    let room = (page - rect.size()).max(Vec2::ZERO);
    Rect::from_min_size(rect.min.clamp(Pos2::ZERO, room.to_pos2()), rect.size())
}

/// `rect` moved by `delta`, kept on the page.
pub fn moved(rect: Rect, delta: Vec2, page: Vec2) -> Rect {
    clamp_into(rect.translate(delta), page)
}

/// `rect` with its bottom-right corner dragged to `to`, its shape (`aspect`, width over height)
/// kept: at least `MIN_HEIGHT` high, and not past the page.
pub fn resized(rect: Rect, aspect: f32, to: Pos2, page: Vec2) -> Rect {
    let aspect = aspect.max(0.05);
    let wanted = ((to.x - rect.min.x) / aspect + (to.y - rect.min.y)) / 2.0;
    let room = (page.y - rect.min.y).min((page.x - rect.min.x) / aspect);
    let height = wanted.min(room).max(MIN_HEIGHT);
    clamp_into(Rect::from_min_size(rect.min, vec2(height * aspect, height)), page)
}

/// A mark `width` wide (less, when the page is smaller) with its centre at `centre`, kept on
/// the page.
pub fn centred(centre: Pos2, width: f32, aspect: f32, page: Vec2) -> Rect {
    let aspect = aspect.max(0.05);
    let height = (width / aspect).min(page.y).min(page.x / aspect).max(MIN_HEIGHT);
    clamp_into(Rect::from_center_size(centre, vec2(height * aspect, height)), page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    const PAGE: Vec2 = vec2(600.0, 800.0);

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect::from_min_max(pos2(x0, y0), pos2(x1, y1))
    }

    fn close(a: Rect, b: Rect) -> bool {
        (a.min - b.min).length() < 0.01 && (a.max - b.max).length() < 0.01
    }

    #[test]
    fn a_mark_moves_but_stays_on_the_page() {
        let mark = rect(100.0, 100.0, 200.0, 150.0);
        // (move by, where it ends)
        let cases = [
            (vec2(50.0, 20.0), rect(150.0, 120.0, 250.0, 170.0)),
            (vec2(-500.0, -500.0), rect(0.0, 0.0, 100.0, 50.0)),
            (vec2(900.0, 900.0), rect(500.0, 750.0, 600.0, 800.0)),
        ];
        for (by, expected) in cases {
            let got = moved(mark, by, PAGE);
            assert!(close(got, expected), "{by:?}: {got:?}, expected {expected:?}");
        }
    }

    #[test]
    fn a_mark_resizes_with_its_shape_kept_between_the_least_height_and_the_page() {
        let mark = rect(100.0, 100.0, 200.0, 150.0);
        // (corner dragged to, where the mark ends)
        let cases = [
            // Dragged along its own diagonal: twice as large.
            (pos2(300.0, 200.0), rect(100.0, 100.0, 300.0, 200.0)),
            // The pointer is wide of the diagonal: the height follows the mean of both.
            (pos2(300.0, 150.0), rect(100.0, 100.0, 250.0, 175.0)),
            // Dragged up and left past the corner: the least height.
            (pos2(90.0, 90.0), rect(100.0, 100.0, 124.0, 112.0)),
            // Dragged far out: as large as the page leaves room for, here 500 wide.
            (pos2(5000.0, 5000.0), rect(100.0, 100.0, 600.0, 350.0)),
        ];
        for (to, expected) in cases {
            let got = resized(mark, 2.0, to, PAGE);
            assert!(close(got, expected), "{to:?}: {got:?}, expected {expected:?}");
        }
        let low = resized(rect(100.0, 790.0, 150.0, 800.0), 2.0, pos2(400.0, 900.0), PAGE);
        assert!(
            low.max.y <= PAGE.y + 0.01 && low.height() >= MIN_HEIGHT - 0.01,
            "{low:?}"
        );
    }

    #[test]
    fn a_mark_starts_in_the_middle_and_fits_a_small_page() {
        // (centre, width, aspect, page, where it goes)
        let cases = [
            (pos2(300.0, 400.0), 160.0, 4.0, PAGE, rect(220.0, 380.0, 380.0, 420.0)),
            // Near a corner, it is pushed in.
            (pos2(10.0, 790.0), 160.0, 4.0, PAGE, rect(0.0, 760.0, 160.0, 800.0)),
            // On a page narrower than the mark, it is as wide as the page.
            (
                pos2(40.0, 40.0),
                160.0,
                4.0,
                vec2(80.0, 80.0),
                rect(0.0, 30.0, 80.0, 50.0),
            ),
        ];
        for (centre, width, aspect, page, expected) in cases {
            let got = centred(centre, width, aspect, page);
            assert!(close(got, expected), "{centre:?}: {got:?}, expected {expected:?}");
        }
    }
}
