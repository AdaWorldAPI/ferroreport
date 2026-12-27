//! Which texts of a slide are native PowerPoint tables, and the grid of each one.
//!
//! A table is one of:
//!
//! - a frame, table, list or crosstab the template says is a table
//!   (`ferroreport.export.pptx.table="true"`, [`TableMark::Whole`]);
//! - texts, frames and bands the template says are rows of one ([`TableMark::Part`]): those that
//!   follow each other are one table;
//! - with the report property `ferroreport.export.pptx.tables`: a table component or crosstab,
//!   and rows of texts laid out as a table ([`detect`]).
//!
//! Its grid is made as `grid.rs` makes a spreadsheet's: every cell's edges cut it into columns
//! and rows, and a cell takes those between its edges. Unlike a spreadsheet's, edges a few
//! points apart are one, and an edge where nothing is drawn or starts makes no column or row of
//! its own: the cell reaches the next one, and its text stays where it was with a wider margin.
//!
//! @author Cristian Encarnacion

use crate::grid::{sides, Node, Sides, What, NO_PEN};
use crate::model::{Color, HAlign, Pen, Rotation, Tag};
use crate::office::{self, TableMark, TextLine};
use crate::print::{CellInfo, ElementInfo, PrintItem, Shape};
use std::collections::{HashMap, HashSet};

/// How far apart two edges may be and still be the same one (points).
const TOLERANCE: f32 = 3.0;
/// The most a gap between two rows of a table may be, in heights of the row above it.
const ROW_GAP_LIMIT: f32 = 1.5;
/// The same for the rows of headings and totals next to a table that do not have its columns.
const EDGE_GAP_LIMIT: f32 = 0.5;
/// The most two cells may overlap and still be side by side, as a part of the first one.
const OVERLAP_LIMIT: f32 = 0.3;
/// The most a text may be inside its frame (points) and still fill it as a cell does.
const INSET_LIMIT: f32 = 12.0;
/// Frames with more elements than this are not looked into for texts that fill them.
const CROWD: usize = 64;
/// The most a text may start after its column or row and still be in it, as a part of its size.
const OFFSET_LIMIT: f32 = 0.5;
/// Tables of more cells than this keep their columns and rows as they are, however thin.
const ALIGNED_LIMIT: usize = 2000;
/// Texts scattered on a page make a grid of nearly only empty cells: one with more than this
/// many cells per text (and [`SPARE_SLOTS`] more) is not written.
const SLOTS_PER_TEXT: usize = 64;
const SPARE_SLOTS: usize = 4096;
/// How many rows alike make a table by themselves: of two columns, and of more.
const PLAIN_ROWS_OF_TWO: usize = 5;
const PLAIN_ROWS: usize = 3;
/// How many rows a column of what looks like figures needs.
const FIGURE_ROWS: usize = 3;

/// Left, top, right, bottom.
type Area = [f32; 4];

/// A cell of a table: a text, or a cell of a table component or crosstab without one.
pub(super) struct Leaf<'a> {
    pub text: Option<(&'a Node<'a>, &'a CellInfo)>,
    area: Area,
    /// A border or a background is drawn at its edges.
    drawn: bool,
    /// What it takes for sure: its text's box, or its cell. `area` may be more.
    solid: Area,
    /// Where it starts cannot move further than here: the cell or the drawn frame it is in.
    bounds: [f32; 2],
    tag: Option<Tag>,
    pub col: usize,
    pub row: usize,
    pub cols: usize,
    pub rows: usize,
}

/// A table ready to be written: its cuts (points), and what is in each of its cells.
pub(super) struct Table<'a> {
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
    pub leaves: Vec<Leaf<'a>>,
    /// The leaf that has each cell, row by row.
    owner: Vec<Option<usize>>,
    fill: Vec<Option<Color>>,
    /// The pens of the vertical edges (a row's, one more than its columns), and of the
    /// horizontal ones (the top of every row, then the bottom of the last).
    vertical: Vec<Pen>,
    horizontal: Vec<Pen>,
    /// The first row names the columns; the first column names the rows.
    pub header_row: bool,
    pub header_column: bool,
    /// What the table's frames hold that is no cell of it (pictures, texts that are not to be
    /// in it), drawn over it.
    pub over: Vec<&'a Node<'a>>,
}

impl<'a> Table<'a> {
    pub fn columns(&self) -> usize {
        self.xs.len() - 1
    }

    pub fn rows(&self) -> usize {
        self.ys.len() - 1
    }

    /// The cell at a row and column: its leaf, if it has one.
    pub fn leaf(&self, row: usize, col: usize) -> Option<&Leaf<'a>> {
        self.owner[row * self.columns() + col].map(|i| &self.leaves[i])
    }

    pub fn fill(&self, row: usize, col: usize) -> Option<Color> {
        self.fill[row * self.columns() + col]
    }

    /// The borders of a cell, or of the cells a leaf takes from there: top, left, bottom, right.
    pub fn borders(&self, row: usize, col: usize, rows: usize, cols: usize) -> Sides {
        let n = self.columns();
        let v = |c: usize| self.vertical[row * (n + 1) + c];
        let h = |r: usize| self.horizontal[r * n + col];
        [h(row), v(col), h(row + rows), v(col + cols)]
    }

    /// How far a text is from the edges of its cell: left, top, right, bottom.
    pub fn insets(&self, leaf: &Leaf<'_>, t: &CellInfo) -> [f32; 4] {
        let p = t.boxed.padding;
        [
            (t.x - self.xs[leaf.col] + p.left).max(0.0),
            (t.y - self.ys[leaf.row] + p.top).max(0.0),
            (self.xs[leaf.col + leaf.cols] - t.x - t.w + p.right).max(0.0),
            (self.ys[leaf.row + leaf.rows] - t.y - t.h + p.bottom).max(0.0),
        ]
    }
}

/// The tables of a slide, and the texts and frames that are in them or over them (by address):
/// they are not drawn with the other shapes of the slide.
#[derive(Default)]
pub(super) struct Tables<'a> {
    pub tables: Vec<Table<'a>>,
    pub taken: HashSet<usize>,
}

pub(super) fn text_key(t: &CellInfo) -> usize {
    t as *const CellInfo as usize
}

pub(super) fn frame_key(e: &ElementInfo) -> usize {
    e as *const ElementInfo as usize
}

/// What the template says of the texts of a page, by address: each mark is before its text.
fn text_marks(items: &[PrintItem]) -> HashMap<usize, TableMark> {
    let mut out = HashMap::new();
    let mut waiting = None;
    for item in items {
        match item {
            PrintItem::Link(l) => {
                if let Some(mark) = office::table_mark(l) {
                    waiting = Some((mark, l));
                }
            }
            PrintItem::Cell(c, _) => {
                if let Some((mark, l)) = waiting.take() {
                    if (l.x, l.y, l.w, l.h) == (c.x, c.y, c.w, c.h) {
                        out.insert(text_key(c), mark);
                    }
                }
            }
            PrintItem::Element(_) => waiting = None,
            _ => {}
        }
    }
    out
}

/// What the template says of a frame: the mark is the first thing in it.
fn frame_mark(drawn: &[PrintItem]) -> Option<TableMark> {
    match drawn.first() {
        Some(PrintItem::Link(l)) => office::table_mark(l),
        _ => None,
    }
}

fn is_cell(tag: Option<Tag>) -> bool {
    matches!(tag, Some(Tag::HeaderCell | Tag::RowHeaderCell | Tag::DataCell))
}

/// A frame holding a table component or crosstab (on the pages after its first, only its cells
/// say so).
fn holds_table(e: &ElementInfo, children: &[Node<'_>]) -> bool {
    e.tag == Some(Tag::Table)
        || children.iter().any(|n| matches!(&n.what, What::Shape(c, ..) if matches!(c.shape, Shape::Frame) && is_cell(c.tag)))
}

fn for_notes(t: &CellInfo) -> bool {
    t.hints.as_ref().is_some_and(|h| h.notes)
}

/// A text that a cell can hold: not for the notes, nor upside down (cells cannot be turned so).
fn can_be_cell(t: &CellInfo) -> bool {
    !for_notes(t) && t.rotation != Rotation::UpsideDown && t.w > 0.0 && t.h > 0.0
}

/// The tables of a page. `detected`: look for those the template says nothing of.
pub(super) fn find<'a>(nodes: &'a [Node<'a>], items: &[PrintItem], detected: bool) -> Tables<'a> {
    let marked = |i: &PrintItem| matches!(i, PrintItem::Link(l) if office::table_mark(l).is_some());
    if !detected && !items.iter().any(marked) {
        return Tables::default();
    }
    let marks = text_marks(items);
    let mut s = Scan { marks, detected, parts: Vec::new(), free: Vec::new(), found: Tables::default() };
    s.page(nodes, None);
    s.parts();
    if detected {
        s.detect();
    }
    s.found
}

struct Scan<'a> {
    marks: HashMap<usize, TableMark>,
    detected: bool,
    /// The texts and frames that are rows of a table, by the template.
    parts: Vec<&'a Node<'a>>,
    /// The texts the template says nothing of.
    free: Vec<(&'a Node<'a>, &'a CellInfo)>,
    found: Tables<'a>,
}

impl<'a> Scan<'a> {
    fn page(&mut self, nodes: &'a [Node<'a>], within: Option<TableMark>) {
        for node in nodes {
            match &node.what {
                What::Text(t) if can_be_cell(t) => match self.marks.get(&text_key(t)).copied().or(within) {
                    Some(TableMark::No) => {}
                    Some(_) => self.parts.push(node),
                    None => self.free.push((node, t)),
                },
                What::Shape(e, children, drawn) if matches!(e.shape, Shape::Frame) => {
                    let mark = frame_mark(drawn).or(within);
                    let table = holds_table(e, children);
                    match mark {
                        Some(TableMark::No) => self.page(children, mark),
                        Some(TableMark::Part) if !table => self.parts.push(node),
                        None if !(table && self.detected) => self.page(children, None),
                        _ => {
                            // One text alone is only a table when the template says so.
                            if !self.region(&[node], if mark.is_some() { 1 } else { 2 }) {
                                self.page(children, Some(TableMark::No));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Makes one table of some texts and frames; false when they are not one, or have less than
    /// `least` texts.
    fn region(&mut self, nodes: &[&'a Node<'a>], least: usize) -> bool {
        let mut g = Gathered::default();
        for node in nodes {
            g.add(node, &self.marks, false);
        }
        if g.leaves.iter().filter(|l| l.text.is_some()).count() < least {
            return false;
        }
        let over = g.over.clone();
        let taken = std::mem::take(&mut g.frames);
        let Some(table) = build(g) else { return false };
        // Frames in it that are said not to be tables may hold some.
        for node in over {
            if let What::Shape(e, children, _) = &node.what {
                if matches!(e.shape, Shape::Frame) {
                    self.page(children, Some(TableMark::No));
                }
            }
        }
        self.found.taken.extend(taken);
        self.keep(table);
        true
    }

    fn keep(&mut self, table: Table<'a>) {
        self.found.taken.extend(table.leaves.iter().filter_map(|l| l.text).map(|(_, t)| text_key(t)));
        self.found.taken.extend(table.over.iter().filter_map(|n| match &n.what {
            What::Text(t) => Some(text_key(t)),
            What::Shape(..) => None,
        }));
        self.found.tables.push(table);
    }

    /// The marked rows, those that follow each other in one table: a text of the page that is
    /// not marked between them, or a gap taller than a row and a half, ends it.
    fn parts(&mut self) {
        let mut parts = std::mem::take(&mut self.parts);
        parts.sort_by_key(|n| (n.y, n.x));
        let mut others: Vec<i32> = self.free.iter().map(|(n, _)| n.y).collect();
        others.sort_unstable();
        let mut run: Vec<&'a Node<'a>> = Vec::new();
        let (mut bottom, mut height) = (0, 0);
        for node in parts {
            if !run.is_empty() {
                let between = others.partition_point(|y| *y < bottom - 1);
                let split = others.get(between).is_some_and(|y| *y < node.y);
                if split || (node.y - bottom) as f32 > height as f32 * ROW_GAP_LIMIT {
                    self.region(&std::mem::take(&mut run), 1);
                }
            }
            if run.is_empty() {
                bottom = node.y;
            }
            if node.y + node.h >= bottom {
                bottom = node.y + node.h;
                height = node.h;
            }
            run.push(node);
        }
        if !run.is_empty() {
            self.region(&run, 1);
        }
    }

    fn detect(&mut self) {
        let free = std::mem::take(&mut self.free);
        let nodes: HashMap<usize, &'a Node<'a>> = free.iter().map(|(n, t)| (text_key(t), *n)).collect();
        let lines = office::lines(free.into_iter().map(|(_, t)| t).collect());
        for rows in detect(&lines) {
            let mut g = Gathered::default();
            for t in lines[rows].iter().flat_map(|l| &l.cells) {
                if let Some(node) = nodes.get(&text_key(t)) {
                    g.text(node, t);
                }
            }
            // Texts on top of each other are not cells.
            if let Some(table) = build(g).filter(|t| t.over.is_empty()) {
                self.keep(table);
            }
        }
    }
}

/// The cells of a table and what is drawn behind and around them, before its grid.
#[derive(Default)]
struct Gathered<'a> {
    leaves: Vec<Leaf<'a>>,
    /// Backgrounds, those in front last, and borders, those drawn over the others last.
    fills: Vec<(Area, Color)>,
    borders: Vec<(Area, Sides)>,
    over: Vec<&'a Node<'a>>,
    /// The frames the table takes the place of.
    frames: Vec<usize>,
}

fn area(x: f32, y: f32, w: f32, h: f32) -> Area {
    [x, y, x + w, y + h]
}

fn overlap(a: &Area, b: &Area, axis: usize) -> f32 {
    a[axis + 2].min(b[axis + 2]) - a[axis].max(b[axis])
}

impl<'a> Gathered<'a> {
    /// `inside`: in a frame the table takes the place of, so what is not in the table is left
    /// for it to draw.
    fn add(&mut self, node: &'a Node<'a>, marks: &HashMap<usize, TableMark>, inside: bool) {
        match &node.what {
            What::Text(t) => {
                if can_be_cell(t) && marks.get(&text_key(t)) != Some(&TableMark::No) {
                    self.text(node, t);
                } else if inside && !for_notes(t) {
                    self.over.push(node);
                }
            }
            What::Shape(e, children, drawn) if matches!(e.shape, Shape::Frame) => {
                if inside && frame_mark(drawn) == Some(TableMark::No) {
                    self.over.push(node);
                    return;
                }
                self.frames.push(frame_key(e));
                let own = area(e.x, e.y, e.w, e.h);
                if let Some(back) = e.back {
                    self.fills.push((own, back));
                }
                let first = self.leaves.len();
                for child in children {
                    self.add(child, marks, true);
                }
                let boxed = e.boxed.as_ref().map(sides).filter(|b| b.iter().any(|p| p.width > 0.0));
                if first == self.leaves.len() && is_cell(e.tag) {
                    self.leaves.push(Leaf::new(None, own, false, e.tag));
                }
                let cell = is_cell(e.tag);
                fill_frame(&mut self.leaves[first..], own, cell);
                if let ([one], true) = (&mut self.leaves[first..], cell) {
                    one.solid = own;
                }
                for leaf in &mut self.leaves[first..] {
                    // The frames around this one do not make its cells any larger.
                    if cell || e.back.is_some() || boxed.is_some() {
                        leaf.drawn = true;
                        leaf.bounds = [leaf.bounds[0].max(own[0]), leaf.bounds[1].max(own[1])];
                    }
                    leaf.tag = leaf.tag.or(e.tag.filter(|_| cell));
                }
                if let Some(b) = boxed {
                    self.borders.push((own, b));
                }
            }
            _ if inside => self.over.push(node),
            _ => {}
        }
    }

    fn text(&mut self, node: &'a Node<'a>, t: &'a CellInfo) {
        let own = area(t.x, t.y, t.w, t.h);
        if let Some(back) = t.back {
            self.fills.push((own, back));
        }
        let pens = sides(&t.boxed);
        let boxed = pens.iter().any(|p| p.width > 0.0);
        if boxed {
            self.borders.push((own, pens));
        }
        self.leaves.push(Leaf::new(Some((node, t)), own, boxed || t.back.is_some(), t.tag));
    }
}

impl<'a> Leaf<'a> {
    fn new(text: Option<(&'a Node<'a>, &'a CellInfo)>, area: Area, drawn: bool, tag: Option<Tag>) -> Leaf<'a> {
        let bounds = if drawn { [area[0], area[1]] } else { [f32::MIN; 2] };
        Leaf { text, area, solid: area, drawn, bounds, tag, col: 0, row: 0, cols: 0, rows: 0 }
    }
}

/// Makes the texts of a frame reach its edges, where no other text is between: a cell of a
/// table component or crosstab (`cell`) is one cell of the table wherever its text is in it, and so
/// is another frame whose text is close to its edges.
fn fill_frame(leaves: &mut [Leaf<'_>], frame: Area, cell: bool) {
    if leaves.len() > CROWD {
        return;
    }
    for i in 0..leaves.len() {
        if leaves[i].drawn {
            continue;
        }
        for axis in [0, 1] {
            let me = leaves[i].area;
            let beside = |other: &Leaf<'_>| overlap(&other.area, &me, 1 - axis) > TOLERANCE;
            let others = || leaves.iter().enumerate().filter(|(j, o)| *j != i && beside(o)).map(|(_, o)| o.area);
            let before = others().any(|o| o[axis] < me[axis]);
            let after = others().map(|o| o[axis]).filter(|v| *v > me[axis]).fold(frame[axis + 2], f32::min);
            let near = |from: f32, to: f32| cell || (from - to).abs() <= INSET_LIMIT;
            let start = if !before && near(me[axis], frame[axis]) { frame[axis].min(me[axis]) } else { me[axis] };
            let end = if near(me[axis + 2], after) { after.max(me[axis + 2]) } else { me[axis + 2] };
            leaves[i].area[axis] = start;
            leaves[i].area[axis + 2] = end;
        }
    }
}

/// Texts side by side, or one under the other, that overlap a little (a box larger than its
/// column or its row): the first one ends where the next one starts.
fn part_neighbors(leaves: &mut [Leaf<'_>]) {
    let mut order: Vec<usize> = (0..leaves.len()).collect();
    order.sort_by(|&a, &b| leaves[a].area[1].total_cmp(&leaves[b].area[1]));
    let mut open: Vec<usize> = Vec::new();
    for i in order {
        let top = leaves[i].area[1];
        open.retain(|&j| leaves[j].area[3] > top);
        for &j in &open {
            for axis in [0, 1] {
                let (a, b) = if leaves[i].area[axis] < leaves[j].area[axis] { (i, j) } else { (j, i) };
                let (first, next) = (leaves[a].area, leaves[b].area);
                if overlap(&first, &next, 0).min(overlap(&first, &next, 1)) <= 0.0 {
                    break;
                }
                let over = first[axis + 2] - next[axis];
                if next[axis] > first[axis] + TOLERANCE && over <= (first[axis + 2] - first[axis]) * OVERLAP_LIMIT {
                    leaves[a].area[axis + 2] = next[axis];
                }
            }
        }
        open.push(i);
    }
}

/// Texts that start a little after others above or below them (a heading set in a few points
/// from its column) start where they do, so they make no thin column of their own; so do the
/// rows. Only where that room is empty, and for all the texts that start there or for none.
fn align_starts(leaves: &mut [Leaf<'_>], axis: usize) {
    if leaves.len() > ALIGNED_LIMIT {
        return;
    }
    let mut order: Vec<usize> = (0..leaves.len()).collect();
    order.sort_by(|&a, &b| leaves[a].area[axis].total_cmp(&leaves[b].area[axis]));
    let mut before: Option<f32> = None;
    let mut i = 0;
    while i < order.len() {
        let start = leaves[order[i]].area[axis];
        let count = order[i..].iter().take_while(|&&k| leaves[k].area[axis] - start <= TOLERANCE).count();
        let group = &order[i..i + count];
        i += count;
        let Some(to) = before.filter(|to| start - to <= INSET_LIMIT) else {
            before = Some(start);
            continue;
        };
        let free = group.iter().all(|&k| {
            let me = &leaves[k];
            let mut room = me.area;
            (room[axis], room[axis + 2]) = (to, me.area[axis]);
            me.text.is_some()
                && start - to <= (me.solid[axis + 2] - me.solid[axis]) * OFFSET_LIMIT
                && me.bounds[axis] <= to + 0.001
                && leaves.iter().enumerate().all(|(j, o)| {
                    j == k || overlap(&o.solid, &room, axis) <= TOLERANCE || overlap(&o.solid, &me.area, 1 - axis) <= TOLERANCE
                })
        });
        if !free {
            before = Some(start);
            continue;
        }
        for &k in group {
            let me = leaves[k].area;
            for (j, other) in leaves.iter_mut().enumerate() {
                let o = other.area;
                if j != k && o[axis] < to && o[axis + 2] > to && overlap(&o, &me, 1 - axis) > TOLERANCE {
                    other.area[axis + 2] = to;
                }
            }
            leaves[k].area[axis] = to;
        }
    }
}

/// The sorted edges with those closer than [`TOLERANCE`] to the first of them left out.
fn cuts(mut edges: Vec<f32>) -> Vec<f32> {
    edges.sort_by(f32::total_cmp);
    let mut out: Vec<f32> = Vec::new();
    for e in edges {
        if out.last().is_none_or(|l| e - l > TOLERANCE) {
            out.push(e);
        }
    }
    out
}

/// The cut an edge is at.
fn at(cuts: &[f32], edge: f32) -> usize {
    cuts.partition_point(|c| *c <= edge + 0.001).saturating_sub(1)
}

/// The cells between two edges: from the cut of the first to the one the second reaches.
fn span(cuts: &[f32], start: f32, end: f32) -> (usize, usize) {
    let to = cuts.partition_point(|c| *c < end - TOLERANCE).min(cuts.len() - 1);
    (at(cuts, start), to)
}

fn build(g: Gathered<'_>) -> Option<Table<'_>> {
    let Gathered { mut leaves, fills, borders, mut over, .. } = g;
    align_starts(&mut leaves, 0);
    align_starts(&mut leaves, 1);
    part_neighbors(&mut leaves);
    let edges = |axis: usize| -> Option<Vec<f32>> {
        let mut e: Vec<f32> = leaves.iter().map(|l| l.area[axis]).collect();
        e.extend(leaves.iter().filter(|l| l.drawn).map(|l| l.area[axis + 2]));
        e.extend(fills.iter().map(|(a, _)| a).chain(borders.iter().map(|(a, _)| a)).flat_map(|a| [a[axis], a[axis + 2]]));
        // The far edge, unless one already there is it.
        let end = leaves.iter().map(|l| l.area[axis + 2]).reduce(f32::max)?;
        if e.iter().all(|v| *v < end - TOLERANCE) {
            e.push(end);
        }
        let c = cuts(e);
        (c.len() >= 2 && c.iter().all(|v| v.is_finite())).then_some(c)
    };
    let (xs, ys) = (edges(0)?, edges(1)?);
    let (n, m) = (xs.len() - 1, ys.len() - 1);
    if n.checked_mul(m)? > leaves.len() * SLOTS_PER_TEXT + SPARE_SLOTS {
        return None;
    }
    let mut owner: Vec<Option<usize>> = vec![None; n * m];
    let mut placed: Vec<Leaf<'_>> = Vec::with_capacity(leaves.len());
    for mut leaf in leaves {
        let (c1, c2) = span(&xs, leaf.area[0], leaf.area[2]);
        let (r1, r2) = span(&ys, leaf.area[1], leaf.area[3]);
        let free = c1 < c2 && r1 < r2 && (r1..r2).all(|r| owner[r * n + c1..r * n + c2].iter().all(Option::is_none));
        if !free {
            over.extend(leaf.text.map(|(node, _)| node));
            continue;
        }
        for r in r1..r2 {
            owner[r * n + c1..r * n + c2].fill(Some(placed.len()));
        }
        (leaf.col, leaf.row, leaf.cols, leaf.rows) = (c1, r1, c2 - c1, r2 - r1);
        placed.push(leaf);
    }
    let mut fill = vec![None; n * m];
    for (a, color) in &fills {
        let ((c1, c2), (r1, r2)) = (span(&xs, a[0], a[2]), span(&ys, a[1], a[3]));
        for r in r1..r2 {
            fill[r * n + c1.min(c2)..r * n + c2].fill(Some(*color));
        }
    }
    let mut vertical = vec![NO_PEN; (n + 1) * m];
    let mut horizontal = vec![NO_PEN; n * (m + 1)];
    // Where two cells meet the one drawn last is seen, unless the other is thicker.
    let draw = |at: &mut Pen, pen: Pen| {
        if pen.width > 0.0 && pen.width >= at.width {
            *at = pen;
        }
    };
    for (a, [top, left, bottom, right]) in &borders {
        let ((c1, c2), (r1, r2)) = (span(&xs, a[0], a[2]), span(&ys, a[1], a[3]));
        for r in r1..r2 {
            draw(&mut vertical[r * (n + 1) + c1], *left);
            draw(&mut vertical[r * (n + 1) + c2], *right);
        }
        for c in c1..c2 {
            draw(&mut horizontal[r1 * n + c], *top);
            draw(&mut horizontal[r2 * n + c], *bottom);
        }
    }
    let mut table =
        Table { xs, ys, leaves: placed, owner, fill, vertical, horizontal, header_row: false, header_column: false, over };
    table.header_row = header_row(&table);
    table.header_column = m > 1
        && (0..m).any(|r| table.leaf(r, 0).is_some_and(|l| l.tag == Some(Tag::RowHeaderCell)))
        && (0..m).all(|r| table.leaf(r, 0).is_none_or(|l| matches!(l.tag, Some(Tag::RowHeaderCell | Tag::HeaderCell))));
    Some(table)
}

/// Whether the first row names the columns: its cells are column headings, or it is the only
/// one all in bold.
fn header_row(table: &Table<'_>) -> bool {
    let row = |r: usize| (0..table.columns()).filter_map(move |c| table.leaf(r, c));
    if row(0).any(|l| l.tag == Some(Tag::HeaderCell)) {
        return true;
    }
    let bold = |l: &Leaf<'_>| l.text.is_none_or(|(_, t)| t.font.bold);
    let next = table.leaves.iter().filter(|l| l.row == 0).map(|l| l.rows).max().unwrap_or(1);
    next < table.rows() && row(0).all(bold) && !row(next).all(bold)
}

/// The lines of a page that are the rows of tables.
///
/// Two lines or more with the same columns are the body of one; the lines of headings above it
/// and of totals under and between its rows are in it when their edges are its columns'. They
/// are a table when they look like one ([`looks_like_table`]).
fn detect(lines: &[TextLine<'_>]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut free = 0;
    let mut i = 0;
    while i + 1 < lines.len() {
        let mut columns: Vec<(f32, f32)> = lines[i].cells.iter().map(|c| (c.x, c.x + c.w)).collect();
        let alike = |columns: &[(f32, f32)], l: &TextLine<'_>| {
            l.cells.len() == columns.len() && l.cells.iter().zip(columns).all(|(c, (x, _))| (c.x - x).abs() <= TOLERANCE)
        };
        let near = |a: usize, b: usize, limit: f32| lines[b].top - lines[a].bottom <= (lines[a].bottom - lines[a].top) * limit;
        if columns.len() < 2 || !alike(&columns, &lines[i + 1]) || !near(i, i + 1, ROW_GAP_LIMIT) {
            i += 1;
            continue;
        }
        let mut body = vec![&lines[i]];
        let mut end = i + 1;
        while end < lines.len() {
            if alike(&columns, &lines[end]) && near(end - 1, end, ROW_GAP_LIMIT) {
                for (c, (_, right)) in lines[end].cells.iter().zip(&mut columns) {
                    *right = right.max(c.x + c.w);
                }
                body.push(&lines[end]);
            } else if !(near(end - 1, end, EDGE_GAP_LIMIT) && total_line(&lines[end]) && on_columns(&columns, &lines[end])) {
                break;
            }
            end += 1;
        }
        let mut start = i;
        while start > free
            && near(start - 1, start, EDGE_GAP_LIMIT)
            && heading_line(&lines[start - 1])
            && on_columns(&columns, &lines[start - 1])
        {
            start -= 1;
        }
        if looks_like_table(&body, start < i) {
            out.push(start..end);
            free = end;
        }
        i = end;
    }
    out
}

/// Whether each text of a line starts where a column does and ends where one does.
fn on_columns(columns: &[(f32, f32)], line: &TextLine<'_>) -> bool {
    line.cells.iter().all(|c| {
        let end = c.x + c.w;
        let Some(first) = columns.iter().position(|(x, _)| (c.x - x).abs() <= TOLERANCE) else { return false };
        (first..columns.len()).any(|k| {
            let next = columns.get(k + 1).map_or(columns[k].1, |(x, _)| *x);
            (k == first || end >= columns[k].1 - TOLERANCE) && end <= next + TOLERANCE
        })
    })
}

fn is_drawn(t: &CellInfo) -> bool {
    t.back.is_some() || sides(&t.boxed).iter().any(|p| p.width > 0.0)
}

fn is_heading(t: &CellInfo) -> bool {
    matches!(t.tag, Some(Tag::Heading(_)))
}

/// A line of column headings over a table that does not have its columns.
fn heading_line(line: &TextLine<'_>) -> bool {
    let named = |t: &CellInfo| (t.font.bold || t.tag == Some(Tag::HeaderCell) || is_drawn(t)) && !is_label(&t.text);
    let several = line.cells.len() > 1 || line.cells.iter().all(|t| is_drawn(t));
    several && line.cells.iter().all(|t| named(t) && !is_heading(t))
}

/// A line of totals under a table or between its rows.
fn total_line(line: &TextLine<'_>) -> bool {
    if line.cells.iter().any(|t| is_heading(t)) {
        return false;
    }
    match line.cells.as_slice() {
        [one] => is_drawn(one),
        cells => cells.iter().any(|t| is_drawn(t) || t.font.bold || t.number.is_some()),
    }
}

/// The name of a value, before it: `Date:`.
fn is_label(text: &str) -> bool {
    text.trim_end().ends_with([':', '\u{FF1A}'])
}

/// What comes before an item of a list: a bullet, `1.`, `a)`.
fn is_bullet(text: &str) -> bool {
    const BULLETS: &str = "•◦▪▫●○■□‣⁃·–—-*✓✔➢➤►";
    let text = text.trim();
    match text.strip_suffix(['.', ')']) {
        Some(n) => {
            !n.is_empty()
                && (n.chars().all(|c| c.is_ascii_digit()) || (n.chars().count() == 1 && n.chars().all(char::is_alphabetic)))
        }
        None => text.chars().all(|c| BULLETS.contains(c)),
    }
}

/// An amount, a percentage or a date: nearly only digits.
fn is_figure(t: &CellInfo) -> bool {
    let digits = t.text.chars().filter(char::is_ascii_digit).count();
    let letters = t.text.chars().filter(|c| c.is_alphabetic()).count();
    t.number.is_some() || (digits > letters && letters <= 3)
}

/// Whether rows of texts with the same columns are a table, and not texts that are only
/// aligned: a form's labels and values, bullets and their texts, two addresses side by side.
/// `headed`: there is a line of headings over them.
fn looks_like_table(rows: &[&TextLine<'_>], headed: bool) -> bool {
    let columns = rows[0].cells.len();
    let cells = || rows.iter().flat_map(|r| r.cells.iter());
    if rows[0].cells.iter().any(|t| t.tag == Some(Tag::HeaderCell))
        || cells().filter(|t| is_drawn(t)).count() * 2 >= cells().count()
    {
        return true;
    }
    let column = |c: usize| rows.iter().map(move |r| r.cells[c]);
    let labels = |c: usize| {
        let mut texts = column(c).filter(|t| !t.text.trim().is_empty()).peekable();
        texts.peek().is_some() && texts.all(|t| is_label(&t.text))
    };
    let bold = |c: usize| column(c).all(|t| t.font.bold);
    if (0..columns - 1).any(labels) || column(0).all(|t| is_bullet(&t.text)) {
        return false;
    }
    let named = rows[0].cells.iter().all(|t| t.font.bold) && !rows[1].cells.iter().all(|t| t.font.bold);
    let body = usize::from(named);
    let figures = |c: usize| {
        column(c).skip(body).all(|t| t.number.is_some())
            || (rows.len() >= FIGURE_ROWS && column(c).skip(body).all(|t| t.halign == HAlign::Right || is_figure(t)))
    };
    if headed || (1..columns).any(figures) {
        return true;
    }
    // Two texts in bold over two that are not may be a letterhead.
    if named && (rows.len() > 2 || columns > 2) {
        return true;
    }
    // The names of a form's values are often in bold instead.
    if columns == 2 {
        return rows.len() >= PLAIN_ROWS_OF_TWO && !(bold(0) && !bold(1));
    }
    rows.len() >= PLAIN_ROWS
}
