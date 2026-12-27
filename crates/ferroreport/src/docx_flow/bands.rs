//! The report's page header and page footer as the header and footer of a flowing Word document.
//!
//! Word prints one header on every page and counts the pages itself, so what the report would
//! print on *each* page has to be known from what it prints once. The band is filled several
//! times over, side by side, as frames far to the right of the page (see [`SHIFT`]), each with
//! other page numbers in the place of `$V{PAGE_NUMBER}` and of the total (`PAGE_NUMBER`
//! evaluated at the end of the report):
//!
//! - numbers that nothing else prints ([`PAGE_MARK`], [`TOTAL_MARK`]) say where in the texts
//!   the page number and the total are, which become `PAGE` and `NUMPAGES` fields;
//! - page 2 of 3 says whether that is all the page number does there: with the marks replaced,
//!   both must be the same (`$V{PAGE_NUMBER} % 2 == 0 ? ... : ...` is not);
//! - page 1 says whether the first page is different (`$V{PAGE_NUMBER} > 1` in a
//!   `printWhenExpression`).
//!
//! A band that prints a field or a variable is filled again at the other end of the report: a
//! value that changes from page to page has no place in a header that is the same on all of
//! them. (Written page by page, a report has no other end yet: such a band stays in the text.)
//! Where any of this cannot be told, the band stays in the text, once, as the report
//! without pages prints it.
//!
//! @author Cristian Encarnacion

use crate::expr::Expr;
use crate::grid::{Node, What};
use crate::model::{
    Band, BoxStyle, Color, Element, ElementKind, EvaluationTime, Mode, PositionType, Report, ResetType, SplitType, StretchType,
    TextContent, TextElement,
};
use crate::print::Shape;
use crate::value::Value;

/// How far right of the page each copy of a band is filled, times its number (points).
pub(super) const SHIFT: f32 = 20_000.0;
/// The page number and the total of the copies the fields are found in: odd (page 2 tells
/// what only odd pages print) and below 1,000 (no thousands separator).
pub(super) const PAGE_MARK: i32 = 997;
pub(super) const TOTAL_MARK: i32 = 887;
const PAGE_NUMBER: &str = "PAGE_NUMBER";
const MASTER_CURRENT_PAGE: &str = "MASTER_CURRENT_PAGE";
const MASTER_TOTAL_PAGES: &str = "MASTER_TOTAL_PAGES";
/// The built-in variables that start over on each page or column.
const PAGE_VARIABLES: [&str; 3] = ["PAGE_COUNT", "COLUMN_COUNT", "COLUMN_NUMBER"];

/// A copy of a band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Copy {
    /// What Word prints, with the marks for its page numbers.
    Marked = 1,
    /// The same without what is only filled once (subreports, tables, charts), to compare.
    Light = 2,
    /// Page 1 of [`TOTAL_MARK`].
    First = 3,
    /// Page 2 of 3.
    Second = 4,
    /// Page 1 of 1: what the report without pages prints.
    Only = 5,
    /// [`Copy::Light`] at the other end of the report.
    Other = 6,
}

/// The number of copies of each band.
const COPIES: usize = 6;
/// Where the report's background is filled, after the copies of the header and the footer.
const BACKGROUND: usize = 2 * COPIES + 1;
pub(super) const BACKGROUND_SHIFT: f32 = BACKGROUND as f32 * SHIFT;

/// How a band was filled.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Repeated {
    /// It prints page numbers: there are copies of page 1 and page 2.
    numbered: bool,
    /// The copies to compare leave out what is only filled once.
    light: bool,
    /// It prints fields or variables: there is a copy at the other end of the report.
    probed: bool,
}

/// Which bands of a prepared report ([`prepare`]) go to Word's header and footer.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Plan {
    header: Option<Repeated>,
    footer: Option<Repeated>,
}

/// The page header or the page footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Header,
    Footer,
}

impl Side {
    fn slot(self, copy: Copy) -> usize {
        copy as usize + if self == Side::Footer { COPIES } else { 0 }
    }
}

/// The report to fill for a flowing document, with the copies of its page header and page
/// footer, and which of them it has. `unpaged`: it is filled as one page.
pub(crate) fn prepare(report: &Report, unpaged: bool) -> (std::borrow::Cow<'_, Report>, Plan) {
    let mut plan = Plan::default();
    let bands = [&report.page_header, &report.page_footer, &report.background];
    if crate::fill::is_book(report) || bands.iter().all(|b| b.is_none()) {
        return (std::borrow::Cow::Borrowed(report), plan);
    }
    let changing = page_bound(report);
    let mut r = report.clone();
    if let Some(band) = &mut r.background {
        // The same on every page, it goes behind the text of all of them.
        let reads = format!("{:?}{:?}", band.print_when, band.elements);
        if !reads.contains("Field(\"") && !reads.contains("Var(\"") && !has_heavy(&band.elements) {
            band.elements = vec![frame(band, report, BACKGROUND_SHIFT, band.elements.clone())];
            band.print_when = None;
        }
    }
    let mut probes = [None, None];
    let copies = |band: Option<&Band>, side: Side| {
        band.and_then(|b| copies(b, report, &changing, side)).filter(|(_, how, _)| unpaged || !how.probed)
    };
    if let Some((copies, how, probe)) = copies(report.page_header.as_ref(), Side::Header) {
        let band = r.page_header.as_mut().expect("the page header");
        band.elements = copies;
        band.print_when = None;
        plan.header = Some(how);
        probes[0] = probe;
    }
    if let Some((copies, how, probe)) = copies(report.page_footer.as_ref(), Side::Footer) {
        let band = r.page_footer.as_mut().expect("the page footer");
        // A report without pages only prints its last page's footer, which stays in the text.
        if let Some(last) = r.last_page_footer.as_mut().filter(|_| unpaged) {
            last.height = last.height.max(band.height);
            let own = Band { height: last.height, elements: std::mem::take(&mut last.elements), ..last.clone() };
            last.elements = vec![frame(&own, report, 0.0, own.elements.clone())];
            last.print_when = None;
            last.elements.extend(copies.iter().cloned());
        }
        band.elements = copies;
        band.print_when = None;
        plan.footer = Some(how);
        probes[1] = probe;
    }
    let [header, footer] = probes;
    if let Some(probe) = header {
        for band in [&mut r.page_footer, &mut r.last_page_footer] {
            add(band, probe.clone());
        }
        if r.page_footer.is_none() {
            r.page_footer = Some(only(probe));
        }
    }
    if let Some(probe) = footer {
        add(&mut r.page_header, probe.clone());
        if r.page_header.is_none() {
            r.page_header = Some(only(probe));
        }
    }
    (std::borrow::Cow::Owned(r), plan)
}

/// Adds an element to a band the report has, which grows to hold it.
fn add(band: &mut Option<Band>, element: Element) {
    let Some(band) = band else { return };
    if let Some(expr) = band.print_when.take() {
        // The band's own condition is not the probe's.
        for el in &mut band.elements {
            el.print_when = Some(match el.print_when.take() {
                Some(own) => Expr::And(Box::new(expr.clone()), Box::new(own)),
                None => expr.clone(),
            });
        }
    }
    band.height = band.height.max(element.height);
    band.elements.push(element);
}

fn only(element: Element) -> Band {
    Band { height: element.height, split_type: SplitType::Stretch, print_when: None, elements: vec![element] }
}

/// A frame with what a band prints, moved right by `shift`.
fn frame(band: &Band, report: &Report, shift: f32, children: Vec<Element>) -> Element {
    Element {
        key: None,
        x: shift,
        y: 0.0,
        width: report.page_width - report.margins.left - report.margins.right,
        height: band.height,
        position_type: PositionType::FixRelativeToTop,
        stretch_type: StretchType::NoStretch,
        mode: Mode::Transparent,
        forecolor: Color::BLACK,
        backcolor: Color::WHITE,
        print_when: band.print_when.clone(),
        remove_line_when_blank: false,
        print_when_detail_overflows: false,
        print_repeated_values: true,
        print_in_first_whole_band: false,
        print_when_group_changes: None,
        conditional: None,
        tag: None,
        link: None,
        hints: None,
        kind: ElementKind::Frame { children, boxed: BoxStyle::plain(Color::BLACK) },
    }
}

/// The variables whose values belong to a page: those that start over on each one, and those
/// calculated from them or from the page number.
fn page_bound(report: &Report) -> Vec<String> {
    let mut names: Vec<String> = PAGE_VARIABLES.iter().map(|n| n.to_string()).collect();
    let of_page = |r: &ResetType| matches!(r, ResetType::Page | ResetType::Column);
    loop {
        let before = names.len();
        for v in &report.variables {
            let reads = |e: &Option<Expr>| {
                e.as_ref().is_some_and(|e| {
                    let mut read = Vec::new();
                    e.variables(&mut read);
                    read.iter().any(|r| **r == *PAGE_NUMBER || names.iter().any(|n| **n == **r))
                })
            };
            if !names.contains(&v.name)
                && (of_page(&v.reset) || of_page(&v.increment) || reads(&v.expression) || reads(&v.initial))
            {
                names.push(v.name.clone());
            }
        }
        if names.len() == before {
            return names;
        }
    }
}

/// The copies of a band to fill in its place, how it was copied and the copy to fill at the
/// other end of the report; `None` when the band has to stay in the text.
fn copies(band: &Band, report: &Report, changing: &[String], side: Side) -> Option<(Vec<Element>, Repeated, Option<Element>)> {
    let shift = |copy: Copy| side.slot(copy) as f32 * SHIFT;
    let printed = |page: i32, total: i32, light: bool| -> Band {
        let mut b = band.clone();
        if light {
            leave_out_heavy(&mut b.elements);
        }
        if let Some(e) = &mut b.print_when {
            replace(e, page, page, total);
        }
        b.elements.iter_mut().for_each(|e| number(e, page, total));
        b
    };
    let make = |page: i32, total: i32, light: bool, copy: Copy| {
        let b = printed(page, total, light);
        frame(&b, report, shift(copy), b.elements.clone())
    };
    // Everything the band reads, wherever it reads it (parameters of a subreport, datasets of a
    // chart...), as the debug form of its elements shows it.
    let marked = printed(PAGE_MARK, TOTAL_MARK, false);
    let reads = format!("{:?}{:?}", marked.print_when, marked.elements);
    let reads_variable = |name: &str| reads.contains(&format!("Var({name:?})"));
    if [PAGE_NUMBER, MASTER_CURRENT_PAGE, MASTER_TOTAL_PAGES].iter().any(|n| reads_variable(n))
        || changing.iter().any(|n| reads_variable(n))
    {
        return None;
    }
    let mut own = String::new();
    let numbered = {
        use std::fmt::Write as _;
        let _ = write!(own, "{:?}{:?}", band.print_when, band.elements);
        [PAGE_NUMBER, MASTER_CURRENT_PAGE, MASTER_TOTAL_PAGES].iter().any(|n| own.contains(&format!("Var({n:?})")))
    };
    let mut probed = reads.contains("Field(\"") || reads.contains("Var(\"");
    let light = has_heavy(&band.elements);
    if light {
        // What is filled once is not compared: it must not print values of the report's rows,
        // nor depend on the page.
        let mut rest = marked.clone();
        leave_out_heavy(&mut rest.elements);
        let count = |s: &str| s.matches("Field(\"").count() + s.matches("Var(\"").count();
        let rest = format!("{:?}{:?}", rest.print_when, rest.elements);
        if count(&rest) != count(&reads) || conditional_on_page(&band.elements) {
            return None;
        }
        probed = count(&rest) > 0;
    }
    let mut out = vec![frame(&marked, report, shift(Copy::Marked), marked.elements.clone())];
    if light && (numbered || probed) {
        out.push(make(PAGE_MARK, TOTAL_MARK, true, Copy::Light));
    }
    if numbered {
        out.push(make(1, TOTAL_MARK, light, Copy::First));
        out.push(make(2, 3, light, Copy::Second));
        out.push(make(1, 1, light, Copy::Only));
    }
    let probe = probed.then(|| make(PAGE_MARK, TOTAL_MARK, light, Copy::Other));
    Some((out, Repeated { numbered, light: light && (numbered || probed), probed }, probe))
}

fn is_heavy(e: &Element) -> bool {
    matches!(
        e.kind,
        ElementKind::Subreport(_)
            | ElementKind::Table(_)
            | ElementKind::List(_)
            | ElementKind::Crosstab(_)
            | ElementKind::Chart(_)
            | ElementKind::Break
            | ElementKind::ColumnBreak
    )
}

/// Whether a band prints something that reads rows of its own, which is only filled once.
fn has_heavy(elements: &[Element]) -> bool {
    elements.iter().any(|e| match &e.kind {
        ElementKind::Frame { children, .. } => has_heavy(children),
        _ => is_heavy(e),
    })
}

fn leave_out_heavy(elements: &mut Vec<Element>) {
    elements.retain(|e| !is_heavy(e));
    for e in elements {
        if let ElementKind::Frame { children, .. } = &mut e.kind {
            leave_out_heavy(children);
        }
    }
}

/// Whether an element is printed or not depending on the page.
fn conditional_on_page(elements: &[Element]) -> bool {
    elements.iter().any(|e| {
        let mut read = Vec::new();
        if let Some(p) = &e.print_when {
            p.variables(&mut read);
        }
        read.iter().any(|n| **n == *PAGE_NUMBER)
            || matches!(&e.kind, ElementKind::Frame { children, .. } if conditional_on_page(children))
    })
}

/// Puts numbers in the place of the page number and the totals an expression reads.
fn replace(expr: &mut Expr, page: i32, master_page: i32, total: i32) {
    expr.walk_mut(&mut |e| {
        let n = match e {
            Expr::Var(name) => match &**name {
                PAGE_NUMBER => page,
                MASTER_CURRENT_PAGE => master_page,
                MASTER_TOTAL_PAGES => total,
                _ => return,
            },
            _ => return,
        };
        *e = Expr::Lit(Value::Int(n));
    });
}

/// Puts numbers in the place of the page number and the total an element prints. A text
/// evaluated when a group ends, and what is not a text, an image, a barcode or a frame, keep
/// theirs (which keeps the band in the text of the document).
fn number(el: &mut Element, page: i32, total: i32) {
    fn kind(k: &mut ElementKind, page: i32, total: i32) {
        match k {
            ElementKind::Text(TextElement {
                content: TextContent::Expression { expr, pattern_expr, evaluation_time, .. },
                ..
            }) => {
                let at_end = match evaluation_time {
                    EvaluationTime::Report => true,
                    EvaluationTime::Group => return,
                    _ => false,
                };
                for e in [expr, pattern_expr].into_iter().flatten() {
                    replace(e, if at_end { total } else { page }, page, total);
                }
            }
            ElementKind::Frame { children, .. } => children.iter_mut().for_each(|c| number(c, page, total)),
            ElementKind::Image(image) => {
                for e in [&mut image.expr, &mut image.tooltip].into_iter().flatten() {
                    replace(e, page, page, total);
                }
            }
            ElementKind::Barcode(barcode) => {
                if let Some(e) = &mut barcode.expr {
                    replace(e, page, page, total);
                }
            }
            _ => {}
        }
    }
    let now = |e: &mut Expr| replace(e, page, page, total);
    if let Some(e) = &mut el.print_when {
        now(e);
    }
    if let Some(c) = &mut el.conditional {
        c.conditions.iter_mut().for_each(now);
        c.variants.iter_mut().for_each(|v| kind(&mut v.kind, page, total));
    }
    if let Some(l) = &mut el.link {
        let l = &mut **l;
        for e in [&mut l.reference, &mut l.anchor, &mut l.page, &mut l.tooltip, &mut l.anchor_name, &mut l.bookmark_level_expr]
            .into_iter()
            .flatten()
        {
            now(e);
        }
    }
    kind(&mut el.kind, page, total);
}

/// The copies of a page's header and footer, as filled.
pub(super) struct Copies<'n, 'a> {
    nodes: Vec<Option<&'n Node<'a>>>,
}

impl<'n, 'a> Copies<'n, 'a> {
    /// The copies among the nodes of a page.
    pub fn find(nodes: &'n [Node<'a>]) -> Copies<'n, 'a> {
        let mut found = vec![None; BACKGROUND + 1];
        for n in nodes {
            if let Some(slot) = slot_of(n) {
                if let Some(s) = found.get_mut(slot) {
                    *s = Some(n);
                }
            }
        }
        Copies { nodes: found }
    }

    pub fn get(&self, side: Side, copy: Copy) -> Option<&'n Node<'a>> {
        self.nodes[side.slot(copy)]
    }

    pub fn background(&self) -> Option<&'n Node<'a>> {
        self.nodes[BACKGROUND]
    }

    /// The bottom of the header band: of its copies, and of the footer's filled with them.
    pub fn header_bottom(&self) -> Option<f32> {
        let header = (1..=COPIES).filter(|&s| s != Copy::Other as usize);
        header.chain([Side::Footer.slot(Copy::Other)]).filter_map(|s| self.nodes[s]).map(|n| (n.y + n.h) as f32).reduce(f32::max)
    }
}

/// The number of the copy a node is, if it is one.
pub(super) fn slot_of(node: &Node<'_>) -> Option<usize> {
    let slot = (node.x as f32 / SHIFT) as usize;
    (slot > 0 && matches!(&node.what, What::Shape(e, ..) if matches!(e.shape, Shape::Frame))).then_some(slot)
}

/// How far right a copy was filled.
pub(super) fn shift_of(side: Side, copy: Copy) -> f32 {
    side.slot(copy) as f32 * SHIFT
}

/// What Word prints for a band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Printed {
    /// Nothing: the band is not printed, or was not filled on this page.
    None,
    /// The band stays in the text, as this copy.
    InText(Copy),
    /// The same on every page.
    Every,
    /// Page 1 prints another copy, or nothing.
    FirstDiffers(Option<Copy>),
}

/// What the copy at `side` of a page prints, from its copies.
pub(super) fn decide(plan: &Plan, copies: &Copies<'_, '_>, side: Side) -> Printed {
    let how = match side {
        Side::Header => plan.header,
        Side::Footer => plan.footer,
    };
    let Some(how) = how else { return Printed::None };
    let get = |c: Copy| copies.get(side, c);
    let (marked, compared) = (get(Copy::Marked), get(if how.light { Copy::Light } else { Copy::Marked }));
    let in_text = |copy: Copy| if get(copy).is_some() { Printed::InText(copy) } else { Printed::None };
    if how.numbered {
        let (first, second, only) = (get(Copy::First), get(Copy::Second), get(Copy::Only));
        if marked.is_none() && first.is_none() && second.is_none() && only.is_none() {
            return Printed::None;
        }
        let told = says(compared, "2", "3") == says(second, "", "") && says(first, "", "1") == says(only, "", "");
        let changes = how.probed && says(compared, "", "") != says(get(Copy::Other), "", "");
        if !told || changes {
            // As the report without pages prints it.
            return if how.light { in_text(Copy::Marked) } else { in_text(Copy::Only) };
        }
        let total = TOTAL_MARK.to_string();
        if says(compared, "1", &total) == says(first, "", &total) {
            return Printed::Every;
        }
        return match first {
            None => Printed::FirstDiffers(None),
            Some(_) if how.light => in_text(Copy::Marked),
            Some(_) => Printed::FirstDiffers(Some(Copy::First)),
        };
    }
    if marked.is_none() {
        return Printed::None;
    }
    if how.probed && says(compared, "", "") != says(get(Copy::Other), "", "") {
        return in_text(Copy::Marked);
    }
    Printed::Every
}

/// What a copy says, where: its texts, pictures and shapes. `page` and `total`, when not
/// empty, take the place of the marks.
pub(super) fn says(node: Option<&Node<'_>>, page: &str, total: &str) -> Option<Vec<(i32, String)>> {
    let node = node?;
    let mut out = Vec::new();
    let x0 = slot_of(node).unwrap_or(0) as f32 * SHIFT;
    // Far to the right positions are not as exact: whole and half points round the same.
    fn place(x: f32) -> i32 {
        (x + 0.25).round() as i32
    }
    fn walk(nodes: &[Node<'_>], x0: f32, page: &str, total: &str, out: &mut Vec<(i32, String)>) {
        for n in nodes {
            match &n.what {
                What::Text(t) => {
                    let mut said = String::new();
                    for (piece, _) in crate::office::styled_lines(t).into_iter().flatten() {
                        let mut piece = piece.to_string();
                        if !page.is_empty() {
                            piece = piece.replace(&PAGE_MARK.to_string(), page);
                        }
                        if !total.is_empty() {
                            piece = piece.replace(&TOTAL_MARK.to_string(), total);
                        }
                        said.push_str(&piece);
                    }
                    out.push((place(t.x - x0), said));
                }
                What::Shape(e, children, _) => {
                    let kind = match &e.shape {
                        Shape::Image { data, .. } => format!("image {:?}", data.as_ref().map(|d| d.id)),
                        Shape::Picture { .. } => "picture".into(),
                        _ => "shape".into(),
                    };
                    out.push((place(e.x - x0), kind));
                    walk(children, x0, page, total, out);
                }
            }
        }
    }
    if let What::Shape(_, children, _) = &node.what {
        walk(children, x0, page, total, &mut out);
    }
    Some(out)
}
