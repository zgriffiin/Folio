//! Quarter turns of a page, and the direction text runs in.

use super::TextChar;
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

/// The size of a page of `size` after `turns` clockwise quarter turns.
pub fn turned_size(size: Vec2, turns: u8) -> Vec2 {
    if turns % 2 == 1 { vec2(size.y, size.x) } else { size }
}

/// Where a point of an upright page of `size` is after the page turns clockwise `turns` times.
pub fn turn(p: Pos2, size: Vec2, turns: u8) -> Pos2 {
    match turns % 4 {
        1 => pos2(size.y - p.y, p.x),
        2 => pos2(size.x - p.x, size.y - p.y),
        3 => pos2(p.y, size.x - p.x),
        _ => p,
    }
}

/// The opposite of [`turn`]: `p` is on the turned page, `size` is the upright size.
pub fn unturn(p: Pos2, size: Vec2, turns: u8) -> Pos2 {
    turn(p, turned_size(size, turns), (4 - turns % 4) % 4)
}

pub fn turn_rect(r: Rect, size: Vec2, turns: u8) -> Rect {
    Rect::from_two_pos(turn(r.min, size, turns), turn(r.max, size, turns))
}

pub fn unturn_rect(r: Rect, size: Vec2, turns: u8) -> Rect {
    Rect::from_two_pos(unturn(r.min, size, turns), unturn(r.max, size, turns))
}

/// Turns `p` back `turns` clockwise quarter turns around the origin, so text that runs at
/// `turns` reads left to right. Only positions relative to each other are meaningful.
pub fn upright(p: Pos2, turns: u8) -> Pos2 {
    match turns % 4 {
        1 => pos2(p.y, -p.x),
        2 => pos2(-p.x, -p.y),
        3 => pos2(-p.y, p.x),
        _ => p,
    }
}

/// [`upright`] for a box. `upright_rect(r, (4 - turns) % 4)` turns it back.
pub fn upright_rect(r: Rect, turns: u8) -> Rect {
    Rect::from_two_pos(upright(r.min, turns), upright(r.max, turns))
}

/// How many clockwise quarter turns the text of a page is turned by: the direction most
/// neighboring characters follow each other in.
pub fn text_turns(chars: &[TextChar]) -> u8 {
    let mut votes = [0usize; 4];
    for pair in chars.windows(2) {
        let (a, b) = (&pair[0].rect, &pair[1].rect);
        if !a.is_positive() || !b.is_positive() {
            continue;
        }
        let d = b.center() - a.center();
        if d.length() > 2.0 * a.width().max(a.height()) {
            continue;
        }
        let turns = match (d.x.abs() >= d.y.abs(), d.x > 0.0, d.y > 0.0) {
            (true, true, _) => 0,
            (false, _, true) => 1,
            (true, false, _) => 2,
            (false, _, false) => 3,
        };
        votes[turns] += 1;
    }
    (0..4u8).max_by_key(|&t| (votes[t as usize], t == 0)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_a_point_and_back_returns_it() {
        let size = vec2(100.0, 200.0);
        let p = pos2(10.0, 30.0);
        let expected = [pos2(10.0, 30.0), pos2(170.0, 10.0), pos2(90.0, 170.0), pos2(30.0, 90.0)];
        for turns in 0..4 {
            let turned = turn(p, size, turns);
            assert_eq!(turned, expected[turns as usize], "turns {turns}");
            assert_eq!(unturn(turned, size, turns), p, "turns {turns}");
        }
    }

    #[test]
    fn finds_the_direction_text_runs_in() {
        let char_at = |x: f32, y: f32| TextChar {
            ch: 'a',
            rect: Rect::from_min_size(pos2(x, y), vec2(5.0, 5.0)),
            hyphen: false,
        };
        let steps = [(5.0, 0.0), (0.0, 5.0), (-5.0, 0.0), (0.0, -5.0)];
        for (turns, (dx, dy)) in steps.into_iter().enumerate() {
            let chars: Vec<_> = (0..6)
                .map(|i| char_at(100.0 + dx * i as f32, 100.0 + dy * i as f32))
                .collect();
            assert_eq!(text_turns(&chars), turns as u8);
        }
        assert_eq!(text_turns(&[]), 0);
    }
}
