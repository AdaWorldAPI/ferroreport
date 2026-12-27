//! Word export that flows as text (`ferroreport.export.docx.flow`): instead of a table per page
//! laid out like JasperReports' exporter, each page is read top to bottom and written as a
//! document a person would write in Word.
//!
//! - A text alone on its line is a paragraph, or several, one per line of the text. Texts
//!   tagged `h1` to `h6` (`net.sf.jasperreports.export.accessibility.tag`) take Word's
//!   heading styles (*Heading 1* to *Heading 6*), so the navigation pane and a table of
//!   contents find them.
//! - Lines that start with a bullet or a number (as HTML lists are exported), and texts with
//!   the property `ferroreport.export.docx.list`, are items of Word lists.
//! - Rows of elements side by side are Word tables ([`blocks`]), as wide as the report's
//!   columns and as tall as its rows, with the report's padding, borders and backgrounds, and
//!   their heading rows repeated on each page (texts tagged `th`, or a bold row over rows that
//!   are not). A table that goes on over the next page of the report goes on in the same Word
//!   table, without the repeated heading row.
//! - Short texts on one line, not in a table, are one paragraph, separated by tab stops.
//! - Images, charts and barcodes are pictures in their own paragraph.
//! - Frames and rectangles are the borders and background of what is in them; lines are
//!   borders of rows and paragraphs.
//! - The page header and page footer are Word's, with `PAGE` and `NUMPAGES` fields ([`bands`]).
//! - Links are `HYPERLINK` fields and anchors are bookmarks, as in the paged layout.
//!
//! Word breaks the text into pages itself. How many is estimated from the heights of what is
//! written ([`Gauge`]).
//!
//! @author Cristian Encarnacion

mod bands;
mod blocks;

use crate::docx::{border, chart_drawing, drawing, fit, hex, rel_id, run_props, twips, MAX_PAGE_TWIPS, PICTURE_SCALE};
use crate::fonts::FontSet;
use crate::grid::{self, Node, What};
use crate::model::{Color, HAlign, LineSpacing, LineStyle, Pen, Rotation, VAlign};
use crate::office::{ListKind, OfficeSettings};
use crate::ooxml::Media;
use crate::print::{ElementInfo, LinkInfo, LinkTarget, PrintItem, Shape};
use crate::xlsx::escape;
use crate::zip::ZipStream;
pub(crate) use bands::{prepare, Plan};
use bands::{Copies, Copy, Printed, Side};
use blocks::{Block, Content, Env, Look, Row, RowSpan, Table, TextRef};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

fn io(e: std::io::Error) -> crate::Error {
    crate::Error::Io(e.to_string())
}

/// Word's paragraph style of body text.
const NORMAL_STYLE: &str = "Normal";
/// Word's paragraph style of list items.
const LIST_STYLE: &str = "ListParagraph";
/// The style of the tables: no borders and no padding but the report's.
const TABLE_STYLE: &str = "ReportTable";
/// The style of the texts in the cells of tables.
const CELL_STYLE: &str = "TableText";
/// The style of the paragraphs that take up exact room: between tables, and in cells with
/// nothing in them.
const BLANK_STYLE: &str = "TableBlank";
/// The prefix of Word's heading styles (`Heading1`...).
const HEADING_STYLE: &str = "Heading";
/// The deepest heading level Word has a style for.
const MAX_HEADING: u8 = 6;
/// The heading levels the table of contents lists.
const TOC_LEVELS: &str = "1-3";
/// The least margin of the page (points).
const MIN_MARGIN: f32 = 18.0;
/// The top and bottom margins of the page when the report's are not known (points).
const VERTICAL_MARGIN: f32 = 36.0;
/// The most space kept above a paragraph from the report's layout (points).
const MAX_SPACE_BEFORE: f32 = 144.0;
/// How far a text must start right of the margin to be indented (points).
const INDENT_THRESHOLD: f32 = 2.0;
/// The size of the texts whose style says none, in points, as in [`STYLES_HEAD`].
const DEFAULT_SIZE: f32 = 10.0;
/// The most characters of a bookmark's name in Word.
const MAX_BOOKMARK: usize = 40;
/// The `numId` of the first list (the ones before it are not used).
const FIRST_LIST: usize = 1;
/// The abstract numbering of bullets and of numbers.
const BULLET_ABSTRACT: usize = 0;
const NUMBER_ABSTRACT: usize = 1;
/// How deep lists go.
const LIST_LEVELS: usize = 3;
/// The indent of each list level (twips) and of the bullet or number before it.
const LIST_INDENT: i32 = 720;
const LIST_HANGING: i32 = 360;
/// Characters that start the items of bulleted lists.
const BULLETS: &[char] = &['\u{2022}', '\u{25E6}', '\u{25AA}', '\u{2023}', '\u{00B7}', '-', '*'];
/// The namespaces of a header or footer.
const PART_NAMESPACES: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"";
/// The start of the types of a document's relationships.
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// Where the estimated number of pages goes in what is written before it is known (a character
/// no XML may have, so no text has it).
const PAGES_HERE: char = '\u{1}';

/// A table being written, which the next page may go on with.
struct OpenTable {
    cuts: Vec<f32>,
    /// The texts of its heading rows, to leave them out where a page repeats them.
    header: Vec<Vec<String>>,
}

/// Counts the pages of what is written, as Word breaks it: rows whole, paragraphs by lines.
#[derive(Debug, Clone, Copy)]
struct Gauge {
    /// The room for text on a page, and how much of it is taken on the last one.
    room: f32,
    y: f32,
    pages: usize,
}

impl Gauge {
    fn new(room: f32) -> Gauge {
        Gauge { room, y: 0.0, pages: 1 }
    }

    /// Something that goes whole to the next page when it does not fit, under `repeated` points
    /// of heading rows there.
    fn whole(&mut self, h: f32, repeated: f32) {
        if self.y > 0.0 && self.y + h > self.room + 0.5 {
            self.next();
            self.y = repeated;
        }
        self.y += h;
        self.spill();
    }

    /// Space, which is dropped at the end of a page.
    fn space(&mut self, h: f32) {
        self.y = (self.y + h).min(self.room.max(self.y));
    }

    fn next(&mut self) {
        self.pages += 1;
        self.y = 0.0;
    }

    fn spill(&mut self) {
        if self.y > self.room + 0.5 {
            let full = ((self.y / self.room).ceil() - 1.0).max(1.0);
            self.pages = self.pages.saturating_add(full as usize);
            self.y = (self.y - full * self.room).max(0.0);
        }
    }
}

/// Where content goes across the page: its left and right ends (points of the report's page).
#[derive(Debug, Clone, Copy)]
struct Region {
    left: f32,
    right: f32,
}

/// A header or a footer of the document.
struct Part {
    side: Side,
    /// It is the first page's.
    first: bool,
    xml: String,
}

impl Part {
    fn word(side: Side) -> &'static str {
        match side {
            Side::Header => "header",
            Side::Footer => "footer",
        }
    }
}

/// What was decided about the page header or the page footer, on the first page that had it.
enum Settled {
    /// It is Word's; what it says, to find a later page that says something else.
    Word(Option<Vec<(i32, String)>>),
    /// It is in the text.
    Text,
}

/// The page numbers a header or footer prints as fields (see [`bands`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Fields {
    None,
    Total,
    PageAndTotal,
}

/// How the pages of a flowing document are laid out, beyond what the report's pages say.
#[derive(Debug, Clone, Default)]
pub(crate) struct Setup {
    /// The top and bottom margins of the report's pages.
    pub margins: Option<(f32, f32)>,
    /// Which bands of the report were filled as Word's header and footer.
    pub plan: Plan,
    /// How many pages were filled, when they are all known: more than one is a report without
    /// pages that starts a new one where the template asks for it.
    pub filled: Option<usize>,
}

/// Writes a flowing Word document page by page.
pub(crate) struct FlowStream<W: std::io::Write> {
    zip: ZipStream<W>,
    page_width: f32,
    page_height: f32,
    setup: Setup,
    title: String,
    toc: bool,
    media: Media,
    drawings: usize,
    /// The list instances so far, each a `<w:num>` (from [`FIRST_LIST`]), and the number each
    /// starts from.
    lists: Vec<(ListKind, u32)>,
    /// The list being written: its kind, its `numId` and the number of its next item.
    list: Option<(ListKind, usize, u32)>,
    open: Option<OpenTable>,
    /// Nothing of the page was written yet: a table may go on with the page before it.
    page_starts: bool,
    /// The last thing written is a table, which has to be kept apart from another and from the
    /// end of its cell.
    after_table: bool,
    /// Where the content starts and ends across the page (points), for the margins.
    left: f32,
    right: f32,
    /// The bottom of what was written last on the page (points), for the space above the next.
    last_bottom: Option<f32>,
    gauge: Gauge,
    parts: Vec<Part>,
    header: Option<Settled>,
    footer: Option<Settled>,
    /// The links and anchors of the page being written, by where their element starts.
    links: HashMap<(i32, i32), Arc<LinkInfo>>,
    /// The bookmarks written so far.
    bookmarks: HashSet<String>,
    fields: Fields,
    /// The paragraph with the picture of the report's background, for every header.
    background: Option<String>,
    /// The rules and borders of paragraphs written so far: Word joins the borders of paragraphs
    /// in a row that are the same, so each is a little different from the one before.
    rules: usize,
    /// The page being written starts one in the document.
    breaks: bool,
    pages: usize,
    buf: String,
}

impl<W: std::io::Write> FlowStream<W> {
    pub(crate) fn new(
        out: W,
        title: &str,
        page_width: f32,
        page_height: f32,
        office: &OfficeSettings,
        setup: Setup,
    ) -> crate::Result<FlowStream<W>> {
        let mut zip = ZipStream::new(out);
        zip.begin("word/document.xml").map_err(io)?;
        zip.write(crate::docx::DOCUMENT_HEAD.as_bytes()).map_err(io)?;
        let mut stream = FlowStream {
            zip,
            page_width,
            page_height,
            setup,
            title: title.to_string(),
            toc: office.docx_toc,
            media: Media::default(),
            drawings: 0,
            lists: Vec::new(),
            list: None,
            open: None,
            page_starts: true,
            after_table: false,
            left: f32::INFINITY,
            right: 0.0,
            last_bottom: None,
            gauge: Gauge::new(page_height),
            parts: Vec::new(),
            header: None,
            footer: None,
            links: HashMap::new(),
            bookmarks: HashSet::new(),
            fields: Fields::None,
            background: None,
            rules: 0,
            breaks: false,
            pages: 0,
            buf: String::new(),
        };
        let (top, bottom) = stream.vertical_margins();
        stream.gauge = Gauge::new((page_height.min(MAX_PAGE_TWIPS as f32 / 20.0) - top - bottom).max(1.0));
        Ok(stream)
    }

    /// Ends the document and writes the rest of the package. Also returns how many pages it
    /// has, as estimated from its heights.
    pub(crate) fn finish(mut self) -> crate::Result<(W, usize)> {
        let mut out = std::mem::take(&mut self.buf);
        out.clear();
        if self.pages == 0 && self.toc {
            toc(&mut out);
        }
        self.end(&mut out);
        let (left, right) = self.margins();
        let (top, bottom) = self.vertical_margins();
        let (w, h) = (twips(self.page_width).min(MAX_PAGE_TWIPS), twips(self.page_height).min(MAX_PAGE_TWIPS));
        let orient = if self.page_width > self.page_height { "landscape" } else { "portrait" };
        out.push_str("  <w:sectPr>\n");
        self.put_background();
        self.name_parts();
        for side in [Side::Header, Side::Footer] {
            for (n, part) in self.parts.iter().filter(|p| p.side == side).enumerate() {
                let (word, kind) = (Part::word(side), if part.first { "first" } else { "default" });
                let _ = writeln!(out, "   <w:{word}Reference w:type=\"{kind}\" r:id=\"rId_{word}{}\"/>", n + 1);
            }
        }
        let _ = writeln!(
            out,
            "   <w:pgSz w:w=\"{w}\" w:h=\"{h}\" w:orient=\"{orient}\"/>\n   <w:pgMar w:top=\"{t}\" w:right=\"{}\" w:bottom=\"{b}\" w:left=\"{}\" w:header=\"{t}\" w:footer=\"{b}\" w:gutter=\"0\"/>",
            twips(right),
            twips(left),
            t = twips(top),
            b = twips(bottom),
        );
        if self.parts.iter().any(|p| p.first) {
            out.push_str("   <w:titlePg/>\n");
        }
        out.push_str("  </w:sectPr>\n </w:body>\n</w:document>\n");
        self.zip.write(out.as_bytes()).map_err(io)?;
        self.zip.end().map_err(io)?;

        let mut rels = format!(
            "{}\n <Relationship Id=\"rIdStyles\" Type=\"{REL}/styles\" Target=\"styles.xml\"/>\n <Relationship Id=\"rIdSettings\" Type=\"{REL}/settings\" Target=\"settings.xml\"/>\n <Relationship Id=\"rIdNumbering\" Type=\"{REL}/numbering\" Target=\"numbering.xml\"/>\n",
            crate::ooxml::RELATIONSHIPS_HEAD
        );
        self.media_rels(&mut rels, None);
        let mut types = String::new();
        let pages = self.gauge.pages;
        for (word, n, _) in self.numbered_parts() {
            let _ = writeln!(rels, " <Relationship Id=\"rId_{word}{n}\" Type=\"{REL}/{word}\" Target=\"{word}{n}.xml\"/>");
            let _ = write!(types, "<Override PartName=\"/word/{word}{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.{word}+xml\"/>");
        }
        rels.push_str("</Relationships>\n");
        self.zip.add("word/_rels/document.xml.rels", rels.as_bytes()).map_err(io)?;
        let parts: Vec<(String, String, String)> = self
            .numbered_parts()
            .map(|(word, n, part)| {
                let mut rels = String::new();
                self.media_rels(&mut rels, Some(&part.xml));
                (format!("{word}{n}.xml"), part.xml.replace(PAGES_HERE, &pages.to_string()), rels)
            })
            .collect();
        for (name, xml, rels) in parts {
            self.zip.add(&format!("word/{name}"), xml.as_bytes()).map_err(io)?;
            if !rels.is_empty() {
                let rels = format!("{}\n{rels}</Relationships>\n", crate::ooxml::RELATIONSHIPS_HEAD);
                self.zip.add(&format!("word/_rels/{name}.rels"), rels.as_bytes()).map_err(io)?;
            }
        }
        for (name, bytes) in std::mem::take(&mut self.media.pending) {
            self.zip.add(&format!("word/media/{name}"), &bytes).map_err(io)?;
        }
        self.zip.add("word/styles.xml", styles().as_bytes()).map_err(io)?;
        self.zip.add("word/numbering.xml", numbering(&self.lists).as_bytes()).map_err(io)?;
        let settings = if self.toc { SETTINGS.replace("{update}", UPDATE_FIELDS) } else { SETTINGS.replace("{update}", "") };
        self.zip.add("word/settings.xml", settings.as_bytes()).map_err(io)?;
        self.media.write_charts(&mut self.zip, "word")?;
        let types = CONTENT_TYPES.replace("</Types>", &format!("{types}{}</Types>", self.media.chart_types("word")));
        self.zip.add("[Content_Types].xml", types.as_bytes()).map_err(io)?;
        self.zip.add("_rels/.rels", crate::ooxml::root_rels("word/document.xml").as_bytes()).map_err(io)?;
        self.zip.add("docProps/core.xml", crate::ooxml::core_xml(&self.title).as_bytes()).map_err(io)?;
        self.zip.add("docProps/app.xml", crate::ooxml::APP.as_bytes()).map_err(io)?;
        Ok((self.zip.finish().map_err(io)?, pages))
    }

    /// The relationships of the pictures and charts, those `part` uses only when it is given.
    fn media_rels(&self, rels: &mut String, part: Option<&str>) {
        let used = |id: &str| part.is_none_or(|xml| xml.contains(&format!("\"{id}\"")));
        for name in &self.media.names {
            let id = rel_id(name);
            if used(&id) {
                let _ = writeln!(rels, " <Relationship Id=\"{id}\" Type=\"{REL}/image\" Target=\"media/{name}\"/>");
            }
        }
        for n in 1..=self.media.charts.len() {
            let id = crate::ooxml::chart_rel_id(n);
            if used(&id) {
                let kind = crate::ooxml::chart::CHART_REL;
                let _ = writeln!(rels, " <Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"charts/chart{n}.xml\"/>");
            }
        }
    }

    /// The headers, then the footers, each with its number.
    fn numbered_parts(&self) -> impl Iterator<Item = (&'static str, usize, &Part)> {
        [Side::Header, Side::Footer].into_iter().flat_map(|side| {
            self.parts.iter().filter(move |p| p.side == side).enumerate().map(move |(n, p)| (Part::word(side), n + 1, p))
        })
    }

    /// Puts the report's background behind the text of every page, as Word's watermarks: in
    /// the headers.
    fn put_background(&mut self) {
        let Some(picture) = self.background.take() else { return };
        if !self.parts.iter().any(|p| p.side == Side::Header) {
            let (xml, _) = self.part_of(Side::Header, |_, _| {});
            self.parts.push(Part { side: Side::Header, first: false, xml });
        }
        self.name_parts();
        for part in self.parts.iter_mut().filter(|p| p.side == Side::Header) {
            // After the root element's start.
            if let Some(at) = part.xml.find(&format!("{PART_NAMESPACES}>\n")) {
                part.xml.insert_str(at + PART_NAMESPACES.len() + 2, &picture);
            }
        }
    }

    /// Draws the report's background, the first time it is printed.
    fn draw_background(&mut self, copies: &Copies<'_, '_>, fonts: &FontSet) {
        if self.background.is_some() {
            return;
        }
        let Some(What::Shape(_, children, drawn)) = copies.background().map(|n| &n.what) else { return };
        let area = children.iter().fold(None, |area: Option<[i32; 4]>, n| {
            let [x0, y0, x1, y1] = area.unwrap_or([i32::MAX, i32::MAX, i32::MIN, i32::MIN]);
            Some([x0.min(n.x), y0.min(n.y), x1.max(n.x + n.w), y1.max(n.y + n.h)])
        });
        let Some([x0, y0, x1, y1]) = area else { return };
        // The pens of what is at the ends stick out of it.
        const PEN: f32 = 2.0;
        let (x, y) = (x0 as f32 - PEN, y0 as f32 - PEN);
        let (w, h) = ((x1 - x0) as f32 + 2.0 * PEN, ((y1 - y0) as f32 + 2.0 * PEN).min(self.page_height));
        // Images as they are, and a picture of the rest over them.
        let mut images = Vec::new();
        let rest = images_of(children, &mut images);
        let mut pictures = String::new();
        for (order, (e, drawn)) in images.iter().enumerate() {
            let mut part = String::new();
            self.drawing_of(&mut part, e, drawn, fonts);
            pictures.push_str(&behind(&part, e.x - bands::BACKGROUND_SHIFT, e.y, order));
        }
        if rest {
            let mut items = Vec::new();
            if images.is_empty() {
                // On white: the edges of a picture with transparent parts come out dark in some viewers.
                items.push(PrintItem::Rect { x, y, w, h, fill: Some(Color::WHITE), stroke: None, radius: 0.0, path: false });
            }
            items.extend(drawn.iter().filter(|i| !matches!(i, PrintItem::Image { .. })).cloned());
            if let Some(png) = crate::raster::render_png(&items, fonts, [x, y, w, h], PICTURE_SCALE) {
                let name = self.media.png(png);
                let mut said = Vec::new();
                texts_of(children, &mut said);
                self.drawings += 1;
                let mut inline = String::new();
                drawing(&mut inline, &name, self.drawings, w, h, Some(&said.join(" ")));
                pictures.push_str(&behind(&inline, x - bands::BACKGROUND_SHIFT, y, images.len()));
            }
        }
        self.background = Some(format!(
            "  <w:p><w:pPr><w:pStyle w:val=\"{BLANK_STYLE}\"/><w:spacing w:line=\"20\" w:lineRule=\"exact\"/></w:pPr><w:r>{pictures}</w:r></w:p>\n"
        ));
    }

    /// With a first page of its own, Word prints on it only what is given for it: a header or
    /// footer that is the same there is given twice.
    fn name_parts(&mut self) {
        if !self.parts.iter().any(|p| p.first) {
            return;
        }
        for side in [Side::Header, Side::Footer] {
            let has = |first: bool| self.parts.iter().any(|p| p.side == side && p.first == first);
            if has(false) && !has(true) {
                let same = self.parts.iter().find(|p| p.side == side).map(|p| p.xml.clone()).unwrap_or_default();
                self.parts.push(Part { side, first: true, xml: same });
            }
        }
    }

    /// The left and right margins: where the content starts, and the room right of it.
    fn margins(&self) -> (f32, f32) {
        if !self.left.is_finite() {
            return (VERTICAL_MARGIN, VERTICAL_MARGIN);
        }
        let left = self.left.max(MIN_MARGIN);
        let right = (self.page_width - self.right).max(MIN_MARGIN);
        (left, right)
    }

    fn vertical_margins(&self) -> (f32, f32) {
        let (top, bottom) = self.setup.margins.unwrap_or((VERTICAL_MARGIN, VERTICAL_MARGIN));
        // Word needs some room between them, whatever the template says.
        let most = (self.page_height / 3.0).max(0.0);
        (top.clamp(0.0, most), bottom.clamp(0.0, most))
    }

    fn page_xml(&mut self, items: &[PrintItem], fonts: &FontSet) {
        let mut found = Vec::new();
        crate::xlsx::links(items, &mut found);
        self.links = found.into_iter().map(|l| ((l.x.round() as i32, l.y.round() as i32), l)).collect();
        let (copied, nodes): (Vec<Node<'_>>, Vec<Node<'_>>) =
            grid::nodes(items).into_iter().partition(|n| bands::slot_of(n).is_some());
        let copies = Copies::find(&copied);
        self.draw_background(&copies, fonts);
        let env = |shift: f32| Env { fonts, shift, page_height: self.page_height };
        let content = blocks::atoms(&nodes, &env(0.0));
        let mut ends: Vec<(f32, f32)> = content.iter().map(|a| (a.x0, a.x1)).collect();
        for side in [Side::Header, Side::Footer] {
            if let Some(What::Shape(_, children, _)) = copies.get(side, Copy::Marked).map(|n| &n.what) {
                let shift = bands::shift_of(side, Copy::Marked);
                ends.extend(blocks::atoms(children, &env(shift)).iter().map(|a| (a.x0, a.x1)));
            }
        }
        for (from, to) in ends {
            self.left = self.left.min(from);
            self.right = self.right.max(to);
        }
        let (left, right) = self.margins();
        let region = Region { left, right: self.page_width - right };
        let mut out = std::mem::take(&mut self.buf);
        out.clear();
        if self.pages == 0 && self.toc {
            toc(&mut out);
            self.gauge.whole(DEFAULT_SIZE, 0.0);
        }
        self.last_bottom = None;
        self.page_starts = true;
        self.list = None;
        if self.pages > 0 && (self.setup.filled.is_some() || self.breaks) {
            // A report without pages only starts another where the template asks for it.
            self.close_table(&mut out);
            let _ = writeln!(
                out,
                "  <w:p><w:pPr><w:pStyle w:val=\"{BLANK_STYLE}\"/><w:pageBreakBefore/><w:spacing w:line=\"20\" w:lineRule=\"exact\"/></w:pPr></w:p>"
            );
            self.after_table = false;
            self.page_starts = false;
            self.gauge.next();
        }
        // The page header is where the report prints it when it stays in the text: under the
        // title, on the first page.
        let header_top =
            [Copy::Marked, Copy::First, Copy::Only].iter().find_map(|c| copies.get(Side::Header, *c)).map(|n| n.y as f32);
        let (above, below): (Vec<_>, Vec<_>) = content.into_iter().partition(|a| header_top.is_some_and(|top| a.y0 < top - 0.5));
        let header = self.band(&copies, Side::Header, !above.is_empty(), region, fonts);
        let footer = self.band(&copies, Side::Footer, false, region, fonts);
        self.blocks(&mut out, &blocks::blocks(above), region, fonts);
        if let Some(copy) = header {
            self.copy(&mut out, &copies, Side::Header, copy, region, fonts);
        } else if let Some(bottom) = copies.header_bottom() {
            self.last_bottom = Some(bottom);
        }
        self.blocks(&mut out, &blocks::blocks(below), region, fonts);
        if let Some(copy) = footer {
            self.copy(&mut out, &copies, Side::Footer, copy, region, fonts);
        }
        self.pages += 1;
        // The page's own bookmark (what links to a page lead to), in its first paragraph.
        if let Some(at) = out.find("</w:pPr>") {
            if let Some(mark) = self.bookmark(&page_anchor(self.pages as u32)) {
                out.insert_str(at + "</w:pPr>".len(), &mark);
            }
        }
        if out.contains(PAGES_HERE) {
            out = out.replace(PAGES_HERE, &self.gauge.pages.to_string());
        }
        self.buf = out;
    }

    /// Settles where the page header or page footer of a page goes, writing Word's the first
    /// time: the copy that stays in the text, if any does. `under_title`: something is printed
    /// above it, which Word's header would be above of.
    fn band(&mut self, copies: &Copies<'_, '_>, side: Side, under_title: bool, region: Region, fonts: &FontSet) -> Option<Copy> {
        let settled = match side {
            Side::Header => &self.header,
            Side::Footer => &self.footer,
        };
        let printed = bands::decide(&self.setup.plan, copies, side);
        let marked = copies.get(side, Copy::Marked);
        match settled {
            Some(Settled::Text) => {
                return match printed {
                    Printed::None => None,
                    Printed::InText(copy) => Some(copy),
                    _ => marked.map(|_| Copy::Marked),
                };
            }
            // A page that says something else keeps it.
            Some(Settled::Word(said)) => {
                let now = bands::says(marked, "", "");
                return (now.is_some() && now != *said).then_some(Copy::Marked);
            }
            None => {}
        }
        let (every, first, in_text) = match printed {
            Printed::None => return None,
            Printed::InText(copy) => {
                self.settle(side, Settled::Text);
                return Some(copy);
            }
            Printed::Every if under_title => (marked, Some(None), Some(Copy::Marked)),
            Printed::Every => (marked, None, None),
            Printed::FirstDiffers(copy) if under_title => (marked, Some(None), copy),
            Printed::FirstDiffers(copy) => (marked, Some(copy), None),
        };
        self.settle(side, Settled::Word(bands::says(marked, "", "")));
        // Pages before this one had none.
        let first = if self.pages > 0 { Some(None) } else { first };
        let (xml, height) = self.part(copies, side, every.map(|_| Copy::Marked), region, fonts);
        self.parts.push(Part { side, first: false, xml });
        self.gauge.room = (self.gauge.room - height).max(1.0);
        if let Some(copy) = first {
            let (xml, _) = self.part(copies, side, copy, region, fonts);
            self.parts.push(Part { side, first: true, xml });
        }
        in_text
    }

    fn settle(&mut self, side: Side, settled: Settled) {
        match side {
            Side::Header => self.header = Some(settled),
            Side::Footer => self.footer = Some(settled),
        }
    }

    /// A copy of a band as a header or footer of the document (empty without one), and its
    /// height.
    fn part(
        &mut self,
        copies: &Copies<'_, '_>,
        side: Side,
        copy: Option<Copy>,
        region: Region,
        fonts: &FontSet,
    ) -> (String, f32) {
        self.part_of(side, |s, out| {
            let Some((node, copy)) = copy.and_then(|c| Some((copies.get(side, c)?, c))) else { return };
            s.last_bottom = Some(node.y as f32);
            s.copy(out, copies, side, copy, region, fonts);
            // The room under the header is part of it; the footer ends with the page.
            if side == Side::Header {
                let rest = (node.y + node.h) as f32 - s.last_bottom.unwrap_or(0.0);
                if rest >= 1.0 {
                    s.close_table(out);
                    s.blank(out, rest);
                }
            }
        })
    }

    /// A header or footer with what `write` writes, and its height.
    fn part_of(&mut self, side: Side, write: impl FnOnce(&mut Self, &mut String)) -> (String, f32) {
        let tag = if side == Side::Header { "hdr" } else { "ftr" };
        let mut out = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:{tag} {PART_NAMESPACES}>\n");
        let from = out.len();
        let height = self.aside(|s| {
            write(s, &mut out);
            s.end(&mut out);
            if out.len() == from {
                s.blank(&mut out, 1.0);
            }
        });
        let _ = writeln!(out, "</w:{tag}>");
        (out, height)
    }

    /// Writes something of its own (a cell, a header) and returns its height.
    fn aside(&mut self, write: impl FnOnce(&mut Self)) -> f32 {
        let gauge = std::mem::replace(&mut self.gauge, Gauge::new(f32::INFINITY));
        let (open, list, last) = (self.open.take(), self.list.take(), self.last_bottom.take());
        let (starts, after) = (std::mem::take(&mut self.page_starts), std::mem::take(&mut self.after_table));
        write(self);
        (self.open, self.list, self.last_bottom) = (open, list, last);
        (self.page_starts, self.after_table) = (starts, after);
        std::mem::replace(&mut self.gauge, gauge).y
    }

    /// Writes what a copy of a band prints.
    fn copy(&mut self, out: &mut String, copies: &Copies<'_, '_>, side: Side, copy: Copy, region: Region, fonts: &FontSet) {
        let Some(What::Shape(_, children, _)) = copies.get(side, copy).map(|n| &n.what) else { return };
        let env = Env { fonts, shift: bands::shift_of(side, copy), page_height: self.page_height };
        self.fields = match copy {
            Copy::Marked => Fields::PageAndTotal,
            Copy::First => Fields::Total,
            _ => Fields::None,
        };
        self.blocks(out, &blocks::blocks(blocks::atoms(children, &env)), region, fonts);
        self.fields = Fields::None;
    }

    fn close_table(&mut self, out: &mut String) {
        if self.open.take().is_some() {
            out.push_str("  </w:tbl>\n");
            self.after_table = true;
        }
    }

    /// Ends the document, a header or a cell, which end with a paragraph.
    fn end(&mut self, out: &mut String) {
        self.close_table(out);
        if self.after_table {
            self.blank(out, 1.0);
        }
    }

    /// An empty paragraph that takes `height` points.
    fn blank(&mut self, out: &mut String, height: f32) {
        let height = height.clamp(1.0, MAX_PAGE_TWIPS as f32 / 20.0);
        let _ = writeln!(
            out,
            "  <w:p><w:pPr><w:pStyle w:val=\"{BLANK_STYLE}\"/><w:spacing w:line=\"{}\" w:lineRule=\"exact\"/></w:pPr></w:p>",
            twips(height)
        );
        self.after_table = false;
        self.gauge.space(height);
    }

    fn space_before(&mut self, top: f32, bottom: f32) -> f32 {
        let space = match self.last_bottom {
            Some(b) => (top - b).clamp(0.0, MAX_SPACE_BEFORE),
            None => 0.0,
        };
        self.last_bottom = Some(bottom);
        space
    }

    fn blocks(&mut self, out: &mut String, blocks: &[Block<'_>], region: Region, fonts: &FontSet) {
        for block in blocks {
            if let Block::Table(table) = block {
                self.table(out, table, region, fonts);
                continue;
            }
            self.close_table(out);
            let before = self.space_before(block.top(), block.bottom());
            self.gauge.space(before);
            match block {
                Block::Text(t, b, look) => self.text(out, t, b, look, before, region),
                Block::Picture(e, drawn, x) => {
                    self.list = None;
                    let mut para = Para { before, left: x - region.left, ..Para::new(NORMAL_STYLE) };
                    if let Shape::Image { halign, .. } = e.shape {
                        // Where the image is in its element.
                        match halign {
                            HAlign::Center => (para.jc, para.right) = (halign, region.right - x - e.w),
                            HAlign::Right => (para.jc, para.left, para.right) = (halign, 0.0, region.right - x - e.w),
                            _ => {}
                        }
                    }
                    self.picture(out, e, drawn, &para, fonts);
                    self.gauge.whole(e.h, 0.0);
                }
                Block::Rule(from, to, _, pen) => {
                    self.list = None;
                    let mut look = Look::NONE;
                    look.pens[2] = *pen;
                    let para = Para {
                        before,
                        line: Some(("exact", 20)),
                        left: from - region.left,
                        right: region.right - to,
                        look: Some((look, self.next_rule())),
                        ..Para::new(BLANK_STYLE)
                    };
                    para.open(out);
                    out.push_str("</w:p>\n");
                    self.gauge.space(1.0);
                }
                Block::Tabs(row) => {
                    self.list = None;
                    self.tabbed(out, row, before, region);
                }
                Block::Table(_) => {}
            }
            self.page_starts = false;
            self.after_table = false;
        }
    }

    fn next_rule(&mut self) -> usize {
        self.rules += 1;
        self.rules % 2
    }

    /// The drawing of a picture or chart (none when there is nothing to show).
    fn drawing_of(&mut self, picture: &mut String, e: &ElementInfo, drawn: &[PrintItem], fonts: &FontSet) {
        let (w, h) = (e.w, e.h);
        let alt = crate::ooxml::alt_of(e, drawn);
        if let Some(chart) = crate::ooxml::native_chart(e, drawn).filter(|_| w > 0.0 && h > 0.0) {
            let n = self.media.chart(&chart);
            self.drawings += 1;
            chart_drawing(picture, n, self.drawings, w, h, alt.as_deref());
        } else {
            let image = match &e.shape {
                Shape::Image { data: Some(data), .. } => self.media.image(data).map(|n| (n, fit(data, &e.shape, w, h))),
                Shape::Picture { .. } if w > 0.0 && h > 0.0 => {
                    crate::raster::render_png(drawn, fonts, [e.x, e.y, w, h], PICTURE_SCALE)
                        .map(|png| (self.media.png(png), (w, h)))
                }
                _ => None,
            };
            if let Some((name, (pw, ph))) = image {
                self.drawings += 1;
                drawing(picture, &name, self.drawings, pw.min(w), ph.min(h), alt.as_deref());
                if let Some(cut) = cropped(&e.shape, (pw, ph), (w, h)) {
                    *picture = picture.replace("<a:stretch>", &format!("{cut}<a:stretch>"));
                }
            }
        }
    }

    /// A picture or chart as a paragraph.
    fn picture(&mut self, out: &mut String, e: &ElementInfo, drawn: &[PrintItem], para: &Para<'_>, fonts: &FontSet) {
        let mut picture = String::new();
        self.drawing_of(&mut picture, e, drawn, fonts);
        para.open(out);
        let link = self.link_at(e.x, e.y);
        self.anchor(out, &link);
        if !picture.is_empty() {
            let field = self.field_of(&link);
            open_field(out, field.as_deref());
            let _ = write!(out, "<w:r>{picture}</w:r>");
            close_field(out, field.as_deref());
        }
        out.push_str("</w:p>\n");
    }

    /// The paragraphs of a text alone on its line.
    fn text(&mut self, out: &mut String, t: &TextRef<'_>, b: &[f32; 4], look: &Look, before: f32, region: Region) {
        let info = t.info;
        let heading = match info.tag {
            Some(crate::model::Tag::Heading(level)) => Some(level.clamp(1, MAX_HEADING)),
            _ => None,
        };
        let forced = info.hints.as_ref().and_then(|h| h.list);
        let link = self.link_at(info.x, info.y);
        let field = self.field_of(&link);
        let rule = look.visible().then(|| self.next_rule());
        let line = if t.measure.line > 0.0 { t.measure.line } else { info.font.size * 1.2 };
        let (mut before, mut first) = (before, true);
        let mut written = 0;
        for pieces in blocks::paragraphs(t) {
            if pieces.iter().all(|(text, _)| text.trim().is_empty()) {
                // Blank lines are space above the next paragraph.
                before += if first { 0.0 } else { line };
                continue;
            }
            let (pieces, item) = list_item(pieces, forced);
            let item = item.filter(|_| heading.is_none());
            let style = match (heading, item) {
                (Some(level), _) => format!("{HEADING_STYLE}{level}"),
                (None, Some(_)) => LIST_STYLE.to_string(),
                (None, None) => NORMAL_STYLE.to_string(),
            };
            let mut para = Para { before, explicit: heading.is_some(), jc: info.halign, ..Para::new(&style) };
            match item {
                Some(Item { kind, level, number }) => para.number = Some((level, self.list_id(kind, level, number))),
                None => {
                    self.list = None;
                    para.beside(t, b, look, region);
                }
            }
            para.spacing(t);
            para.mark(&pieces, info.font.size);
            para.look = rule.map(|r| (*look, r));
            para.open(out);
            if first {
                self.anchor(out, &link);
            }
            open_field(out, field.as_deref());
            self.runs(out, &pieces);
            close_field(out, field.as_deref());
            out.push_str("</w:p>\n");
            (before, first) = (0.0, false);
            written += 1;
        }
        // As many lines as its text fills across the page, wider than its box.
        let room = (region.right - b[0].max(region.left)).max(1.0);
        let lines = ((t.measure.width / room).ceil() as usize).clamp(written, t.measure.lines.max(written));
        for _ in 0..lines {
            self.gauge.whole(line, 0.0);
        }
    }

    /// The `numId` of the list an item of `kind` goes on: the list being written, or a new one,
    /// which starts from the number the item has in the report.
    fn list_id(&mut self, kind: ListKind, level: usize, number: Option<u32>) -> usize {
        if let Some((k, id, next)) = &mut self.list {
            // The items of deeper levels count on their own.
            if *k == kind && (level > 0 || number.is_none_or(|n| n == *next)) {
                *next += u32::from(level == 0);
                return *id;
            }
        }
        let start = if level == 0 { number.unwrap_or(1) } else { 1 };
        self.lists.push((kind, start));
        let id = self.lists.len() - 1 + FIRST_LIST;
        self.list = Some((kind, id, start.saturating_add(u32::from(level == 0))));
        id
    }

    /// Texts side by side on a line: one paragraph, each text after a tab stop where it starts,
    /// ends or is centered.
    fn tabbed(&mut self, out: &mut String, row: &Row<'_>, before: f32, region: Region) {
        let texts: Vec<(&TextRef<'_>, &[f32; 4])> = row
            .cells
            .iter()
            .filter_map(|c| match &c.content {
                Content::Text(t, b) => Some((t, b)),
                _ => None,
            })
            .collect();
        let mut para = Para { before, ..Para::new(NORMAL_STYLE) };
        let mut tabbed = Vec::new();
        for (i, (t, b)) in texts.iter().enumerate() {
            let p = t.info.boxed.padding;
            let start = b[0] + p.left - region.left;
            let (kind, at) = match t.info.halign {
                HAlign::Right => ("right", b[2] - p.right - region.left),
                HAlign::Center => ("center", (b[0] + p.left + b[2] - p.right) / 2.0 - region.left),
                _ => ("left", start),
            };
            let joined = i > 0 && blocks::joined(texts[i - 1].0, texts[i - 1].1, t, b);
            if i == 0 && kind == "left" {
                para.left = start;
                tabbed.push(false);
            } else if joined {
                tabbed.push(false);
            } else {
                para.tabs.push((kind, twips(at.max(0.0))));
                tabbed.push(true);
            }
        }
        let size = texts.iter().map(|(t, _)| t.info.font.size).fold(0.0, f32::max);
        para.size = Some(size);
        para.open(out);
        for ((t, _), tab) in texts.iter().zip(tabbed) {
            if tab {
                out.push_str("<w:r><w:tab/></w:r>");
            }
            let link = self.link_at(t.info.x, t.info.y);
            self.anchor(out, &link);
            let field = self.field_of(&link);
            open_field(out, field.as_deref());
            for pieces in blocks::paragraphs(t) {
                self.runs(out, &pieces);
            }
            close_field(out, field.as_deref());
        }
        out.push_str("</w:p>\n");
        let line = texts.iter().map(|(t, _)| t.measure.line).fold(0.0, f32::max);
        self.gauge.whole(line, 0.0);
    }

    fn table(&mut self, out: &mut String, table: &Table<'_>, region: Region, fonts: &FontSet) {
        self.list = None;
        let same = |a: f32, b: f32| (a - b).abs() <= blocks::COLUMN_TOLERANCE;
        let goes_on = self.page_starts
            && self.open.as_ref().is_some_and(|open| {
                same(open.cuts[0], table.cuts[0])
                    && same(open.cuts[open.cuts.len() - 1], table.cuts[table.cuts.len() - 1])
                    && table.cuts.iter().all(|c| open.cuts.iter().any(|o| same(*o, *c)))
            });
        self.page_starts = false;
        let (top, bottom) = (table.rows.first().map_or(0.0, |r| r.y0), table.rows.last().map_or(0.0, |r| r.y1));
        let gap = self.space_before(top, bottom);
        let mut rows = &table.rows[..];
        if let Some(open) = self.open.as_ref().filter(|_| goes_on) {
            // Leave out the heading rows a page repeats: Word repeats its own.
            let repeated = rows.iter().zip(&open.header).take_while(|(r, h)| blocks::row_texts(r) == **h).count();
            rows = &rows[repeated..];
        } else {
            self.close_table(out);
            // Two tables in a row would be one in Word.
            if self.after_table || gap >= 1.0 {
                self.blank(out, gap);
            }
            let cuts = &table.cuts;
            let at = |i: usize| twips(cuts[i] - cuts[0]);
            let ind = twips(cuts[0] - region.left).max(0);
            let first_row = u8::from(table.header_rows > 0);
            let _ = write!(
                out,
                "  <w:tbl>\n   <w:tblPr><w:tblStyle w:val=\"{TABLE_STYLE}\"/><w:tblW w:w=\"{}\" w:type=\"dxa\"/><w:tblInd w:w=\"{ind}\" w:type=\"dxa\"/><w:tblLayout w:type=\"fixed\"/><w:tblLook w:val=\"0{}0\" w:firstRow=\"{first_row}\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"1\" w:noVBand=\"1\"/></w:tblPr>\n   <w:tblGrid>",
                at(cuts.len() - 1),
                if first_row > 0 { "62" } else { "60" },
            );
            for i in 1..cuts.len() {
                let _ = write!(out, "<w:gridCol w:w=\"{}\"/>", at(i) - at(i - 1));
            }
            out.push_str("</w:tblGrid>\n");
            let header = table.rows.iter().take(table.header_rows).map(blocks::row_texts).collect();
            self.open = Some(OpenTable { cuts: cuts.clone(), header });
        }
        let cuts = self.open.as_ref().map(|o| o.cuts.clone()).unwrap_or_default();
        let headings = if goes_on { 0 } else { table.header_rows };
        let mut repeated = 0.0;
        for (i, row) in rows.iter().enumerate() {
            self.row(out, row, &cuts, i < headings, &mut repeated, fonts);
        }
        self.after_table = false;
    }

    /// A row of a table; `repeated` adds up the heights of its heading rows.
    fn row(&mut self, out: &mut String, row: &Row<'_>, cuts: &[f32], heading: bool, repeated: &mut f32, fonts: &FontSet) {
        let height = row.y1 - row.y0;
        let empty = row.cells.iter().all(|c| matches!(c.content, Content::Empty));
        let mut cells = String::new();
        let mut tallest: f32 = 0.0;
        let placed = blocks::place(row, cuts);
        // Word gives every cell of a row the largest top and bottom margins of any: the cells'
        // are what they all have, and the rest is space around their texts.
        let texts = placed.iter().all(|p| p.cells.iter().all(|c| matches!(c.content, Content::Text(..) | Content::Empty)));
        let rooms = placed.iter().filter_map(|p| text_room(row, p));
        let common = rooms.reduce(|a, b| (a.0.min(b.0), a.1.min(b.1))).filter(|_| texts).unwrap_or_default();
        for p in &placed {
            let (from, to) = (cuts[p.first], cuts[p.first + p.span]);
            tallest = tallest.max(self.cell(&mut cells, row, p, (from, to), common, fonts));
        }
        let height = if empty { height.max(1.0) } else { height.max(tallest) };
        out.push_str("   <w:tr><w:trPr>");
        // A cell as tall as the page has to break somewhere.
        if height < self.page_height / 2.0 {
            out.push_str("<w:cantSplit/>");
        }
        let asked = twips((row.y1 - row.y0).max(1.0)).min(MAX_PAGE_TWIPS);
        let _ = write!(out, "<w:trHeight w:val=\"{asked}\" w:hRule=\"{}\"/>", if empty { "exact" } else { "atLeast" });
        if heading {
            out.push_str("<w:tblHeader/>");
            *repeated += height;
        }
        out.push_str("</w:trPr>");
        out.push_str(&cells);
        out.push_str("</w:tr>\n");
        if height < self.page_height / 2.0 {
            self.gauge.whole(height, *repeated);
        } else {
            self.gauge.y += height;
            self.gauge.spill();
        }
    }

    /// A cell of a table, from `left` to `right` on the page, with the top and bottom margins
    /// of its row (`common`). Returns the height it needs.
    fn cell(
        &mut self,
        out: &mut String,
        row: &Row<'_>,
        p: &blocks::Placed<'_, '_>,
        (left, right): (f32, f32),
        common: (f32, f32),
        fonts: &FontSet,
    ) -> f32 {
        let _ = write!(out, "<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/>", twips(right - left));
        if p.span > 1 {
            let _ = write!(out, "<w:gridSpan w:val=\"{}\"/>", p.span);
        }
        match p.cells.first().map(|c| c.span) {
            Some(RowSpan::First) => out.push_str("<w:vMerge w:val=\"restart\"/>"),
            Some(RowSpan::Rest) => out.push_str("<w:vMerge/>"),
            _ => {}
        }
        if p.look.bordered() {
            out.push_str("<w:tcBorders>");
            for (side, pen) in ["top", "left", "bottom", "right"].iter().zip(&p.look.pens).filter(|(_, pen)| pen.width > 0.0) {
                pen_border(out, side, pen);
            }
            out.push_str("</w:tcBorders>");
        }
        shading(out, &p.look);
        let mut height = 0.0;
        // Room above and below what is in the cell.
        let mut around = (0.0, 0.0);
        match p.cells.first().map(|c| (c, &c.content)) {
            Some((_, Content::Text(t, b))) => {
                let pad = t.info.boxed.padding;
                let (top, bottom) = text_room(row, p).unwrap_or_default();
                around = ((top - common.0).max(0.0), (bottom - common.1).max(0.0));
                let ragged = t.info.halign == HAlign::Left;
                let end = if ragged { pad.right.min((right - b[2] + pad.right).max(0.0)) } else { right - b[2] + pad.right };
                margins(out, common.0, b[0] - left + pad.left, common.1, end);
                match t.info.rotation {
                    Rotation::Left => out.push_str("<w:textDirection w:val=\"btLr\"/>"),
                    Rotation::Right => out.push_str("<w:textDirection w:val=\"tbRl\"/>"),
                    _ => {}
                }
                valign(out, t.info.valign);
                // One that takes several rows does not make its first as tall as itself.
                height = if p.cells[0].span == RowSpan::One { t.measure.height + top + bottom } else { 0.0 };
            }
            Some((c, Content::Picture(e, _))) => {
                let (jc, v) = match &e.shape {
                    Shape::Image { halign, valign, .. } => (*halign, *valign),
                    _ => (HAlign::Left, VAlign::Top),
                };
                let end = if jc == HAlign::Left { 0.0 } else { right - e.w - (c.x0.max(left)) };
                margins(out, 0.0, (c.x0 - left).max(0.0), 0.0, end);
                valign(out, v);
                let rest = |room: f32| if room > INDENT_THRESHOLD { room } else { 0.0 };
                around = (rest(e.y - row.y0), rest(row.y1 - e.y - e.h));
                height = e.y - row.y0 + e.h;
            }
            _ => {}
        }
        out.push_str("</w:tcPr>");
        for c in &p.cells {
            match &c.content {
                Content::Empty => {}
                Content::Text(t, _) => {
                    self.cell_text(out, t, around);
                    continue;
                }
                Content::Picture(e, drawn) => {
                    let jc = if let Shape::Image { halign, .. } = &e.shape { *halign } else { HAlign::Left };
                    let para = Para { jc, before: around.0, after: around.1, ..Para::new(CELL_STYLE) };
                    self.picture(out, e, drawn, &para, fonts);
                    continue;
                }
                Content::Blocks(_) => {}
            }
        }
        let mut nested = p.cells.iter().filter(|c| matches!(c.content, Content::Blocks(_))).peekable();
        if nested.peek().is_some() {
            height = self.aside(|s| {
                s.last_bottom = Some(row.y0);
                for c in nested {
                    if let Content::Blocks(inside) = &c.content {
                        s.blocks(out, inside, Region { left, right }, fonts);
                    }
                }
                s.end(out);
            });
        } else if p.cells.iter().all(|c| matches!(c.content, Content::Empty)) {
            let _ = write!(out, "<w:p><w:pPr><w:pStyle w:val=\"{BLANK_STYLE}\"/></w:pPr></w:p>");
        }
        out.push_str("</w:tc>");
        height
    }

    /// The paragraphs of a text in a cell, with room above and below them.
    fn cell_text(&mut self, out: &mut String, t: &TextRef<'_>, (above, below): (f32, f32)) {
        let link = self.link_at(t.info.x, t.info.y);
        let field = self.field_of(&link);
        let mut paragraphs = blocks::paragraphs(t);
        while paragraphs.len() > 1 && paragraphs.last().is_some_and(Vec::is_empty) {
            paragraphs.pop();
        }
        for (i, pieces) in paragraphs.iter().enumerate() {
            let mut para = Para { jc: t.info.halign, ..Para::new(CELL_STYLE) };
            para.spacing(t);
            para.before += if i == 0 { above } else { 0.0 };
            para.after += if i + 1 == paragraphs.len() { below } else { 0.0 };
            para.mark(pieces, t.info.font.size);
            para.open(out);
            if i == 0 {
                self.anchor(out, &link);
            }
            if !pieces.is_empty() {
                open_field(out, field.as_deref());
                self.runs(out, pieces);
                close_field(out, field.as_deref());
            }
            out.push_str("</w:p>");
        }
    }

    /// The runs of a line of a text, with fields for the page numbers of a header or footer.
    fn runs(&self, out: &mut String, pieces: &[(&str, crate::rich::RunStyle)]) {
        for (text, style) in pieces {
            let complex = crate::shape::needs_shaping(text);
            let mut props = String::new();
            run_props(&mut props, &style.font, style.color, style.back, style.script, complex);
            let plain = |out: &mut String, text: &str| {
                if !text.is_empty() {
                    let _ = write!(out, "<w:r>{props}<w:t xml:space=\"preserve\">{}</w:t></w:r>", escape(text));
                }
            };
            let mut rest = *text;
            while let Some((at, mark, code, shown)) = self.next_mark(rest) {
                plain(out, &rest[..at]);
                let _ = write!(
                    out,
                    "<w:r>{props}<w:fldChar w:fldCharType=\"begin\"/></w:r><w:r>{props}<w:instrText xml:space=\"preserve\"> {code} </w:instrText></w:r><w:r>{props}<w:fldChar w:fldCharType=\"separate\"/></w:r><w:r>{props}<w:t>{shown}</w:t></w:r><w:r>{props}<w:fldChar w:fldCharType=\"end\"/></w:r>"
                );
                rest = &rest[at + mark..];
            }
            plain(out, rest);
        }
    }

    /// The first page number or total in a text: where it is, how long, its field and what the
    /// field shows until Word updates it.
    fn next_mark(&self, text: &str) -> Option<(usize, usize, &'static str, char)> {
        let find = |mark: i32, code, shown| {
            let mark = mark.to_string();
            text.find(&mark).map(|at| (at, mark.len(), code, shown))
        };
        let page = || find(bands::PAGE_MARK, "PAGE", '1');
        let total = || find(bands::TOTAL_MARK, "NUMPAGES", PAGES_HERE);
        match self.fields {
            Fields::None => None,
            Fields::Total => total(),
            Fields::PageAndTotal => page().into_iter().chain(total()).min_by_key(|m| m.0),
        }
    }

    /// The link or anchor of the element that starts at (`x`, `y`).
    fn link_at(&self, x: f32, y: f32) -> Option<Arc<LinkInfo>> {
        self.links.get(&(x.round() as i32, y.round() as i32)).cloned()
    }

    /// Writes the bookmark of an element that is an anchor.
    fn anchor(&mut self, out: &mut String, link: &Option<Arc<LinkInfo>>) {
        if let Some(mark) = link.as_ref().and_then(|l| l.anchor.as_deref()).and_then(|a| self.bookmark(&bookmark_name(a))) {
            out.push_str(&mark);
        }
    }

    /// A bookmark (an empty range) called `name`, unless there is one already: Word keeps the
    /// first of a name.
    fn bookmark(&mut self, name: &str) -> Option<String> {
        let id = self.bookmarks.len();
        (!name.is_empty() && self.bookmarks.insert(name.to_string()))
            .then(|| format!("<w:bookmarkStart w:id=\"{id}\" w:name=\"{}\"/><w:bookmarkEnd w:id=\"{id}\"/>", escape(name)))
    }

    /// The code of the field a link is.
    fn field_of(&self, link: &Option<Arc<LinkInfo>>) -> Option<String> {
        let link = link.as_ref()?;
        let target = match link.target.as_ref()? {
            // The pages of the report are not Word's: only those it was filled in have a bookmark.
            LinkTarget::Page(p) if self.setup.filled.is_some_and(|n| *p == 0 || *p as usize > n) => return None,
            LinkTarget::Anchor(a) => LinkTarget::Anchor(bookmark_name(a)),
            other => other.clone(),
        };
        Some(crate::docx::hyperlink_field(&target, link.tooltip.as_deref()))
    }
}

/// The part of an image that is shown when it is larger than its element (`a:srcRect`, in
/// thousandths of a percent cut from each side), by where the image is aligned in it.
fn cropped(shape: &Shape, (iw, ih): (f32, f32), (w, h): (f32, f32)) -> Option<String> {
    let Shape::Image { halign, valign, .. } = shape else { return None };
    if iw <= w + 0.5 && ih <= h + 0.5 {
        return None;
    }
    let before = |over: f32, size: f32, k: f32| {
        ((over.max(0.0) * k / size * 100_000.0) as i32, (over.max(0.0) * (1.0 - k) / size * 100_000.0) as i32)
    };
    let (l, r) = before(
        iw - w,
        iw,
        match halign {
            HAlign::Center => 0.5,
            HAlign::Right => 1.0,
            _ => 0.0,
        },
    );
    let (t, b) = before(
        ih - h,
        ih,
        match valign {
            VAlign::Middle => 0.5,
            VAlign::Bottom => 1.0,
            VAlign::Top => 0.0,
        },
    );
    Some(format!("<a:srcRect l=\"{l}\" t=\"{t}\" r=\"{r}\" b=\"{b}\"/>"))
}

/// A picture in the text as one behind it, at (`x`, `y`) on the page.
fn behind(inline: &str, x: f32, y: f32, order: usize) -> String {
    let emu = |v: f32| (v * 12_700.0).round() as i64;
    let place = format!(
        "<wp:anchor distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" simplePos=\"0\" relativeHeight=\"{order}\" behindDoc=\"1\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/><wp:positionH relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionV>",
        emu(x),
        emu(y)
    );
    inline
        .replace("<wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">", &place)
        .replace("<wp:docPr ", "<wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:wrapNone/><wp:docPr ")
        .replace("</wp:inline>", "</wp:anchor>")
}

/// The images among some elements, and whether there is anything else.
fn images_of<'n>(nodes: &'n [Node<'n>], out: &mut Vec<(&'n ElementInfo, &'n [PrintItem])>) -> bool {
    let mut more = false;
    for n in nodes {
        match &n.what {
            What::Shape(e, _, drawn) if matches!(e.shape, Shape::Image { data: Some(_), .. }) => out.push((e, drawn)),
            What::Shape(e, children, _) if matches!(e.shape, Shape::Frame) => {
                more |= images_of(children, out) || e.back.is_some() || e.boxed.is_some();
            }
            _ => more = true,
        }
    }
    more
}

/// The texts among some elements, those in frames included.
fn texts_of(nodes: &[Node<'_>], out: &mut Vec<String>) {
    for n in nodes {
        match &n.what {
            What::Text(t) => out.push(t.text.trim().to_string()),
            What::Shape(_, children, _) => texts_of(children, out),
        }
    }
}

/// The bookmark of page `n` of the report.
fn page_anchor(n: u32) -> String {
    format!("JR_PAGE_ANCHOR_0_{n}")
}

/// An anchor's name as Word takes it: letters, digits and underscores, starting with a letter,
/// at most [`MAX_BOOKMARK`] of them (a longer one ends with a number made from all of it).
fn bookmark_name(anchor: &str) -> String {
    let mut name = crate::xlsx::excel_name(anchor);
    // What is left out may be all that tells two names apart.
    let lossy = name.len() != anchor.len();
    if name.starts_with(|c: char| c.is_ascii_digit()) || (name.is_empty() && lossy) {
        name.insert(0, 'a');
    }
    if name.len() > MAX_BOOKMARK || lossy {
        // FNV-1a.
        let hash = anchor.bytes().fold(0x811C_9DC5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
        name.truncate(MAX_BOOKMARK - 9);
        let _ = write!(name, "_{hash:08x}");
    }
    name
}

fn open_field(out: &mut String, code: Option<&str>) {
    if let Some(code) = code {
        let _ = write!(
            out,
            "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\">{}</w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>",
            escape(code)
        );
    }
}

fn close_field(out: &mut String, code: Option<&str>) {
    if code.is_some() {
        out.push_str("<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>");
    }
}

/// A border as Word draws it: both lines of a double one are as thick as it says, and as far
/// apart, where the report's is as thick as the three together.
fn pen_border(out: &mut String, side: &str, pen: &Pen) {
    let k = if pen.style == LineStyle::Double { 3.0 } else { 1.0 };
    border(out, side, &Pen { width: pen.width / k, ..*pen });
}

fn shading(out: &mut String, look: &Look) {
    if let Some(back) = look.back {
        let _ = write!(out, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(back));
    }
}

/// The room above and below the text of a cell: where its box is in the row and its padding, as
/// far as the text leaves that room, by its vertical alignment.
fn text_room(row: &Row<'_>, p: &blocks::Placed<'_, '_>) -> Option<(f32, f32)> {
    let cell = p.cells.first()?;
    let Content::Text(t, b) = &cell.content else { return None };
    let end = if cell.span == RowSpan::One { row.y1 } else { cell.y1 };
    let pad = t.info.boxed.padding;
    let room = (end - row.y0 - t.measure.height).max(0.0);
    let (over, under) = ((b[1] - row.y0 + pad.top).max(0.0), (end - b[3] + pad.bottom).max(0.0));
    Some(match t.info.valign {
        VAlign::Top => (over.min(room), pad.bottom.min((room - over).max(0.0))),
        VAlign::Bottom => (pad.top.min((room - under).max(0.0)), under.min(room)),
        VAlign::Middle if over + under > room && over + under > 0.0 => {
            let k = room / (over + under);
            (over * k, under * k)
        }
        VAlign::Middle => (over, under),
    })
}

/// The room between a cell's borders and its content (points), when there is any.
fn margins(out: &mut String, top: f32, left: f32, bottom: f32, right: f32) {
    let sides = [("top", top), ("left", left), ("bottom", bottom), ("right", right)].map(|(s, v)| (s, twips(v.max(0.0))));
    if sides.iter().any(|(_, v)| *v > 0) {
        out.push_str("<w:tcMar>");
        for (side, v) in sides.iter().filter(|(_, v)| *v > 0) {
            let _ = write!(out, "<w:{side} w:w=\"{v}\" w:type=\"dxa\"/>");
        }
        out.push_str("</w:tcMar>");
    }
}

fn valign(out: &mut String, v: VAlign) {
    match v {
        VAlign::Top => {}
        VAlign::Middle => out.push_str("<w:vAlign w:val=\"center\"/>"),
        VAlign::Bottom => out.push_str("<w:vAlign w:val=\"bottom\"/>"),
    }
}

/// The properties of a paragraph.
struct Para<'s> {
    style: &'s str,
    /// List level and `numId`.
    number: Option<(usize, usize)>,
    /// Borders and shading, and which of two forms of them it takes (see `FlowStream::rules`).
    look: Option<(Look, usize)>,
    tabs: Vec<(&'static str, i32)>,
    before: f32,
    after: f32,
    /// The space above and below is written even when there is none (over the style's).
    explicit: bool,
    line: Option<(&'static str, i32)>,
    /// Indents (points), and that of the first line from them.
    left: f32,
    right: f32,
    first: f32,
    jc: HAlign,
    /// Read from right to left: Word's left is where the text starts.
    rtl: bool,
    /// The size of the paragraph's mark, which is as tall as a character of it.
    size: Option<f32>,
}

impl<'s> Para<'s> {
    fn new(style: &'s str) -> Para<'s> {
        Para {
            style,
            number: None,
            look: None,
            tabs: Vec::new(),
            before: 0.0,
            after: 0.0,
            explicit: false,
            line: None,
            left: 0.0,
            right: 0.0,
            first: 0.0,
            jc: HAlign::Left,
            rtl: false,
            size: None,
        }
    }

    /// Indents the paragraph to where the text is on the page. A text aligned to the left keeps
    /// the room to its right, unless its borders or background end where it does.
    fn beside(&mut self, t: &TextRef<'_>, b: &[f32; 4], look: &Look, region: Region) {
        let p = t.info.boxed.padding;
        let (left, right) = (b[0] + p.left - region.left, region.right - b[2] + p.right);
        match t.info.halign {
            _ if look.visible() => (self.left, self.right) = (left, right),
            HAlign::Left => self.left = left,
            HAlign::Right => self.right = right,
            HAlign::Center | HAlign::Justified => (self.left, self.right) = (left, right),
        }
    }

    /// The text's direction, and its own line spacing and indents.
    fn spacing(&mut self, t: &TextRef<'_>) {
        self.rtl = crate::shape::is_rtl(&t.info.text);
        let Some(p) = t.paragraph else { return };
        // As far apart as the report prints them: Word's multiples are of the font's own line
        // height, JasperReports' of its size.
        let pitch = t.measure.pitch.filter(|_| t.measure.line > 0.0).map(|p| p / t.measure.line);
        let auto = |k: f32| Some(("auto", (pitch.unwrap_or(k) * 240.0) as i32));
        self.line = match p.line_spacing {
            LineSpacing::Single => None,
            LineSpacing::OneAndHalf => auto(1.5),
            LineSpacing::Double => auto(2.0),
            LineSpacing::Proportional(k) => auto(k),
            LineSpacing::AtLeast(size) => Some(("atLeast", twips(size))),
            LineSpacing::Fixed(size) => Some(("exact", twips(size))),
        };
        self.after += p.paragraph.spacing_after.max(0) as f32;
        self.left += p.paragraph.left_indent as f32;
        self.right += p.paragraph.right_indent as f32;
        self.first = p.paragraph.first_line_indent as f32;
    }

    /// The size of the mark: that of the text before it.
    fn mark(&mut self, pieces: &[(&str, crate::rich::RunStyle)], size: f32) {
        self.size = Some(pieces.last().map_or(size, |(_, s)| s.font.size));
    }

    /// Writes the start of the paragraph, its properties in the schema's order.
    fn open(&self, out: &mut String) {
        let _ = write!(out, "<w:p><w:pPr><w:pStyle w:val=\"{}\"/>", self.style);
        if let Some((level, id)) = self.number {
            let _ = write!(out, "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{id}\"/></w:numPr>");
        }
        if let Some((look, form)) = &self.look {
            if look.bordered() {
                out.push_str("<w:pBdr>");
                for (side, pen) in ["top", "left", "bottom", "right"].iter().zip(&look.pens).filter(|(_, p)| p.width > 0.0) {
                    let mut b = String::new();
                    pen_border(&mut b, side, pen);
                    out.push_str(&b.replace("w:space=\"0\"", &format!("w:space=\"{form}\"")));
                }
                out.push_str("</w:pBdr>");
            }
            shading(out, look);
        }
        if !self.tabs.is_empty() {
            out.push_str("<w:tabs>");
            for (kind, at) in &self.tabs {
                let _ = write!(out, "<w:tab w:val=\"{kind}\" w:pos=\"{at}\"/>");
            }
            out.push_str("</w:tabs>");
        }
        if self.rtl {
            out.push_str("<w:bidi/>");
        }
        let (before, after) = (twips(self.before), twips(self.after));
        if before > 0 || after > 0 || self.line.is_some() || self.explicit {
            out.push_str("<w:spacing");
            if before > 0 || self.explicit {
                let _ = write!(out, " w:before=\"{before}\"");
            }
            if after > 0 || self.explicit {
                let _ = write!(out, " w:after=\"{after}\"");
            }
            if let Some((rule, line)) = self.line {
                let _ = write!(out, " w:line=\"{line}\" w:lineRule=\"{rule}\"");
            }
            out.push_str("/>");
        }
        let (start, end) = if self.rtl { (self.right, self.left) } else { (self.left, self.right) };
        let indents = [("left", start), ("right", end)].map(|(s, v)| (s, if v > INDENT_THRESHOLD { twips(v) } else { 0 }));
        if self.number.is_none() && (indents.iter().any(|(_, v)| *v > 0) || self.first != 0.0) {
            out.push_str("<w:ind");
            for (side, v) in indents.iter().filter(|(_, v)| *v > 0) {
                let _ = write!(out, " w:{side}=\"{v}\"");
            }
            if self.first != 0.0 {
                let kind = if self.first > 0.0 { "firstLine" } else { "hanging" };
                let _ = write!(out, " w:{kind}=\"{}\"", twips(self.first.abs()));
            }
            out.push_str("/>");
        }
        let jc = match self.jc {
            HAlign::Left if self.rtl => HAlign::Right,
            HAlign::Right if self.rtl => HAlign::Left,
            jc => jc,
        };
        match jc {
            HAlign::Center => out.push_str("<w:jc w:val=\"center\"/>"),
            HAlign::Right => out.push_str("<w:jc w:val=\"right\"/>"),
            HAlign::Justified => out.push_str("<w:jc w:val=\"both\"/>"),
            HAlign::Left => {}
        }
        if let Some(size) = self.size.filter(|s| (s - DEFAULT_SIZE).abs() > 0.2) {
            let half = ((size * 2.0).round() as i32).clamp(2, 1638);
            let _ = write!(out, "<w:rPr><w:sz w:val=\"{half}\"/></w:rPr>");
        }
        out.push_str("</w:pPr>");
    }
}

impl<W: std::io::Write> crate::fill::PageSink for FlowStream<W> {
    fn page(&mut self, page: crate::print::PrintPage, fonts: &FontSet) -> crate::Result<()> {
        // The parts of a report book start on a page of their own.
        self.breaks = page.part_name().is_some();
        self.page_xml(&page.items, fonts);
        let buf = std::mem::take(&mut self.buf);
        let r = self.zip.write(buf.as_bytes()).map_err(io);
        self.buf = buf;
        r
    }
}

/// Exports a filled document to a flowing Word document, with the estimate of its pages.
pub(crate) fn write_docx(doc: &crate::print::PrintDocument, fonts: &FontSet, setup: Setup) -> crate::Result<(Vec<u8>, usize)> {
    use crate::fill::PageSink;
    // A document filled as one page is paginated by Word on the report's own pages.
    let height = doc.office.paper_height.unwrap_or(doc.page_height);
    let filled = doc.office.paper_height.map(|_| doc.pages.len());
    let setup = Setup { filled, ..setup };
    let mut sink = FlowStream::new(Vec::new(), &doc.name, doc.page_width, height, &doc.office, setup)?;
    for page in &doc.pages {
        sink.page(page.clone(), fonts)?;
    }
    sink.finish()
}

/// The styled pieces of a line of a text.
type Pieces<'a> = Vec<(&'a str, crate::rich::RunStyle)>;

/// An item of a list: its level, and its number when it has one.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Item {
    kind: ListKind,
    level: usize,
    number: Option<u32>,
}

/// A line of a text as an item of a list, without its bullet or number: the kind of list and
/// the level (from the indentation before the label), when it is one.
fn list_item(mut pieces: Pieces<'_>, forced: Option<ListKind>) -> (Pieces<'_>, Option<Item>) {
    let Some((first, _)) = pieces.first() else { return (pieces, None) };
    let trimmed = first.trim_start_matches([' ', '\t', '\u{a0}']);
    let indent = first[..first.len() - trimmed.len()].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
    let level = (indent / 4).min(LIST_LEVELS - 1);
    let label = label(trimmed);
    let number = trimmed.split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok()).filter(|_| label.is_some());
    let (kind, rest) = match (label, forced) {
        (Some((kind, rest)), None) => (Some(kind), rest),
        (Some((_, rest)), Some(k)) => (Some(k), rest),
        (None, Some(k)) => (Some(k), trimmed),
        (None, None) => (None, *first),
    };
    let Some(kind) = kind else { return (pieces, None) };
    pieces[0].0 = rest;
    if pieces[0].0.is_empty() {
        pieces.remove(0);
    }
    (pieces, Some(Item { kind, level, number }))
}

/// The label a line starts with (`• `, `1. `, `2) `) and the text after it.
fn label(line: &str) -> Option<(ListKind, &str)> {
    let mut chars = line.char_indices();
    let (_, c) = chars.next()?;
    if BULLETS.contains(&c) {
        let rest = &line[c.len_utf8()..];
        let text = rest.trim_start_matches([' ', '\t', '\u{a0}']);
        return (text.len() < rest.len()).then_some((ListKind::Bullet, text));
    }
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let rest = &line[digits..];
    let rest = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')'))?;
    let text = rest.trim_start_matches([' ', '\t', '\u{a0}']);
    (text.len() < rest.len()).then_some((ListKind::Number, text))
}

/// A table of contents of the document's headings, which Word fills in when it opens it.
fn toc(out: &mut String) {
    let _ = writeln!(
        out,
        "  <w:p><w:r><w:fldChar w:fldCharType=\"begin\" w:dirty=\"true\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> TOC \\o \"{TOC_LEVELS}\" \\h \\z \\u </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>"
    );
}

/// The styles: body text, Word's headings, list items, the table of contents and a grid table.
fn styles() -> String {
    let mut s = String::from(STYLES_HEAD);
    // Heading sizes in half points, from level 1.
    const HEADING_SIZES: [u32; MAX_HEADING as usize] = [32, 28, 26, 24, 22, 22];
    for level in 1..=MAX_HEADING {
        let size = HEADING_SIZES[level as usize - 1];
        let _ = writeln!(
            s,
            "<w:style w:type=\"paragraph\" w:styleId=\"{HEADING_STYLE}{level}\"><w:name w:val=\"heading {level}\"/><w:basedOn w:val=\"{NORMAL_STYLE}\"/><w:next w:val=\"{NORMAL_STYLE}\"/><w:uiPriority w:val=\"9\"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"240\" w:after=\"120\"/><w:outlineLvl w:val=\"{}\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"{size}\"/></w:rPr></w:style>",
            level - 1
        );
    }
    for level in 1..=3 {
        let _ = writeln!(
            s,
            "<w:style w:type=\"paragraph\" w:styleId=\"TOC{level}\"><w:name w:val=\"toc {level}\"/><w:basedOn w:val=\"{NORMAL_STYLE}\"/><w:next w:val=\"{NORMAL_STYLE}\"/><w:uiPriority w:val=\"39\"/><w:unhideWhenUsed/><w:pPr><w:spacing w:after=\"100\"/><w:ind w:left=\"{}\"/></w:pPr></w:style>",
            (level - 1) * 220
        );
    }
    s.push_str(STYLES_TAIL);
    s
}

/// Bulleted and numbered lists, and one instance of them per list of the document.
fn numbering(lists: &[(ListKind, u32)]) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n",
    );
    const BULLET_TEXTS: [&str; LIST_LEVELS] = ["\u{2022}", "\u{25E6}", "\u{25AA}"];
    const NUMBER_FORMATS: [&str; LIST_LEVELS] = ["decimal", "lowerLetter", "lowerRoman"];
    for (id, bullet) in [(BULLET_ABSTRACT, true), (NUMBER_ABSTRACT, false)] {
        let _ = write!(s, "<w:abstractNum w:abstractNumId=\"{id}\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
        for level in 0..LIST_LEVELS {
            let (format, text) = if bullet {
                ("bullet", BULLET_TEXTS[level].to_string())
            } else {
                (NUMBER_FORMATS[level], format!("%{}.", level + 1))
            };
            let left = LIST_INDENT * (level as i32 + 1);
            let _ = write!(
                s,
                "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{format}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{left}\" w:hanging=\"{LIST_HANGING}\"/></w:pPr></w:lvl>"
            );
        }
        s.push_str("</w:abstractNum>\n");
    }
    for (i, (kind, start)) in lists.iter().enumerate() {
        let abstract_id = match kind {
            ListKind::Bullet => BULLET_ABSTRACT,
            ListKind::Number => NUMBER_ABSTRACT,
        };
        let id = i + FIRST_LIST;
        let _ = write!(s, "<w:num w:numId=\"{id}\"><w:abstractNumId w:val=\"{abstract_id}\"/>");
        if *kind == ListKind::Number {
            let _ = write!(s, "<w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride>");
        }
        s.push_str("</w:num>\n");
    }
    s.push_str("</w:numbering>\n");
    s
}

const STYLES_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"DejaVu Sans\" w:hAnsi=\"DejaVu Sans\" w:eastAsia=\"DejaVu Sans\" w:cs=\"DejaVu Sans\"/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>\n<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>\n<w:style w:type=\"character\" w:default=\"1\" w:styleId=\"DefaultParagraphFont\"><w:name w:val=\"Default Paragraph Font\"/><w:uiPriority w:val=\"1\"/><w:semiHidden/><w:unhideWhenUsed/></w:style>\n";

const STYLES_TAIL: &str = "<w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:uiPriority w:val=\"34\"/><w:qFormat/><w:pPr><w:ind w:left=\"720\"/><w:contextualSpacing/></w:pPr></w:style>\n<w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:uiPriority w:val=\"99\"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>\n<w:style w:type=\"table\" w:customStyle=\"1\" w:styleId=\"ReportTable\"><w:name w:val=\"Report Table\"/><w:basedOn w:val=\"TableNormal\"/><w:uiPriority w:val=\"39\"/><w:tblPr><w:tblCellMar><w:left w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"0\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>\n<w:style w:type=\"paragraph\" w:customStyle=\"1\" w:styleId=\"TableText\"><w:name w:val=\"Table Text\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/></w:style>\n<w:style w:type=\"paragraph\" w:customStyle=\"1\" w:styleId=\"TableBlank\"><w:name w:val=\"Table Blank\"/><w:basedOn w:val=\"Normal\"/><w:rPr><w:sz w:val=\"2\"/><w:szCs w:val=\"2\"/></w:rPr></w:style>\n</w:styles>\n";

const SETTINGS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:zoom w:percent=\"100\"/><w:defaultTabStop w:val=\"720\"/><w:characterSpacingControl w:val=\"doNotCompress\"/>{update}<w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>\n";

/// Asks Word to update the fields (the table of contents) when it opens the document.
const UPDATE_FIELDS: &str = "<w:updateFields w:val=\"true\"/>";

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpg\" ContentType=\"image/jpeg\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/><Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/><Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/><Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/></Types>\n";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_start_list_items() {
        assert_eq!(label("\u{2022} Café"), Some((ListKind::Bullet, "Café")));
        assert_eq!(label("12. Año nuevo"), Some((ListKind::Number, "Año nuevo")));
        assert_eq!(label("3) Ñame"), Some((ListKind::Number, "Ñame")));
        assert_eq!(label("2026 fue un buen año"), None);
        assert_eq!(label("-5 grados"), None);
        assert_eq!(label("Texto"), None);
    }
}
