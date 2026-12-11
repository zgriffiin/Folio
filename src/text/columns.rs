//! Reading order for text that PDFium lists out of order: column by column, with each table
//! read row by row.

use super::{Line, TextChar, table};
use eframe::egui::Rect;

/// The characters of the lines in reading order: [`column_order`], with each table read row
/// by row.
pub(super) fn reading_order(chars: &[TextChar], lines: &[Line]) -> Vec<TextChar> {
    let tables = table::find_tables(chars, lines);
    let mut in_table = vec![false; lines.len()];
    for &(_, l) in tables.iter().flat_map(|t| t.rows.iter().flatten()) {
        in_table[l] = true;
    }
    let plain: Vec<usize> = (0..lines.len()).filter(|&l| !in_table[l]).collect();
    let blocks: Vec<Rect> = plain
        .iter()
        .map(|&l| lines[l].rect)
        .chain(tables.iter().map(|t| t.rect))
        .collect();
    let mut out = Vec::with_capacity(chars.len());
    for block in column_order(&blocks) {
        match plain.get(block) {
            Some(&l) => out.extend_from_slice(&chars[lines[l].chars.clone()]),
            None => table::table_chars(chars, lines, &tables[block - plain.len()], &mut out),
        }
    }
    out
}

/// The blocks (lines or tables) in reading order: top to bottom, one column after another.
/// Columns side by side are read left to right; a block across them (a title, caption, or
/// footer) is read between what is above it and what is below it.
fn column_order(blocks: &[Rect]) -> Vec<usize> {
    let columns = columns(blocks);
    let span = |c: &[usize]| c.iter().fold(Rect::NOTHING, |r, &l| r.union(blocks[l]));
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

/// Groups the blocks into columns, top to bottom. A block continues the open column whose
/// last block it sits under. A block under several open columns closes them and starts a new
/// one, as does a block under none.
///
/// The last blocks of the open columns never overlap side by side: a block that overlaps
/// two closes both. So the open columns stay sorted left to right, and the ones a block is
/// under are found by binary search. That keeps a page of many narrow lines near-linear.
fn columns(blocks: &[Rect]) -> Vec<Vec<usize>> {
    let mut by_top: Vec<usize> = (0..blocks.len()).collect();
    by_top.sort_by(|&a, &b| {
        let (a, b) = (blocks[a], blocks[b]);
        a.top().total_cmp(&b.top()).then(a.left().total_cmp(&b.left()))
    });
    let mut columns: Vec<Vec<usize>> = Vec::new();
    // The open columns, left to right, as (column, its last block).
    let mut open: Vec<(usize, usize)> = Vec::new();
    for i in by_top {
        let r = blocks[i];
        let first = open.partition_point(|&(_, l)| blocks[l].right() <= r.left());
        let end = first + open[first..].partition_point(|&(_, l)| blocks[l].left() < r.right());
        if end - first == 1 {
            columns[open[first].0].push(i);
            open[first].1 = i;
            continue;
        }
        open.splice(first..end, [(columns.len(), i)]);
        columns.push(vec![i]);
    }
    columns
}

#[cfg(test)]
mod tests {
    use super::super::PageText;
    use super::super::tests::{PAGE, copy_all, page, turned};

    type Layout = (&'static str, Vec<(f32, f32, f32, &'static str)>);
    /// A layout and the text it copies.
    type Copied = (&'static str, Vec<(f32, f32, f32, &'static str)>, &'static str);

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
            for turns in 1..4u8 {
                let text = turned(&lines, turns);
                assert_eq!((text.turns, text.size), (turns, PAGE), "{name}, turns {turns}");
                assert_eq!(whole(&text), whole(&upright), "{name}, turns {turns}");
                assert_eq!(text.lines.len(), lines.len(), "{name}, turns {turns}");
            }
        }
    }

    #[test]
    fn reads_a_table_on_a_turned_page_row_by_row() {
        let cell = |x: f32, top: f32, text: &'static str| (x, top, 10.0, text);
        // Each layout lists its cells column by column, and the text it copies.
        let layouts: Vec<Copied> = vec![
            (
                "a table of names and numbers",
                vec![
                    cell(50.0, 100.0, "Name"),
                    cell(50.0, 112.0, "Alice"),
                    cell(50.0, 124.0, "Bob"),
                    cell(150.0, 100.0, "Age"),
                    cell(150.0, 112.0, "30"),
                    cell(150.0, 124.0, "40"),
                ],
                "Name\tAge\nAlice\t30\nBob\t40",
            ),
            (
                "a table of three columns between paragraphs",
                vec![
                    cell(50.0, 100.0, "Intro text above the table."),
                    cell(50.0, 124.0, "Name"),
                    cell(50.0, 136.0, "Alice"),
                    cell(50.0, 148.0, "Bob"),
                    cell(150.0, 124.0, "City"),
                    cell(150.0, 136.0, "Paris"),
                    cell(150.0, 148.0, "Rome"),
                    cell(250.0, 124.0, "Role"),
                    cell(250.0, 136.0, "Chef"),
                    cell(250.0, 148.0, "Pilot"),
                    cell(50.0, 172.0, "Text below the table."),
                ],
                "Intro text above the table.\nName\tCity\tRole\nAlice\tParis\tChef\nBob\tRome\tPilot\n\
                 Text below the table.",
            ),
            (
                "two columns of words stay column by column",
                vec![
                    cell(50.0, 100.0, "left one"),
                    cell(50.0, 112.0, "left two"),
                    cell(150.0, 100.0, "right one"),
                    cell(150.0, 112.0, "right two"),
                ],
                "left one\nleft two\nright one\nright two",
            ),
        ];
        for (name, lines, expected) in layouts {
            for turns in 1..4u8 {
                let text = turned(&lines, turns);
                assert_eq!(copy_all(&text), expected, "{name}, turns {turns}");
                if expected.contains('\t') {
                    let range = 0..text.chars.len();
                    let reflowed = super::super::copy_text(&[super::super::PageSlice { text: &text, range }], true);
                    assert_eq!(reflowed, expected, "{name}, turns {turns}, reflowed");
                }
            }
        }
    }
}
