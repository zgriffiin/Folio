//! Reading order for text that PDFium lists out of order: column by column.

use super::Line;
use eframe::egui::Rect;

/// The lines in reading order: top to bottom, one column after another. Columns side by
/// side are read left to right; a block across them (a title, caption, or footer) is read
/// between what is above it and what is below it.
pub(super) fn column_order(lines: &[Line]) -> Vec<usize> {
    let columns = columns(lines);
    let span = |c: &[usize]| c.iter().fold(Rect::NOTHING, |r, &l| r.union(lines[l].rect));
    // Columns that share some height form a band; a band reads its columns left to right.
    let mut bands: Vec<(Rect, Vec<Vec<usize>>)> = Vec::new();
    for column in columns {
        let r = span(&column);
        match bands.last_mut() {
            Some((band, members)) if band.bottom().min(r.bottom()) > band.top().max(r.top()) => {
                *band = band.union(r);
                members.push(column);
            }
            _ => bands.push((r, vec![column])),
        }
    }
    bands
        .into_iter()
        .flat_map(|(_, mut members)| {
            members.sort_by(|a, b| span(a).left().total_cmp(&span(b).left()));
            members.concat()
        })
        .collect()
}

/// Groups the lines into columns, top to bottom. A line continues the open column whose
/// last line it sits under. A line under several open columns closes them and starts a new
/// one, as does a line under none.
fn columns(lines: &[Line]) -> Vec<Vec<usize>> {
    let mut by_top: Vec<usize> = (0..lines.len()).collect();
    by_top.sort_by(|&a, &b| {
        let (a, b) = (lines[a].rect, lines[b].rect);
        a.top().total_cmp(&b.top()).then(a.left().total_cmp(&b.left()))
    });
    let mut columns: Vec<(bool, Vec<usize>)> = Vec::new();
    for i in by_top {
        let r = lines[i].rect;
        let under: Vec<usize> = (0..columns.len())
            .filter(|&c| {
                let (open, column) = &columns[c];
                let last = column.last().map_or(Rect::NOTHING, |&l| lines[l].rect);
                *open && last.right().min(r.right()) > last.left().max(r.left())
            })
            .collect();
        if let [c] = under[..] {
            columns[c].1.push(i);
            continue;
        }
        for c in under {
            columns[c].0 = false;
        }
        columns.push((true, vec![i]));
    }
    columns.into_iter().map(|(_, column)| column).collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PAGE, page};
    use super::super::{PageText, turn};

    type Layout = (&'static str, Vec<(f32, f32, f32, &'static str)>);

    #[test]
    fn reads_turned_text_upright_column_by_column() {
        // Characters are 5 wide: a line of 32 reaches from x = 50 past the column at x = 150.
        let wide = |top: f32, text: &'static str| (50.0, top, 10.0, text);
        let left = |top: f32, text: &'static str| (50.0, top, 10.0, text);
        let right = |top: f32, text: &'static str| (150.0, top, 10.0, text);
        // Each layout lists its lines in reading order.
        let layouts: Vec<Layout> = vec![
            (
                "a title and a footer across two columns",
                vec![
                    wide(100.0, "Title across both of the columns"),
                    left(124.0, "left one"),
                    left(136.0, "left two"),
                    right(124.0, "right one"),
                    right(136.0, "right two"),
                    wide(160.0, "Footer across both of the columns"),
                ],
            ),
            (
                "a wide block between two pairs of columns",
                vec![
                    left(100.0, "top left one"),
                    left(112.0, "top left two"),
                    right(100.0, "top right one"),
                    right(112.0, "top right two"),
                    wide(136.0, "A wide caption across both columns"),
                    left(160.0, "low left one"),
                    left(172.0, "low left two"),
                    right(160.0, "low right one"),
                    right(172.0, "low right two"),
                ],
            ),
            (
                "a right column that starts a little higher",
                vec![
                    left(104.0, "left one"),
                    left(116.0, "left two"),
                    (150.0, 100.0, 12.0, "Heading"),
                    right(116.0, "right one"),
                ],
            ),
        ];
        let whole = |t: &PageText| -> String { t.chars.iter().filter(|c| c.has_box()).map(|c| c.ch).collect() };
        for (name, lines) in layouts {
            let upright = page(&lines);
            // PDFium lists the lines of turned text out of order.
            let scrambled = page(&lines.iter().rev().copied().collect::<Vec<_>>());
            for turns in 1..4u8 {
                let mut chars = scrambled.chars.clone();
                for c in chars.iter_mut().filter(|c| c.has_box()) {
                    c.rect = turn::turn_rect(c.rect, PAGE, turns);
                }
                let text = PageText::new(chars, turn::turned_size(PAGE, turns));
                assert_eq!((text.turns, text.size), (turns, PAGE), "{name}, turns {turns}");
                assert_eq!(whole(&text), whole(&upright), "{name}, turns {turns}");
                assert_eq!(text.lines.len(), lines.len(), "{name}, turns {turns}");
            }
        }
    }
}
