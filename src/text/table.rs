//! Tables on turned pages: cells aligned in rows and columns. A table is read row by row,
//! with a tab before each further cell, instead of column by column.
//!
//! Two columns of short lines look like a table too. To keep reading those column by
//! column, a grid counts as a table only when its cells are short against the space between
//! its columns, and it has three or more columns or a column of numbers.

use super::{Line, TextChar};
use eframe::egui::Rect;

/// The most of the distance to the next column that the widest cell of a table column
/// fills. A column of text fills nearly all of it.
const MAX_FILL: f32 = 0.75;
/// The most columns a table has. Each row gets a tab for each column, so a page of a few
/// cells cannot make its text much longer.
const MAX_COLUMNS: usize = 32;

pub(super) struct Table {
    /// The rows top to bottom; each lists its cells left to right as (column, line).
    pub rows: Vec<Vec<(usize, usize)>>,
    pub rect: Rect,
}

/// The tables among the lines. Sideways lines are never cells.
pub(super) fn find_tables(chars: &[TextChar], lines: &[Line]) -> Vec<Table> {
    let mut tables = Vec::new();
    let mut grid: Option<Grid> = None;
    for row in rows(lines) {
        if let Some(g) = grid.as_mut()
            && let Some(cells) = g.fit(lines, &row)
        {
            g.add(lines, cells);
            continue;
        }
        tables.extend(grid.take().and_then(|g| g.into_table(chars, lines)));
        grid = Grid::start(lines, &row);
    }
    tables.extend(grid.and_then(|g| g.into_table(chars, lines)));
    tables
}

/// Adds the characters of a table: row by row, a tab for each column from one cell to the
/// next, and a line break after each row.
pub(super) fn table_chars(chars: &[TextChar], lines: &[Line], table: &Table, out: &mut Vec<TextChar>) {
    let mark = |ch| TextChar {
        ch,
        rect: Rect::NOTHING,
        hyphen: false,
    };
    for row in &table.rows {
        let mut column = 0;
        for &(c, line) in row {
            out.extend(std::iter::repeat_n(mark('\t'), c - column));
            column = c;
            let cell = &chars[lines[line].chars.clone()];
            let end = cell.iter().rposition(|c| !c.ch.is_whitespace()).map_or(0, |e| e + 1);
            // A cell stays on its row, even where PDFium broke its line at a font switch.
            out.extend(cell[..end].iter().filter(|c| !super::is_break(c.ch)).cloned());
        }
        out.extend(['\r', '\n'].map(mark));
    }
}

/// The upright lines grouped into rows, top to bottom: lines that share most of their
/// height. Each row lists its lines left to right.
fn rows(lines: &[Line]) -> Vec<Vec<usize>> {
    let mut by_top: Vec<usize> = (0..lines.len()).filter(|&l| lines[l].turns == 0).collect();
    by_top.sort_by(|&a, &b| lines[a].rect.top().total_cmp(&lines[b].rect.top()));
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for i in by_top {
        match rows.last_mut() {
            Some(row) if share_height(lines[row[0]].rect, lines[i].rect) => row.push(i),
            _ => rows.push(vec![i]),
        }
    }
    for row in &mut rows {
        row.sort_by(|&a, &b| lines[a].rect.left().total_cmp(&lines[b].rect.left()));
    }
    rows
}

fn share_height(a: Rect, b: Rect) -> bool {
    a.bottom().min(b.bottom()) - a.top().max(b.top()) >= 0.5 * a.height().min(b.height())
}

/// A grid being found: rows whose cells fall under its columns.
struct Grid {
    rows: Vec<Vec<(usize, usize)>>,
    /// The left and right edge of each column.
    columns: Vec<(f32, f32)>,
    bottom: f32,
}

impl Grid {
    /// A grid of one row, when its cells stand apart from each other.
    fn start(lines: &[Line], row: &[usize]) -> Option<Self> {
        let rects: Vec<Rect> = row.iter().map(|&l| lines[l].rect).collect();
        let apart = rects.windows(2).all(|w| w[1].left() > w[0].right());
        (rects.len() >= 2 && apart).then(|| Self {
            rows: vec![row.iter().copied().enumerate().collect()],
            columns: rects.iter().map(|r| (r.left(), r.right())).collect(),
            bottom: rects.iter().map(|r| r.bottom()).fold(f32::MIN, f32::max),
        })
    }

    /// The cells of `row` as (column, line), when the row continues the grid: it comes right
    /// below it, and each of two or more cells is under a column of its own, in order.
    fn fit(&self, lines: &[Line], row: &[usize]) -> Option<Vec<(usize, usize)>> {
        let first = lines[row[0]].rect;
        if row.len() < 2 || first.top() - self.bottom > first.height() {
            return None;
        }
        let cells: Vec<(usize, usize)> = row
            .iter()
            .map(|&l| self.column_of(lines[l].rect).map(|c| (c, l)))
            .collect::<Option<_>>()?;
        cells.windows(2).all(|w| w[1].0 > w[0].0).then_some(cells)
    }

    /// The one column that `r` is under.
    fn column_of(&self, r: Rect) -> Option<usize> {
        let mut under = (0..self.columns.len()).filter(|&c| {
            let (left, right) = self.columns[c];
            r.left() < right && r.right() > left
        });
        let column = under.next()?;
        under.next().is_none().then_some(column)
    }

    fn add(&mut self, lines: &[Line], cells: Vec<(usize, usize)>) {
        for &(c, l) in &cells {
            let r = lines[l].rect;
            let (left, right) = &mut self.columns[c];
            (*left, *right) = (left.min(r.left()), right.max(r.right()));
            self.bottom = self.bottom.max(r.bottom());
        }
        self.rows.push(cells);
    }

    /// The grid as a table, when it is one; see the module notes.
    fn into_table(self, chars: &[TextChar], lines: &[Line]) -> Option<Table> {
        let short = self
            .columns
            .windows(2)
            .all(|w| w[0].1 - w[0].0 < MAX_FILL * (w[1].0 - w[0].0));
        let table = self.rows.len() >= 2
            && self.columns.len() <= MAX_COLUMNS
            && short
            && (self.columns.len() >= 3 || self.has_numbers(chars, lines));
        let rect = self
            .rows
            .iter()
            .flatten()
            .fold(Rect::NOTHING, |r, &(_, l)| r.union(lines[l].rect));
        table.then_some(Table { rows: self.rows, rect })
    }

    /// True when, in some column, most cells below the first row are numbers.
    fn has_numbers(&self, chars: &[TextChar], lines: &[Line]) -> bool {
        // For each column: its cells, and how many of them are numbers.
        let mut counts = vec![(0, 0); self.columns.len()];
        for &(c, l) in self.rows[1..].iter().flatten() {
            let text = chars[lines[l].chars.clone()].iter().map(|c| c.ch);
            counts[c].0 += 1;
            counts[c].1 += usize::from(is_number(text));
        }
        counts.iter().any(|&(all, numbers)| all > 0 && 2 * numbers >= all)
    }
}

/// True for a number, perhaps with a sign, a decimal point, a currency or a percent sign.
fn is_number(text: impl Iterator<Item = char>) -> bool {
    let mut digits = 0;
    for c in text.filter(|c| !c.is_whitespace()) {
        if c.is_ascii_digit() {
            digits += 1;
        } else if !matches!(c, '.' | ',' | '%' | '+' | '-' | '−' | '$' | '€' | '£' | '(' | ')') {
            return false;
        }
    }
    digits > 0
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PAGE, copy_all, line_break, page, turned};
    use super::super::{PageText, turn};

    #[test]
    fn keeps_a_last_character_without_a_box() {
        let cell = |x: f32, top: f32, text: &'static str| (x, top, 10.0, text);
        let lines = [
            cell(150.0, 124.0, "40"),
            cell(150.0, 112.0, "30"),
            cell(150.0, 100.0, "Age"),
            cell(50.0, 124.0, "Bob"),
            cell(50.0, 112.0, "Alice😀"),
            cell(50.0, 100.0, "Name"),
        ];
        // PDFium could not measure the emoji, and may put a line break before its font.
        for break_before in [false, true] {
            let mut chars = page(&lines).chars;
            for c in chars.iter_mut().filter(|c| c.has_box()) {
                c.rect = turn::turn_rect(c.rect, PAGE, 1);
            }
            let emoji = chars.iter().position(|c| c.ch == '😀').unwrap_or_default();
            chars[emoji].rect = eframe::egui::Rect::NOTHING;
            if break_before {
                chars.splice(emoji..emoji, line_break());
            }
            let text = PageText::new(chars, turn::turned_size(PAGE, 1));
            assert_eq!(
                copy_all(&text),
                "Name\tAge\nAlice😀\t30\nBob\t40",
                "break before: {break_before}"
            );
        }
    }

    #[test]
    fn a_wide_sparse_grid_stays_small() {
        // A header of 150 cells, then 100 rows with a cell in the first and the last column:
        // read as a table, each row would get 149 tabs.
        // Lines of body text above it show which way the page is turned.
        let body = "Some lines of body text that show which way the text of this page runs.";
        let mut lines: Vec<(f32, f32, f32, &str)> = (0..4).map(|n| (50.0, 20.0 + 5.0 * n as f32, 4.0, body)).collect();
        lines.extend((0..150).map(|c| (50.0 + 4.0 * c as f32, 50.0, 4.0, "a")));
        for row in 1..=100 {
            let top = 50.0 + 5.0 * row as f32;
            lines.extend([(50.0, top, 4.0, "1"), (50.0 + 4.0 * 149.0, top, 4.0, "2")]);
        }
        let text = turned(&lines, 1);
        let input = page(&lines).chars.len();
        assert!(
            text.chars.len() < 2 * input,
            "{} characters from {input}",
            text.chars.len()
        );
    }
}
