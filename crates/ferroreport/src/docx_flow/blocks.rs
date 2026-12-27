//! How a page reads as a document: its elements as paragraphs, tables, pictures and rules, top
//! to bottom.
//!
//! The elements are cut into strips where nothing crosses from one to the next, and each strip
//! into cells where there is room between its elements. Strips of several cells in a row are a
//! table, on columns where their cells start; so are texts alone on a line between them (the
//! heading of a group), which take the columns under them. A frame or a rectangle around one
//! line is the borders and the background of its cells; around more, it is a table of one cell
//! with a document of its own inside. Lines are the borders of the row they run along, or a
//! rule between paragraphs.
//!
//! @author Cristian Encarnacion

use crate::fonts::FontSet;
use crate::grid::{sides, Node, Sides, What, NO_PEN};
use crate::model::{Color, HAlign, Pen, Rotation, Tag, VAlign};
use crate::office;
use crate::paragraph::TextParagraph;
use crate::print::{CellInfo, ElementInfo, PrintItem, Shape};

/// How far apart two edges may be and still be the same column (points).
pub(super) const COLUMN_TOLERANCE: f32 = 3.0;
/// How far an element may stick out of a frame or rectangle and still be in it (points).
const INSIDE_TOLERANCE: f32 = 1.5;
/// How far a line may be from the row it is a border of (points).
const LINE_REACH: f32 = 6.0;
/// The thickest rectangle that is drawn as a line (points).
const THIN: f32 = 3.0;
/// The most a gap between two rows of a table may be, in heights of the taller of them.
const ROW_GAP_LIMIT: f32 = 1.5;
/// The tallest a row whose cells hold more than a text may be to go in a table with others
/// (points).
const TALLEST_ROW: f32 = 144.0;
/// The most lines alone in a row that a table takes in between its rows.
const LONE_ROWS: usize = 6;
/// The most lines a text alone on its line may have to be a row of the table around it.
const LONE_LINES: usize = 3;
/// The least room between two texts on a line for a tab between them (points).
const TAB_ROOM: f32 = 8.0;
/// The most columns of a table (Word's limit is 63).
const MAX_COLUMNS: usize = 60;
/// How much of the page a frame may take and still be a table of one cell, which has to
/// break across pages inside that cell when it is taller.
const TALLEST_BOX: f32 = 0.75;

/// The background and borders (top, left, bottom, right) of something.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Look {
    pub back: Option<Color>,
    pub pens: Sides,
}

impl Look {
    pub const NONE: Look = Look { back: None, pens: [NO_PEN; 4] };

    pub fn bordered(&self) -> bool {
        self.pens.iter().any(|p| p.width > 0.0)
    }

    pub fn visible(&self) -> bool {
        self.back.is_some() || self.bordered()
    }

    /// This look, with `under` where it has none.
    fn over(mut self, under: &Look) -> Look {
        self.back = self.back.or(under.back);
        for (p, u) in self.pens.iter_mut().zip(&under.pens) {
            if p.width <= 0.0 {
                *p = *u;
            }
        }
        self
    }
}

/// How a text was laid out: its lines, and where they are.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Measure {
    pub lines: usize,
    /// The widths of the lines added up.
    pub width: f32,
    /// The height of the tallest line, and of all of them.
    pub line: f32,
    pub height: f32,
    /// How far apart the baselines of its lines are, when it has several.
    pub pitch: Option<f32>,
    /// The left and right ends of the lines.
    pub ink: Option<(f32, f32)>,
}

impl Measure {
    fn of(item: &PrintItem, fonts: &FontSet) -> Measure {
        let mut m = Measure::default();
        m.add(item, fonts);
        m
    }

    fn add(&mut self, item: &PrintItem, fonts: &FontSet) {
        match item {
            PrintItem::Text(t) => {
                let line = fonts.face(t.face).line_height(t.size);
                if let ([first, .., last], true) = (&t.lines[..], self.lines == 0) {
                    // Line spacing is in where the lines are.
                    let pitch = (last.baseline - first.baseline) / (t.lines.len() - 1) as f32;
                    self.pitch = Some(pitch).filter(|p| *p > 0.0);
                    self.height += (pitch - line) * (t.lines.len() - 1) as f32;
                }
                for l in &t.lines {
                    // The runs of a styled line are lines at the same height.
                    self.lines += 1;
                    self.width += l.width;
                    self.line = self.line.max(line);
                    self.height += line;
                    if l.width > 0.0 {
                        let (a, b) = self.ink.unwrap_or((l.x, l.x + l.width));
                        self.ink = Some((a.min(l.x), b.max(l.x + l.width)));
                    }
                }
            }
            PrintItem::Group(items) | PrintItem::Paragraphs(_, items) => {
                let mut baselines: Vec<(f32, f32)> = Vec::new();
                for item in items {
                    let mut part = Measure::default();
                    part.add(item, fonts);
                    self.width += part.width;
                    self.line = self.line.max(part.line);
                    self.ink = match (self.ink, part.ink) {
                        (Some((a, b)), Some((c, d))) => Some((a.min(c), b.max(d))),
                        (a, b) => a.or(b),
                    };
                    lines_of(item, part.line, &mut baselines);
                }
                baselines.sort_by(|a, b| a.0.total_cmp(&b.0));
                baselines.dedup_by(|b, a| {
                    let same = (a.0 - b.0).abs() < 1.0;
                    if same {
                        a.1 = a.1.max(b.1);
                    }
                    same
                });
                if let [first, .., last] = &baselines[..] {
                    self.pitch = Some((last.0 - first.0) / (baselines.len() - 1) as f32);
                }
                self.lines += baselines.len();
                self.height += baselines.iter().map(|b| b.1).sum::<f32>();
            }
            PrintItem::Transform(_, items) => {
                for item in items {
                    self.add(item, fonts);
                }
                self.ink = None;
            }
            PrintItem::Cell(_, inner) => self.add(inner, fonts),
            _ => {}
        }
    }
}

/// The baselines of the lines an item prints, each with its height.
fn lines_of(item: &PrintItem, height: f32, out: &mut Vec<(f32, f32)>) {
    match item {
        PrintItem::Text(t) => out.extend(t.lines.iter().map(|l| (l.baseline, height))),
        PrintItem::Group(items) | PrintItem::Paragraphs(_, items) => items.iter().for_each(|i| lines_of(i, height, out)),
        PrintItem::Cell(_, inner) => lines_of(inner, height, out),
        _ => {}
    }
}

/// A text of the report.
#[derive(Debug, Clone, Copy)]
pub(super) struct TextRef<'a> {
    pub info: &'a CellInfo,
    pub paragraph: Option<&'a TextParagraph>,
    pub measure: Measure,
}

impl TextRef<'_> {
    pub fn is_empty(&self) -> bool {
        self.info.text.trim().is_empty()
    }

    fn turned(&self) -> bool {
        matches!(self.info.rotation, Rotation::Left | Rotation::Right)
    }

    fn heading(&self) -> bool {
        matches!(self.info.tag, Some(Tag::Heading(_)))
    }

    /// Whether the text is a list, or several paragraphs: never a row of a table by itself.
    fn reads_alone(&self) -> bool {
        self.heading()
            || self.info.hints.as_ref().is_some_and(|h| h.list.is_some())
            || self.info.text.trim_end().contains('\n')
            || self.measure.lines > LONE_LINES
            || super::label(self.info.text.trim_start()).is_some()
    }
}

/// An element of the page, or a frame or rectangle with what is in it.
#[derive(Debug)]
pub(super) struct Atom<'a> {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub kind: Kind<'a>,
}

#[derive(Debug)]
pub(super) enum Kind<'a> {
    Text(TextRef<'a>, Look),
    Picture(&'a ElementInfo, &'a [PrintItem], Look),
    Box {
        look: Look,
        tag: Option<Tag>,
        inside: Vec<Atom<'a>>,
        /// A rectangle: what is printed on it is inside it.
        rectangle: bool,
    },
    Line(Pen),
}

/// What a page is measured with.
pub(super) struct Env<'f> {
    pub fonts: &'f FontSet,
    /// How far right the elements were filled (see [`super::bands`]).
    pub shift: f32,
    pub page_height: f32,
}

/// The elements of a page or frame.
pub(super) fn atoms<'a>(nodes: &[Node<'a>], env: &Env<'_>) -> Vec<Atom<'a>> {
    let mut out = Vec::new();
    collect(nodes, env, None, &mut out);
    out
}

fn collect<'a>(nodes: &[Node<'a>], env: &Env<'_>, under: Option<Color>, out: &mut Vec<Atom<'a>>) {
    let first = out.len();
    for n in nodes {
        match &n.what {
            What::Text(t) => {
                let measure = n.drawn.map(|d| Measure::of(d, env.fonts)).unwrap_or_default();
                let mut measure = measure;
                measure.ink = measure.ink.map(|(a, b)| (a - env.shift, b - env.shift));
                let look = Look { back: t.back.or(under), pens: sides(&t.boxed) };
                let text = TextRef { info: t, paragraph: n.paragraph, measure };
                let x0 = t.x - env.shift;
                out.push(Atom { x0, y0: t.y, x1: x0 + t.w, y1: t.y + t.h, kind: Kind::Text(text, look) });
            }
            What::Shape(e, children, drawn) => {
                let x0 = e.x - env.shift;
                let (x1, y0, y1) = (x0 + e.w, e.y, e.y + e.h);
                let kind = match &e.shape {
                    Shape::Frame => {
                        let look = Look { back: e.back, pens: e.boxed.as_ref().map_or([NO_PEN; 4], sides) };
                        if !look.visible() || e.h > env.page_height * TALLEST_BOX {
                            collect(children, env, look.back.or(under), out);
                            out.extend(outline(&look, [x0, y0, x1, y1]));
                            continue;
                        }
                        // An empty frame is a rectangle: what is printed on it is not in it.
                        let rectangle = children.is_empty();
                        Kind::Box { look, tag: e.tag, inside: atoms(children, env), rectangle }
                    }
                    Shape::Rectangle(pen) => {
                        let pen = pen.filter(|p| p.width > 0.0);
                        if e.w.min(e.h) <= THIN {
                            let color = e.back.or(pen.map(|p| p.color));
                            let Some(color) = color else { continue };
                            let style = pen.map_or(NO_PEN.style, |p| p.style);
                            Kind::Line(Pen { width: e.w.min(e.h).max(pen.map_or(0.0, |p| p.width)), color, style })
                        } else {
                            let look = Look { back: e.back, pens: [pen.unwrap_or(NO_PEN); 4] };
                            if !look.visible() {
                                continue;
                            }
                            Kind::Box { look, tag: None, inside: Vec::new(), rectangle: true }
                        }
                    }
                    // Only lines across or down the page: Word has no other in its text.
                    Shape::Line { pen, .. } if e.w.min(e.h) <= INSIDE_TOLERANCE && pen.width > 0.0 => Kind::Line(*pen),
                    Shape::Image { data: Some(_), .. } | Shape::Picture { .. } if e.w > 0.0 && e.h > 0.0 => {
                        let pens = e.boxed.as_ref().map_or([NO_PEN; 4], sides);
                        Kind::Picture(e, drawn, Look { back: e.back, pens })
                    }
                    _ => continue,
                };
                out.push(Atom { x0, y0, x1, y1, kind });
            }
        }
    }
    into_rectangles(out, first, env);
}

/// The borders of a frame too tall to be a table of one cell, as lines.
fn outline<'a>(look: &Look, [x0, y0, x1, y1]: [f32; 4]) -> impl Iterator<Item = Atom<'a>> {
    let ends = [(x0, y0, x1, y0), (x0, y0, x0, y1), (x0, y1, x1, y1), (x1, y0, x1, y1)];
    let pens = look.pens;
    ends.into_iter().zip(pens).filter(|(_, pen)| pen.width > 0.0).map(|((x0, y0, x1, y1), pen)| Atom {
        x0,
        y0,
        x1,
        y1,
        kind: Kind::Line(pen),
    })
}

/// Puts in each rectangle the elements printed on it, from those of `out` from `first` on.
fn into_rectangles(out: &mut Vec<Atom<'_>>, first: usize, env: &Env<'_>) {
    if !out[first..].iter().any(|a| matches!(a.kind, Kind::Box { rectangle: true, .. })) {
        return;
    }
    let mut slots: Vec<Option<Atom<'_>>> = out.drain(first..).map(Some).collect();
    let mut by_top: Vec<(f32, usize)> = slots.iter().enumerate().filter_map(|(i, a)| a.as_ref().map(|a| (a.y0, i))).collect();
    by_top.sort_by(|a, b| a.0.total_cmp(&b.0));
    for i in (0..slots.len()).rev() {
        let Some(Atom { x0, y0, x1, y1, kind: Kind::Box { look, rectangle: true, .. } }) = &slots[i] else { continue };
        let (x0, y0, x1, y1, look) = (*x0, *y0, *x1, *y1, *look);
        let from = by_top.partition_point(|(y, _)| *y < y0 - (y1 - y0));
        let mut found: Vec<usize> = by_top[from..]
            .iter()
            .take_while(|(y, _)| *y <= y1)
            .map(|(_, j)| *j)
            .filter(|&j| {
                j > i
                    && slots[j].as_ref().is_some_and(|a| {
                        // A text box may be taller than the band of color behind its line.
                        let shared = a.y1.min(y1) - a.y0.max(y0);
                        a.x0 >= x0 - INSIDE_TOLERANCE
                            && a.x1 <= x1 + INSIDE_TOLERANCE
                            && if a.y1 - a.y0 > THIN { shared > (a.y1 - a.y0) / 2.0 } else { a.y0 >= y0 && a.y1 <= y1 }
                    })
            })
            .collect();
        if y1 - y0 > env.page_height * TALLEST_BOX {
            // Too tall for a cell: its texts keep its background.
            slots[i] = None;
            if !found.is_empty() {
                slots.extend(outline(&look, [x0, y0, x1, y1]).map(Some));
            }
            for j in found {
                if let Some(Atom { kind: Kind::Text(_, own) | Kind::Box { look: own, .. }, .. }) = &mut slots[j] {
                    own.back = own.back.or(look.back);
                }
            }
            continue;
        }
        found.sort_unstable();
        let on_it: Vec<Atom<'_>> = found.into_iter().filter_map(|j| slots[j].take()).collect();
        if let Some(Atom { kind: Kind::Box { inside, .. }, .. }) = &mut slots[i] {
            inside.extend(on_it);
        }
    }
    out.extend(slots.into_iter().flatten());
}

/// What a cell of a table holds.
#[derive(Debug)]
pub(super) enum Content<'a> {
    Empty,
    /// A text and the box it is printed in.
    Text(TextRef<'a>, [f32; 4]),
    Picture(&'a ElementInfo, &'a [PrintItem]),
    Blocks(Vec<Block<'a>>),
}

#[derive(Debug)]
pub(super) struct Cell<'a> {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub look: Look,
    pub tag: Option<Tag>,
    pub span: RowSpan,
    pub content: Content<'a>,
}

/// Whether a cell takes several rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowSpan {
    One,
    /// It starts here and goes on in the rows below.
    First,
    /// It started in a row above.
    Rest,
}

impl Cell<'_> {
    fn blank(&self) -> bool {
        !self.look.visible()
            && match &self.content {
                Content::Empty => true,
                Content::Text(t, _) => t.is_empty(),
                _ => false,
            }
    }

    fn bold(&self) -> bool {
        matches!(&self.content, Content::Text(t, _) if t.info.font.bold)
    }

    fn header(&self) -> bool {
        let tag = match &self.content {
            Content::Text(t, _) => t.info.tag.or(self.tag),
            _ => self.tag,
        };
        matches!(tag, Some(Tag::HeaderCell))
    }
}

/// A line along part of a row: a border on the cells it runs along.
#[derive(Debug, Clone, Copy)]
pub(super) struct Edge {
    pub from: f32,
    pub to: f32,
    pub pen: Pen,
    /// The side of the cells: 0 top, 1 left (`from` is where it is), 2 bottom.
    pub side: usize,
}

/// A row of a table.
#[derive(Debug)]
pub(super) struct Row<'a> {
    pub y0: f32,
    pub y1: f32,
    pub cells: Vec<Cell<'a>>,
    pub edges: Vec<Edge>,
    /// The frame or rectangle around the row, and where it starts and ends.
    pub around: Option<(Look, f32, f32)>,
}

impl Row<'_> {
    fn plain(&self) -> bool {
        self.edges.is_empty() && self.around.is_none() && self.cells.iter().all(|c| !c.look.visible())
    }

    fn rule(&self) -> bool {
        self.cells.is_empty()
    }

    /// Nothing in its cells but texts and pictures.
    fn simple(&self) -> bool {
        !self.cells.iter().any(|c| matches!(c.content, Content::Blocks(_)))
    }

    /// Cells side by side: a row of a table.
    fn several(&self) -> bool {
        self.cells.len() > 1 && (self.simple() || self.y1 - self.y0 <= TALLEST_ROW)
    }

    /// One text that may be between the rows of a table, or a line.
    fn alone(&self) -> bool {
        self.rule() || matches!(&self.cells[..], [Cell { content: Content::Text(t, _), .. }] if !t.reads_alone())
    }

    /// One text with borders or a background: a table of one column when others follow.
    fn listed(&self) -> bool {
        !self.plain()
            && match &self.cells[..] {
                [Cell { content: Content::Text(t, _), .. }] => !t.heading(),
                [Cell { content: Content::Empty, .. }] => true,
                _ => false,
            }
    }
}

#[derive(Debug)]
pub(super) struct Table<'a> {
    /// Where the columns start, and where the last ends.
    pub cuts: Vec<f32>,
    pub rows: Vec<Row<'a>>,
    /// How many rows at the top are headings, repeated on each page.
    pub header_rows: usize,
}

/// A piece of the document.
#[derive(Debug)]
pub(super) enum Block<'a> {
    /// A text alone, with the box it is printed in.
    Text(TextRef<'a>, [f32; 4], Look),
    Picture(&'a ElementInfo, &'a [PrintItem], f32),
    /// A horizontal line: from, to, where, and its pen.
    Rule(f32, f32, f32, Pen),
    /// Short texts side by side on one line.
    Tabs(Row<'a>),
    Table(Table<'a>),
}

impl Block<'_> {
    /// The top of the block on the page.
    pub fn top(&self) -> f32 {
        match self {
            Block::Text(t, b, _) => text_extent(t, b).0,
            Block::Picture(e, ..) => e.y,
            Block::Rule(_, _, y, _) => *y,
            Block::Tabs(r) => r.cells.iter().map(cell_top).fold(f32::INFINITY, f32::min),
            Block::Table(t) => t.rows.first().map_or(0.0, |r| r.y0),
        }
    }

    pub fn bottom(&self) -> f32 {
        match self {
            Block::Text(t, b, _) => text_extent(t, b).1,
            Block::Picture(e, ..) => e.y + e.h,
            Block::Rule(_, _, y, _) => *y,
            Block::Tabs(r) => r
                .cells
                .iter()
                .filter_map(|c| match &c.content {
                    Content::Text(t, b) => Some(text_extent(t, b).1),
                    _ => None,
                })
                .fold(0.0, f32::max),
            Block::Table(t) => t.rows.last().map_or(0.0, |r| r.y1),
        }
    }
}

fn cell_top(c: &Cell<'_>) -> f32 {
    match &c.content {
        Content::Text(t, b) => text_extent(t, b).0,
        _ => c.y0,
    }
}

/// Where the lines of a text start and end in its box, by its vertical alignment.
pub(super) fn text_extent(t: &TextRef<'_>, b: &[f32; 4]) -> (f32, f32) {
    let p = t.info.boxed.padding;
    let (top, bottom) = (b[1] + p.top, b[3] - p.bottom);
    let h = t.measure.height.min((bottom - top).max(0.0));
    match t.info.valign {
        VAlign::Top => (top, top + h),
        VAlign::Middle => ((top + bottom - h) / 2.0, (top + bottom + h) / 2.0),
        VAlign::Bottom => (bottom - h, bottom),
    }
}

/// Elements that overlap vertically: a strip of the page.
struct Strip<'a> {
    y0: f32,
    y1: f32,
    atoms: Vec<Atom<'a>>,
    /// Lines between its elements.
    lines: Vec<Atom<'a>>,
}

/// A strip and the lines that are borders of its cells.
struct Unit<'a> {
    row: Row<'a>,
}

/// The blocks of the elements of a page or frame, in reading order.
pub(super) fn blocks<'a>(atoms: Vec<Atom<'a>>) -> Vec<Block<'a>> {
    let (lines, others): (Vec<_>, Vec<_>) = atoms.into_iter().partition(|a| matches!(a.kind, Kind::Line(_)));
    let mut strips = strips(others);
    let mut edges: Vec<Vec<Edge>> = strips.iter().map(|_| Vec::new()).collect();
    let mut rules = Vec::new();
    let (down, across): (Vec<_>, Vec<_>) = lines.into_iter().partition(|l| l.y1 - l.y0 > l.x1 - l.x0);
    for line in down.into_iter().chain(across) {
        place_line(line, &mut strips, &mut edges, &mut rules);
    }
    let mut units: Vec<Unit<'a>> = Vec::new();
    for (strip, edges) in strips.into_iter().zip(edges) {
        units.extend(rows_of(strip, edges).into_iter().map(|row| Unit { row }));
    }
    for (x0, x1, y, pen) in rules {
        let edge = Edge { from: x0, to: x1, pen, side: 2 };
        units.push(Unit { row: Row { y0: y, y1: y, cells: Vec::new(), edges: vec![edge], around: None } });
    }
    units.retain(|u| u.row.rule() || !u.row.edges.is_empty() || u.row.around.is_some() || u.row.cells.iter().any(|c| !c.blank()));
    units.sort_by(|a, b| a.row.y0.total_cmp(&b.row.y0));
    assemble(units)
}

fn strips<'a>(mut atoms: Vec<Atom<'a>>) -> Vec<Strip<'a>> {
    atoms.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    let mut out: Vec<Strip<'a>> = Vec::new();
    for a in atoms {
        if let Some(s) = out.last_mut() {
            let shared = s.y1.min(a.y1) - s.y0.max(a.y0);
            let least = (a.y1 - a.y0).min(s.y1 - s.y0);
            if shared > least / 2.0 {
                s.y1 = s.y1.max(a.y1);
                s.atoms.push(a);
                continue;
            }
        }
        out.push(Strip { y0: a.y0, y1: a.y1, atoms: vec![a], lines: Vec::new() });
    }
    out
}

/// Finds what a line belongs to: a border of the row it runs along, a line inside one of its
/// cells, or a rule of its own.
fn place_line<'a>(line: Atom<'a>, strips: &mut [Strip<'a>], edges: &mut [Vec<Edge>], rules: &mut Vec<(f32, f32, f32, Pen)>) {
    let Kind::Line(pen) = line.kind else { return };
    let (w, h) = (line.x1 - line.x0, line.y1 - line.y0);
    let several = |s: &Strip<'_>| s.atoms.len() > 1 || matches!(&s.atoms[0].kind, Kind::Box { inside, .. } if inside.len() > 1);
    if h > w {
        let from = strips.partition_point(|s| s.y1 <= line.y0);
        for (s, edges) in strips[from..].iter_mut().zip(&mut edges[from..]).take_while(|(s, _)| s.y0 < line.y1) {
            if s.y1.min(line.y1) - s.y0.max(line.y0) >= (s.y1 - s.y0) / 2.0 {
                let x = (line.x0 + line.x1) / 2.0;
                edges.push(Edge { from: x, to: x, pen, side: 1 });
            }
        }
        return;
    }
    let y = (line.y0 + line.y1) / 2.0;
    let next = strips.partition_point(|s| s.y0 < y);
    let edge = |side| Edge { from: line.x0, to: line.x1, pen, side };
    if let Some(i) = next.checked_sub(1).filter(|&i| y < strips[i].y1 - INSIDE_TOLERANCE) {
        // Across a strip: between the elements of one of its cells, or near an edge of them.
        let s = &mut strips[i];
        if (y - s.y0).min(s.y1 - y) > COLUMN_TOLERANCE {
            s.lines.push(Atom { kind: Kind::Line(pen), ..line });
        } else {
            edges[i].push(edge(if y - s.y0 < s.y1 - y { 0 } else { 2 }));
        }
        return;
    }
    let row = |i: usize| several(&strips[i]) || !edges[i].is_empty();
    let above = next.checked_sub(1).filter(|&i| row(i)).map(|i| (y - strips[i].y1, i, 2));
    let below = (next < strips.len() && row(next)).then(|| (strips[next].y0 - y, next, 0));
    let near = above.into_iter().chain(below).filter(|(d, ..)| *d <= LINE_REACH).min_by(|a, b| a.0.total_cmp(&b.0));
    match near {
        Some((_, i, side)) => edges[i].push(edge(side)),
        None => rules.push((line.x0, line.x1, y, pen)),
    }
}

/// Where an element prints something: the lines of a text without borders or background, the
/// box of anything else.
fn ink(a: &Atom<'_>) -> (f32, f32) {
    match &a.kind {
        Kind::Text(t, look) if !look.visible() && !t.turned() => match t.measure.ink {
            Some(ink) => ink,
            None if t.is_empty() => (a.x0, a.x0),
            None => (a.x0, a.x1),
        },
        _ => (a.x0, a.x1),
    }
}

/// The rows a strip makes: one, or one per element when they are on top of each other.
fn rows_of<'a>(mut strip: Strip<'a>, mut edges: Vec<Edge>) -> Vec<Row<'a>> {
    let (y0, y1) = (strip.y0, strip.y1);
    let row = |cells, edges, around| Row { y0, y1, cells, edges, around };
    if strip.atoms.len() == 1 {
        for line in std::mem::take(&mut strip.lines) {
            if let Kind::Line(pen) = line.kind {
                let side = if line.y0 - y0 < y1 - line.y1 { 0 } else { 2 };
                edges.push(Edge { from: line.x0, to: line.x1, pen, side });
            }
        }
        let atom = strip.atoms.pop().expect("one element");
        let (x0, x1) = (atom.x0, atom.x1);
        let cell = match atom.kind {
            Kind::Box { look, tag, inside, rectangle } if inside.len() > 1 => match one_row(inside) {
                // A frame around one line is the look of the line.
                Ok(mut inner) if inner.around.is_none() => {
                    (inner.y0, inner.y1) = (y0, y1);
                    inner.around = Some((look, x0, x1));
                    inner.edges.extend(edges);
                    return vec![inner];
                }
                Ok(inner) => boxed(x0, y0, x1, y1, look, tag, assemble(vec![Unit { row: inner }])),
                Err(inside) => {
                    let kind = Kind::Box { look, tag, inside, rectangle };
                    cell_of(Atom { x0, y0, x1, y1, kind })
                }
            },
            kind => cell_of(Atom { x0, y0, x1, y1, kind }),
        };
        return vec![row(vec![cell], edges, None)];
    }
    // Cut across: elements that share no room are cells side by side.
    let mut atoms = strip.atoms;
    atoms.sort_by(|a, b| ink(a).0.total_cmp(&ink(b).0).then(a.y0.total_cmp(&b.y0)));
    let mut columns: Vec<(f32, Vec<Atom<'a>>)> = Vec::new();
    for a in atoms {
        let (from, to) = ink(&a);
        match columns.last_mut() {
            Some((end, column)) if from < *end - INSIDE_TOLERANCE => {
                *end = end.max(to);
                column.push(a);
            }
            _ => columns.push((to, vec![a])),
        }
    }
    for line in strip.lines {
        let crosses = |c: &[Atom<'a>]| c.iter().any(|a| a.x0 < line.x1 - INSIDE_TOLERANCE && a.x1 > line.x0 + INSIDE_TOLERANCE);
        let through = |c: &[Atom<'a>]| c.iter().any(|a| a.y0 + INSIDE_TOLERANCE < line.y0 && a.y1 - INSIDE_TOLERANCE > line.y1);
        let crossed = columns.iter().filter(|(_, c)| crosses(c)).count();
        let within = |c: &[Atom<'a>]| crossed == 1 && crosses(c) && !through(c);
        match (columns.iter_mut().find(|(_, c)| within(c)), &line.kind) {
            (Some((_, column)), _) => column.push(line),
            (None, Kind::Line(pen)) => {
                let side = if line.y0 - y0 < y1 - line.y1 { 0 } else { 2 };
                edges.push(Edge { from: line.x0, to: line.x1, pen: *pen, side });
            }
            _ => {}
        }
    }
    if columns.len() == 1 {
        let (_, mut column) = columns.pop().expect("one column");
        // Texts one over the other: read top to bottom.
        column.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
        let last = column.len() - 1;
        let mut out: Vec<Row<'a>> = Vec::new();
        for (i, a) in column.into_iter().enumerate() {
            if let Kind::Line(pen) = a.kind {
                out.push(Row {
                    y0: a.y0,
                    y1: a.y1,
                    cells: Vec::new(),
                    edges: vec![Edge { from: a.x0, to: a.x1, pen, side: 2 }],
                    around: None,
                });
                continue;
            }
            let edges = edges.iter().filter(|e| (e.side == 0 && i == 0) || (e.side == 2 && i == last) || e.side == 1);
            let edges: Vec<Edge> = edges.copied().collect();
            out.extend(rows_of(Strip { y0: a.y0, y1: a.y1, atoms: vec![a], lines: Vec::new() }, edges));
        }
        return out;
    }
    if spans_rows(&columns, y0, y1) {
        return spanned_rows(columns, &edges);
    }
    let ends: Vec<f32> = columns.iter().map(|(end, _)| *end).collect();
    let mut cells: Vec<Cell<'a>> = columns
        .into_iter()
        .map(|(_, mut column)| {
            if column.len() == 1 {
                return cell_of(column.pop().expect("one element"));
            }
            let edge = |f: fn(&Atom<'a>) -> f32, pick: fn(f32, f32) -> f32| column.iter().map(f).reduce(pick).unwrap_or(0.0);
            let (x0, x1) = (edge(|a| a.x0, f32::min), edge(|a| a.x1, f32::max));
            let (y0, y1) = (edge(|a| a.y0, f32::min), edge(|a| a.y1, f32::max));
            boxed(x0, y0, x1, y1, Look::NONE, None, blocks(column))
        })
        .collect();
    // Boxes of texts that overlap give way to the text beside them.
    for i in 1..cells.len() {
        let (left, right) = cells.split_at_mut(i);
        let (left, right) = (&mut left[i - 1], &mut right[0]);
        if left.x1 > right.x0 {
            // Where the box of the one on the right starts, or where the other ends printing.
            let at = if left.look.visible() { left.x1 } else { right.x0.max(ends[i - 1]).min(left.x1) };
            left.x1 = at;
            right.x0 = at.min(right.x1 - 1.0);
        }
    }
    // The borders and background of something shorter than its row end where it does.
    for c in &mut cells {
        if c.look.visible() && c.y1 - c.y0 + COLUMN_TOLERANCE < y1 - y0 {
            let (x0, y0, x1, y1) = (c.x0, c.y0, c.x1, c.y1);
            let inner = std::mem::replace(c, boxed(x0, y0, x1, y1, Look::NONE, c.tag, Vec::new()));
            c.content = Content::Blocks(vec![single(Row { y0, y1, cells: vec![inner], edges: Vec::new(), around: None })]);
        }
    }
    vec![row(cells, edges, None)]
}

/// Whether some of the cells of a strip are as tall as several rows of the others, as the row
/// headings of a crosstab: every one of them drawn, and the rows one right under the other.
fn spans_rows(columns: &[(f32, Vec<Atom<'_>>)], y0: f32, y1: f32) -> bool {
    let drawn = |a: &Atom<'_>| matches!(&a.kind, Kind::Text(_, look) | Kind::Box { look, .. } if look.visible());
    if !columns.iter().any(|(_, c)| c.len() == 1) || !columns.iter().flat_map(|(_, c)| c).all(drawn) {
        return false;
    }
    let mut rows: Vec<(f32, f32)> =
        columns.iter().filter(|(_, c)| c.len() > 1).flat_map(|(_, c)| c).map(|a| (a.y0, a.y1)).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.dedup_by(|b, a| {
        let same = b.0 < a.1 - INSIDE_TOLERANCE;
        if same {
            a.1 = a.1.max(b.1);
        }
        same
    });
    let near = |a: f32, b: f32| (a - b).abs() <= INSIDE_TOLERANCE;
    rows.len() > 1
        && near(rows[0].0, y0)
        && near(rows[rows.len() - 1].1, y1)
        && rows.windows(2).all(|w| near(w[0].1, w[1].0))
        && columns.iter().filter(|(_, c)| c.len() == 1).all(|(_, c)| near(c[0].y0, y0) && near(c[0].y1, y1))
}

/// The rows of a strip whose cells span them ([`spans_rows`]).
fn spanned_rows<'a>(columns: Vec<(f32, Vec<Atom<'a>>)>, edges: &[Edge]) -> Vec<Row<'a>> {
    let (tall, short): (Vec<_>, Vec<_>) = columns.into_iter().map(|(_, c)| c).partition(|c| c.len() == 1);
    let mut rows: Vec<Row<'a>> =
        strips(short.into_iter().flatten().collect()).into_iter().flat_map(|s| rows_of(s, Vec::new())).collect();
    let last = rows.len().saturating_sub(1);
    for atom in tall.into_iter().flatten() {
        let mut cell = cell_of(atom);
        let look = cell.look;
        let (x0, y0, x1, y1, tag) = (cell.x0, cell.y0, cell.x1, cell.y1, cell.tag);
        for (i, row) in rows.iter_mut().enumerate() {
            let mut look = look;
            if i > 0 {
                look.pens[0] = NO_PEN;
            }
            if i < last {
                look.pens[2] = NO_PEN;
            }
            let content = std::mem::replace(&mut cell.content, Content::Empty);
            let span = if i == 0 { RowSpan::First } else { RowSpan::Rest };
            row.cells.push(Cell { x0, y0, x1, y1, look, tag, span, content });
        }
    }
    for (i, row) in rows.iter_mut().enumerate() {
        row.cells.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        row.edges.extend(edges.iter().filter(|e| e.side == 1 || (e.side == 0 && i == 0) || (e.side == 2 && i == last)));
    }
    rows
}

/// The elements of a frame as one row, when they are.
fn one_row(inside: Vec<Atom<'_>>) -> Result<Row<'_>, Vec<Atom<'_>>> {
    let elements = inside.iter().filter(|a| !matches!(a.kind, Kind::Line(_)));
    let mut y: Option<(f32, f32)> = None;
    let mut crossed: Vec<(f32, f32)> = Vec::new();
    for a in elements {
        if matches!(&a.kind, Kind::Box { inside, .. } if inside.len() > 1) {
            return Err(inside);
        }
        y = Some(y.map_or((a.y0, a.y1), |(t, b)| (t.min(a.y0), b.max(a.y1))));
        crossed.push((a.y0, a.y1));
    }
    let Some((_, _)) = y else { return Err(inside) };
    // All of them have to share a height, and none be over another.
    let (low, high) = crossed.iter().fold((f32::NEG_INFINITY, f32::INFINITY), |(l, h), (a, b)| (l.max(*a), h.min(*b)));
    if low >= high {
        return Err(inside);
    }
    let mut inks: Vec<(f32, f32)> = inside.iter().filter(|a| !matches!(a.kind, Kind::Line(_))).map(ink).collect();
    inks.sort_by(|a, b| a.0.total_cmp(&b.0));
    if inks.windows(2).any(|w| w[1].0 < w[0].1 - INSIDE_TOLERANCE) {
        return Err(inside);
    }
    let (lines, others): (Vec<_>, Vec<_>) = inside.into_iter().partition(|a| matches!(a.kind, Kind::Line(_)));
    let mut strips = strips(others);
    if strips.len() != 1 {
        return Err(strips.into_iter().flat_map(|s| s.atoms).chain(lines).collect());
    }
    let strip = strips.remove(0);
    let mut edges = Vec::new();
    for line in lines {
        // A frame of one line has no room for rules: they are borders of the line.
        let y = (line.y0 + line.y1) / 2.0;
        let middle = (strip.y0 + strip.y1) / 2.0;
        if let Kind::Line(pen) = line.kind {
            let side = if line.y1 - line.y0 > line.x1 - line.x0 { 1 } else { 2 * usize::from(y >= middle) };
            edges.push(Edge { from: line.x0, to: line.x1, pen, side });
        }
    }
    Ok(rows_of(strip, edges).remove(0))
}

fn boxed<'a>(x0: f32, y0: f32, x1: f32, y1: f32, look: Look, tag: Option<Tag>, blocks: Vec<Block<'a>>) -> Cell<'a> {
    Cell { x0, y0, x1, y1, look, tag, span: RowSpan::One, content: Content::Blocks(blocks) }
}

/// An element as a cell of a table.
fn cell_of(a: Atom<'_>) -> Cell<'_> {
    let (x0, y0, x1, y1) = (a.x0, a.y0, a.x1, a.y1);
    let cell = |look, tag, content| Cell { x0, y0, x1, y1, look, tag, span: RowSpan::One, content };
    match a.kind {
        Kind::Text(t, look) => cell(look, t.info.tag, Content::Text(t, [x0, y0, x1, y1])),
        Kind::Picture(e, drawn, look) => cell(look, None, Content::Picture(e, drawn)),
        Kind::Line(pen) => {
            let mut look = Look::NONE;
            look.pens[2] = pen;
            cell(look, None, Content::Empty)
        }
        Kind::Box { look, tag, mut inside, .. } => {
            inside
                .retain(|a| !matches!(&a.kind, Kind::Text(t, look) if t.is_empty() && !look.visible()) || a.x1 - a.x0 >= x1 - x0);
            if inside.is_empty() {
                return cell(look, tag, Content::Empty);
            }
            if inside.len() == 1 {
                let a = inside.pop().expect("one element");
                let same = |a: &Atom<'_>| {
                    a.x0 - x0 <= COLUMN_TOLERANCE
                        && x1 - a.x1 <= COLUMN_TOLERANCE
                        && a.y0 - y0 <= COLUMN_TOLERANCE
                        && y1 - a.y1 <= COLUMN_TOLERANCE
                };
                let inner = [a.x0, a.y0, a.x1, a.y1];
                match &a.kind {
                    Kind::Text(t, own) if !own.visible() || same(&a) => {
                        return cell(own.over(&look), tag.or(t.info.tag), Content::Text(*t, inner));
                    }
                    Kind::Picture(e, drawn, own) if !own.visible() => return cell(look, tag, Content::Picture(e, drawn)),
                    Kind::Box { look: own, inside, .. } if inside.is_empty() && same(&a) => {
                        return cell(own.over(&look), tag, Content::Empty);
                    }
                    _ => {}
                }
                inside.push(a);
            }
            cell(look, tag, Content::Blocks(blocks(inside)))
        }
    }
}

/// Makes tables of the rows that go together and blocks of the rest.
fn assemble(units: Vec<Unit<'_>>) -> Vec<Block<'_>> {
    let mut out = Vec::new();
    let mut left: std::collections::VecDeque<Row<'_>> = units.into_iter().map(|u| u.row).collect();
    let mut run: Vec<Row<'_>> = Vec::new();
    // Lines alone since the last row of several cells: in the table only when another follows.
    let mut lone: Vec<Row<'_>> = Vec::new();
    let mut columns: Vec<f32> = Vec::new();
    while let Some(row) = left.pop_front() {
        let near = lone.last().or(run.last()).is_some_and(|l| {
            let gap = row.y0 - l.y1;
            gap <= (l.y1 - l.y0).max(row.y1 - row.y0) * ROW_GAP_LIMIT
        });
        let next_many = left.iter().take(LONE_ROWS).find(|r| r.several());
        if near && row.several() {
            let grown = cut(columns.iter().copied().chain(row.cells.iter().map(|c| c.x0)));
            if grown.len() < MAX_COLUMNS && alike(&run, &row) && !starts_table(&run, &row, next_many) {
                run.append(&mut lone);
                run.push(row);
                columns = grown;
                continue;
            }
        } else if near && lone.is_empty() && row.listed() && run.last().is_some_and(|l| touches(l, &row)) {
            // Cells one right under the other, unless this one is the title of the table below.
            if !next_many.is_some_and(|n| starts_table(&run, n, left.iter().skip(1).find(|r| r.several()))) {
                run.push(row);
                continue;
            }
        } else if near && row.alone() && lone.len() < LONE_ROWS {
            lone.push(row);
            continue;
        }
        close(&mut run, &mut lone, &mut out);
        let starts =
            row.several() || (row.listed() && left.front().is_some_and(|n| touches(&row, n) && (n.listed() || n.several())));
        if starts {
            columns = cut(row.cells.iter().map(|c| c.x0));
            run.push(row);
        } else {
            out.push(single(row));
        }
    }
    close(&mut run, &mut lone, &mut out);
    out
}

/// Whether a row may go in the table of the rows before it: always when its cells only hold
/// texts and pictures; when they hold more than that, only under a row just like it.
fn alike(run: &[Row<'_>], row: &Row<'_>) -> bool {
    let Some(last) = run.iter().rev().find(|r| r.several()) else { return row.simple() };
    (last.simple() && row.simple())
        || (last.cells.len() == row.cells.len()
            && last.cells.iter().zip(&row.cells).all(|(a, b)| (a.x0 - b.x0).abs() <= COLUMN_TOLERANCE))
}

/// Whether two rows with borders or a background are one right under the other, as wide.
fn touches(a: &Row<'_>, b: &Row<'_>) -> bool {
    let ends = |r: &Row<'_>| match &r.around {
        Some((_, x0, x1)) => (*x0, *x1),
        None => (
            r.cells.iter().map(|c| c.x0).fold(f32::INFINITY, f32::min),
            r.cells.iter().map(|c| c.x1).fold(f32::NEG_INFINITY, f32::max),
        ),
    };
    let ((a0, a1), (b0, b1)) = (ends(a), ends(b));
    !a.plain()
        && !b.plain()
        && (b.y0 - a.y1).abs() <= INSIDE_TOLERANCE
        && (a0 - b0).abs() <= COLUMN_TOLERANCE
        && (a1 - b1).abs() <= COLUMN_TOLERANCE
}

fn close<'a>(run: &mut Vec<Row<'a>>, lone: &mut Vec<Row<'a>>, out: &mut Vec<Block<'a>>) {
    match run.len() {
        0 => {}
        1 => out.push(single(run.pop().expect("a row"))),
        _ => out.push(Block::Table(table(std::mem::take(run)))),
    }
    out.extend(lone.drain(..).map(single));
}

/// Whether a row is the headings of another table than the one before it: the same headings
/// again, or bold texts in the columns of the next row, under rows without headings.
fn starts_table(run: &[Row<'_>], row: &Row<'_>, next: Option<&Row<'_>>) -> bool {
    let heads = |r: &Row<'_>| r.cells.iter().all(|c| c.bold() || c.header());
    if !heads(row) {
        return false;
    }
    match run.iter().find(|r| r.several()) {
        // Under its title.
        None => return false,
        Some(first) if heads(first) => {
            // The headings of the next piece of a crosstab are apart from the last.
            let apart = run.last().is_some_and(|l| row.y0 - l.y1 > COLUMN_TOLERANCE);
            return row_texts(first) == row_texts(row) || (apart && row.cells.iter().all(|c| c.header()));
        }
        Some(_) => {}
    }
    next.is_some_and(|n| {
        n.cells.len() == row.cells.len()
            && !heads(n)
            && n.cells.iter().zip(&row.cells).all(|(a, b)| (a.x0 - b.x0).abs() <= COLUMN_TOLERANCE)
    })
}

/// A row that is not in a table with others.
fn single(mut row: Row<'_>) -> Block<'_> {
    if row.rule() {
        let e = row.edges[0];
        return Block::Rule(e.from, e.to, row.y0, e.pen);
    }
    if row.edges.is_empty() && row.around.is_none() {
        row.cells.retain(|c| !c.blank());
        if let [cell] = &row.cells[..] {
            match &cell.content {
                Content::Text(t, b) if !t.turned() && paragraph_look(t, &cell.look) => return Block::Text(*t, *b, cell.look),
                Content::Picture(e, drawn) if !cell.look.visible() => return Block::Picture(e, drawn, cell.x0),
                _ => {}
            }
        }
        let short = |c: &Cell<'_>| matches!(&c.content, Content::Text(t, _) if t.measure.lines <= 1 && !t.turned());
        if row.plain() && row.cells.len() > 1 && row.cells.iter().all(short) && row.cells.windows(2).all(roomy) {
            return Block::Tabs(row);
        }
    }
    Block::Table(table(vec![row]))
}

/// Whether there is enough room between two texts for a tab, or none at all (a text that starts
/// where the one before it ends: `Page 1 of ` and the total).
fn roomy(pair: &[Cell<'_>]) -> bool {
    let [Cell { content: Content::Text(a, a_box), .. }, Cell { content: Content::Text(b, b_box), .. }] = pair else {
        return false;
    };
    let (Some(a_ink), Some(b_ink)) = (a.measure.ink, b.measure.ink) else { return false };
    b_ink.0 - a_ink.1 >= TAB_ROOM || joined(a, a_box, b, b_box)
}

/// Whether a text aligned to the left starts where one aligned to the right ends.
pub(super) fn joined(a: &TextRef<'_>, a_box: &[f32; 4], b: &TextRef<'_>, b_box: &[f32; 4]) -> bool {
    let end = a_box[2] - a.info.boxed.padding.right;
    let start = b_box[0] + b.info.boxed.padding.left;
    a.info.halign == HAlign::Right && b.info.halign == HAlign::Left && (start - end).abs() <= COLUMN_TOLERANCE
}

/// Whether a paragraph can have this look: only lines above and below it, or a heading's
/// (which Word finds in paragraphs, not in tables).
fn paragraph_look(t: &TextRef<'_>, look: &Look) -> bool {
    t.heading() || (look.back.is_none() && look.pens[1].width <= 0.0 && look.pens[3].width <= 0.0)
}

/// Edges close together as one, in order.
fn cut(edges: impl Iterator<Item = f32>) -> Vec<f32> {
    let mut all: Vec<f32> = edges.collect();
    all.sort_by(f32::total_cmp);
    all.dedup_by(|b, a| *b - *a <= COLUMN_TOLERANCE);
    all
}

fn table(mut rows: Vec<Row<'_>>) -> Table<'_> {
    let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
    let mut edges = Vec::new();
    for r in &rows {
        for c in &r.cells {
            edges.push(c.x0);
            if c.look.visible() || matches!(c.content, Content::Blocks(_)) {
                edges.push(c.x1);
            }
            left = left.min(c.x0);
            right = right.max(c.x1);
        }
        if let Some((_, from, to)) = r.around {
            edges.extend([from, to]);
            left = left.min(from);
            right = right.max(to);
        }
        for e in &r.edges {
            left = left.min(e.from);
            right = right.max(e.to);
            // A line along part of the row is the border of cells that end where it does.
            edges.extend([e.from, e.to]);
        }
    }
    let right = right.max(left + 1.0);
    // The ends of the table are exact; edges next to them are theirs.
    let mut cuts = cut(edges.into_iter().filter(|e| e - left > COLUMN_TOLERANCE && right - e > COLUMN_TOLERANCE));
    if cuts.len() + 2 > MAX_COLUMNS {
        cuts = cut(rows
            .iter()
            .flat_map(|r| &r.cells)
            .map(|c| c.x0)
            .filter(|e| e - left > COLUMN_TOLERANCE && right - e > COLUMN_TOLERANCE));
        cuts.truncate(MAX_COLUMNS - 2);
    }
    cuts.insert(0, left);
    cuts.push(right);
    // The room between rows goes to a row without background or borders, or is a row itself.
    let mut i = 1;
    while i < rows.len() {
        let gap = rows[i].y0 - rows[i - 1].y1;
        if gap > 0.5 {
            if rows[i].plain() {
                rows[i].y0 -= gap;
            } else if rows[i - 1].plain() {
                rows[i - 1].y1 += gap;
            } else {
                let (y0, y1) = (rows[i - 1].y1, rows[i].y0);
                rows.insert(i, Row { y0, y1, cells: Vec::new(), edges: Vec::new(), around: None });
                i += 1;
            }
        }
        i += 1;
    }
    let header_rows = header_rows(&rows);
    Table { cuts, rows, header_rows }
}

/// The heading rows of a table: those whose texts are all column headings, or a first row all
/// in bold over rows that are not.
fn header_rows(rows: &[Row<'_>]) -> usize {
    let all = |r: &Row<'_>, f: fn(&Cell<'_>) -> bool| !r.cells.is_empty() && r.cells.iter().all(f);
    let tagged = rows.iter().take_while(|r| all(r, |c| c.header())).count();
    if tagged > 0 {
        // Not the heading of the first group under them.
        let last = rows[..tagged].iter().rposition(|r| r.cells.len() > 1).map_or(tagged, |i| i + 1);
        return if last < rows.len() { last } else { 0 };
    }
    let bold = |r: &Row<'_>| all(r, |c| c.bold());
    let several = |r: &&Row<'_>| r.cells.len() > 1;
    match rows {
        // A title over the headings.
        [first, second, rest @ ..] if first.cells.len() == 1 && second.cells.len() > 1 => {
            2 * usize::from(bold(first) && bold(second) && rest.iter().find(several).is_some_and(|r| !bold(r)))
        }
        [first, rest @ ..] if first.cells.len() > 1 => {
            usize::from(bold(first) && rest.iter().find(several).is_some_and(|r| !bold(r)))
        }
        // One column.
        [first, second, ..] if !rows.iter().any(|r| r.cells.len() > 1) => usize::from(bold(first) && !bold(second)),
        _ => 0,
    }
}

/// A cell of a table on its columns: the first, how many, and what it holds.
pub(super) struct Placed<'r, 'a> {
    pub first: usize,
    pub span: usize,
    pub cells: Vec<&'r Cell<'a>>,
    pub look: Look,
}

/// The cells of a row on the columns of its table, those with nothing in them included.
pub(super) fn place<'r, 'a>(row: &'r Row<'a>, cuts: &[f32]) -> Vec<Placed<'r, 'a>> {
    let n = cuts.len() - 1;
    let near = |x: f32| {
        let i = cuts.partition_point(|c| *c < x - COLUMN_TOLERANCE);
        i.min(n)
    };
    // The look of a piece of the row from what is around it.
    let look = |from: usize, to: usize| -> Look {
        let (a, b) = (cuts[from], cuts[to]);
        let mut out = Look::NONE;
        let over = |x0: f32, x1: f32| x1.min(b) - x0.max(a) >= (b - a) / 2.0;
        if let Some((l, x0, x1)) = &row.around {
            if over(*x0, *x1) {
                out.back = l.back;
                out.pens[0] = l.pens[0];
                out.pens[2] = l.pens[2];
                if (a - x0).abs() <= COLUMN_TOLERANCE {
                    out.pens[1] = l.pens[1];
                }
                if (b - x1).abs() <= COLUMN_TOLERANCE {
                    out.pens[3] = l.pens[3];
                }
            }
        }
        for e in &row.edges {
            match e.side {
                1 if (e.from - a).abs() <= COLUMN_TOLERANCE => out.pens[1] = e.pen,
                1 if to == n && (e.from - b).abs() <= COLUMN_TOLERANCE => out.pens[3] = e.pen,
                1 => {}
                side if over(e.from, e.to) => out.pens[side] = e.pen,
                _ => {}
            }
        }
        out
    };
    let mut placed: Vec<Placed<'r, 'a>> = Vec::new();
    for c in &row.cells {
        let end = placed.last().map_or(0, |p| p.first + p.span);
        let first = if end < n { near(c.x0).max(end).min(n - 1) } else { n };
        if first >= n {
            // No column left for it: it goes under the text before it.
            if let Some(p) = placed.last_mut() {
                p.cells.push(c);
            }
            continue;
        }
        let last = near(c.x1).max(first + 1);
        placed.push(Placed { first, span: last - first, cells: vec![c], look: Look::NONE });
    }
    // A text takes the room beside it, so that a font a little wider still fits on its line.
    let free = |row: &Row<'_>, c: &Cell<'_>| row.edges.is_empty() && !c.look.visible() && matches!(c.content, Content::Text(..));
    for i in 0..placed.len() {
        let next = placed.get(i + 1).map_or(n, |p| p.first);
        let before = i.checked_sub(1).map_or(0, |j| placed[j].first + placed[j].span);
        let p = &mut placed[i];
        let c = p.cells[0];
        let Content::Text(t, _) = &c.content else { continue };
        if !free(row, c) {
            // No further than the cell after it.
            p.span = p.span.min(next.max(p.first + 1) - p.first);
            continue;
        }
        p.span = p.span.min(next.max(p.first + 1) - p.first);
        let (mut from, mut to) = (p.first, p.first + p.span);
        let same = |a: usize, b: usize| row.around.is_none() || look(a, b).back == look(from, to).back;
        match t.info.halign {
            HAlign::Left if next > to && same(to, next) => to = next,
            HAlign::Right if before < from && same(before, from) => from = before,
            _ => {}
        }
        (p.first, p.span) = (from, to - from);
    }
    let mut out: Vec<Placed<'r, 'a>> = Vec::new();
    let mut at = 0;
    let fill = |from: usize, to: usize, out: &mut Vec<Placed<'r, 'a>>| {
        for c in from..to {
            let l = look(c, c + 1);
            match out.last_mut() {
                // Columns with nothing in them that look the same are one cell.
                Some(p) if p.cells.is_empty() && c > from && p.look == l && l.pens[1].width <= 0.0 && l.pens[3].width <= 0.0 => {
                    p.span += 1
                }
                _ => out.push(Placed { first: c, span: 1, cells: Vec::new(), look: l }),
            }
        }
    };
    for mut p in placed {
        fill(at, p.first, &mut out);
        at = p.first + p.span;
        p.look = p.cells[0].look.over(&look(p.first, at));
        out.push(p);
    }
    fill(at, n, &mut out);
    out
}

/// The texts of a row, to tell whether a page repeats it.
pub(super) fn row_texts(row: &Row<'_>) -> Vec<String> {
    row.cells
        .iter()
        .map(|c| match &c.content {
            Content::Text(t, _) => t.info.text.clone(),
            _ => String::new(),
        })
        .collect()
}

/// The styled text of each paragraph of a text.
pub(super) type Paragraphs<'a> = Vec<Vec<(&'a str, crate::rich::RunStyle)>>;

pub(super) fn paragraphs<'a>(t: &TextRef<'a>) -> Paragraphs<'a> {
    office::styled_lines(t.info)
}
