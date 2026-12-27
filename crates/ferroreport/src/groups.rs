//! What a group asks of the page beyond its bands: to be kept together, to have some of its
//! rows on the page it starts on, not to leave its footer alone on a page, or to have its
//! footer at the bottom of the page.
//!
//! JasperReports prints the bands as they come and remembers what may have to move: when the
//! page (or column) ends, what must not stay on it is taken off and put at the top of the next
//! one, under its headers (`JRVerticalFiller.fillPageBreak` and its `ElementRange`s). So does
//! this: the bands are laid out once, with the values they had, and moved.
//!
//! @author Cristian Encarnacion

use super::*;

/// The hidden parameter that keeps the group settings [`Group`] has no place for in 1.x: a JSON
/// object, by group name.
pub(crate) const GROUP_SETTINGS: &str = "\0groups";

/// Where a group's footer goes (`footerPosition`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FooterPosition {
    #[default]
    Normal,
    /// With the footers of the groups around it, at the bottom of the page.
    StackAtBottom,
    /// At the bottom of the page, which ends there.
    ForceAtBottom,
    /// As `StackAtBottom` when the footers around it are too, else where it is.
    CollateAtBottom,
}

/// The settings of one group.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct GroupSettings {
    pub keep_together: bool,
    /// `minDetailsToStartFromTop`.
    pub min_details: usize,
    pub prevent_orphan_footer: bool,
    pub footer_position: FooterPosition,
    pub reset_page_number: bool,
    pub reprint_header_on_each_column: bool,
}

const POSITIONS: [(&str, FooterPosition); 3] = [
    ("StackAtBottom", FooterPosition::StackAtBottom),
    ("ForceAtBottom", FooterPosition::ForceAtBottom),
    ("CollateAtBottom", FooterPosition::CollateAtBottom),
];

impl GroupSettings {
    /// From the attributes of a `<group>`, read with `attr`.
    pub fn read<'n>(attr: &dyn Fn(&[&str]) -> Option<&'n str>) -> GroupSettings {
        let on = |names: &[&str]| attr(names).is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
        let position = attr(&["footerPosition"]).unwrap_or_default().trim();
        GroupSettings {
            keep_together: on(&["keepTogether"]),
            min_details: attr(&["minDetailsToStartFromTop"]).and_then(|v| v.trim().parse().ok()).unwrap_or(0),
            prevent_orphan_footer: on(&["preventOrphanFooter"]),
            footer_position: POSITIONS.iter().find(|(n, _)| *n == position).map(|(_, p)| *p).unwrap_or_default(),
            reset_page_number: on(&["isResetPageNumber", "resetPageNumber"]),
            reprint_header_on_each_column: on(&["isReprintHeaderOnEachColumn", "reprintHeaderOnEachColumn"]),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "keepTogether": self.keep_together,
            "minDetails": self.min_details,
            "preventOrphanFooter": self.prevent_orphan_footer,
            "footerPosition": POSITIONS.iter().find(|(_, p)| *p == self.footer_position).map(|(n, _)| *n),
            "resetPageNumber": self.reset_page_number,
            "reprintHeaderOnEachColumn": self.reprint_header_on_each_column,
        })
    }

    fn from_json(v: &serde_json::Value) -> GroupSettings {
        let on = |k: &str| v[k].as_bool().unwrap_or(false);
        GroupSettings {
            keep_together: on("keepTogether"),
            min_details: v["minDetails"].as_u64().unwrap_or(0) as usize,
            prevent_orphan_footer: on("preventOrphanFooter"),
            footer_position: POSITIONS
                .iter()
                .find(|(n, _)| v["footerPosition"].as_str() == Some(n))
                .map(|(_, p)| *p)
                .unwrap_or_default(),
            reset_page_number: on("resetPageNumber"),
            reprint_header_on_each_column: on("reprintHeaderOnEachColumn"),
        }
    }
}

/// The settings of the groups of `report`, in order; empty when none has any.
fn settings_of(report: &Report) -> Vec<GroupSettings> {
    let kept = report.parameters.iter().find(|p| p.name == GROUP_SETTINGS).and_then(|p| p.default.as_ref());
    match kept {
        Some(Expr::Lit(Value::Json(by_name))) => {
            report.groups.iter().map(|g| by_name.get(&g.name).map(GroupSettings::from_json).unwrap_or_default()).collect()
        }
        _ => Vec::new(),
    }
}

/// Whether the groups of `report` have a say in where its pages end or what is printed again on
/// them: a subreport or table is then filled a page at a time.
pub(super) fn ask_of_pages(report: &Report) -> bool {
    let has_bands = |g: &Group| !(g.header.is_empty() && g.footer.is_empty());
    !settings_of(report).is_empty()
        || report.groups.iter().any(|g| {
            g.start_new_page
                || g.start_new_column
                || (has_bands(g) && (g.reprint_header_on_each_page || g.min_height_to_start_new_page > 0.0))
        })
}

/// Bands on a page that may have to move together (JasperReports' `ElementRange`): the items
/// `first..end` of the page, from `top` to `bottom`, in the column `column`.
#[derive(Debug, Clone, PartialEq)]
struct Range {
    page: usize,
    column: u32,
    top: f32,
    bottom: f32,
    first: usize,
    end: usize,
}

/// The footers going to the bottom of the page (`GroupFooterElementRange`).
#[derive(Debug, Clone)]
struct Footers {
    range: Range,
    /// How they go, as the outermost footer so far says, and the position of the group whose
    /// footer is being printed.
    position: FooterPosition,
    current: FooterPosition,
}

/// What a page that ends takes with it.
struct Taken {
    range: Range,
    items: Vec<PrintItem>,
    /// The texts among them still waiting for their value (counted from the first of the
    /// items), and whether they wait for the end of the report.
    waiting: Vec<(usize, DeferredText, bool)>,
}

/// What moves on to the next page or column.
#[derive(Default)]
pub(super) struct Moving {
    parts: Vec<Taken>,
    group: Option<usize>,
    /// The position of the group footer being printed, which goes on there.
    footer: Option<FooterPosition>,
}

/// What a filler remembers of the bands that may have to move.
#[derive(Default)]
pub(super) struct Kept {
    /// By group; empty when no group of the report has any of these settings: nothing is
    /// remembered then.
    settings: Vec<GroupSettings>,
    /// By group: its bands since it started on this page, while they are to be kept together or
    /// it has too few rows.
    groups: Vec<Option<Range>>,
    /// By group: its rows so far.
    details: Vec<usize>,
    /// The last row, when all of it is on this page.
    detail: Option<Range>,
    /// While footers that must not be alone print: the row above them, and the footers.
    orphan_detail: Option<Range>,
    orphan_footers: Option<Range>,
    footers: Option<Footers>,
    /// The column footer of the column that ends, when it floats.
    float_footer: Option<Range>,
    /// The footer being printed is split where it is, however little of it fits.
    pub split_here: bool,
}

impl Kept {
    pub fn new(report: &Report) -> Kept {
        let settings = settings_of(report);
        Kept { groups: vec![None; settings.len()], details: vec![0; settings.len()], settings, ..Kept::default() }
    }

    fn none(&self) -> bool {
        self.settings.is_empty()
    }

    pub fn setting(&self, group: usize) -> GroupSettings {
        self.settings.get(group).cloned().unwrap_or_default()
    }

    /// Whether the group has the rows it must have where it starts, not counting the last
    /// `less` of them.
    fn enough(&self, group: usize, less: usize) -> bool {
        let min = self.settings[group].min_details;
        min == 0 || self.details[group] >= min + less
    }

    /// Whether what the group has on this page goes with it when the page ends.
    fn moves(&self, group: usize) -> bool {
        self.groups[group].is_some() && (self.settings[group].keep_together || !self.enough(group, 0))
    }

    /// The group that moves when the page ends now: the outermost to be kept together or short
    /// of rows, or one around it left short of rows by what moves.
    fn moving_group(&self) -> Option<usize> {
        let first = (0..self.settings.len()).find(|&g| self.moves(g));
        if first.is_none() && self.orphan_detail.is_none() {
            return None;
        }
        let rows = first.map_or(0, |g| self.details[g]).max(usize::from(self.orphan_detail.is_some()));
        let around = first.unwrap_or(self.settings.len());
        (0..around).find(|&g| self.groups[g].is_some() && !self.enough(g, rows)).or(first)
    }

    /// Whether a band that does not fit goes to the next page rather than being split here.
    pub fn moves_whole(&self) -> bool {
        !self.none() && (self.orphan_detail.is_some() || (0..self.settings.len()).any(|g| self.moves(g)))
    }

    /// Whether a new page or column does not print the header of `group` again: it moves there
    /// with the group, or one around it does.
    pub fn header_moves(&self, group: usize) -> bool {
        !self.none() && (0..=group).any(|g| self.moves(g))
    }
}

impl<'a> Filler<'a> {
    /// The current position, as a range with nothing in it yet.
    fn here(&self) -> Range {
        let local = self.pages.len() - 1;
        let end = self.pages[local].items.len();
        Range { page: self.page_base + local, column: self.column, top: self.offset_y, bottom: self.offset_y, first: end, end }
    }

    /// `range` down to the current position.
    fn expanded(&self, mut range: Range) -> Range {
        let here = self.here();
        range.bottom = here.bottom;
        // One left on an earlier page has nothing to move any more.
        range.end = if range.page == here.page { here.end } else { range.first };
        range
    }

    /// `range` down to the current position, if still in its page and column.
    fn expanded_here(&self, range: Range) -> Range {
        if range.page == self.page_base + self.pages.len() - 1 && range.column == self.column {
            self.expanded(range)
        } else {
            range
        }
    }

    /// The page (or column) is about to end: what may move goes down to here.
    pub(super) fn keep_until_here(&mut self) -> Moving {
        if self.kept.none() {
            return Moving::default();
        }
        for g in 0..self.kept.groups.len() {
            if let Some(range) = self.kept.groups[g].take() {
                self.kept.groups[g] = Some(self.expanded(range));
            }
        }
        let mut footer = None;
        if let Some(mut f) = self.kept.footers.take() {
            footer = Some(f.current);
            f.range = self.expanded(f.range);
            self.kept.footers = Some(f);
        }
        if let Some(range) = self.kept.orphan_footers.take() {
            self.kept.orphan_footers = Some(self.expanded(range));
        } else if let Some(range) = self.kept.orphan_detail.take() {
            self.kept.orphan_detail = Some(self.expanded(range));
        }
        self.kept.float_footer = None;
        Moving { footer, ..Moving::default() }
    }

    /// Moves the items of a range down by `dy` (up when negative), with the texts among them
    /// still to be written.
    fn shift(&mut self, range: &Range, dy: f32) {
        if range.page < self.page_base || dy == 0.0 {
            return;
        }
        let items = &mut self.pages[range.page - self.page_base].items;
        let end = range.end.min(items.len());
        for item in &mut items[range.first.min(end)..end] {
            translate(item, 0.0, dy);
        }
        for p in self.pending.iter_mut().chain(&mut self.pending_final) {
            if p.page == range.page && (range.first..range.end).contains(&p.item) {
                p.text.y += dy;
            }
        }
    }

    /// Puts the group footers that go at the bottom of the page there: right above `limit`,
    /// where the column footer starts. Whether there were any.
    pub(super) fn settle_footers(&mut self, limit: f32) -> bool {
        let Some(f) = self.kept.footers.take() else { return false };
        // A page with no end (a report that ignores pagination, a subreport measured whole) has
        // no bottom: they stay where they are.
        if f.position != FooterPosition::Normal && limit < crate::pagination::UNPAGED_HEIGHT / 2.0 {
            self.shift(&f.range, limit - f.range.bottom);
            return true;
        }
        false
    }

    /// The column footer, just printed from item `first` on where the column's bands end,
    /// follows them when some of them leave the page.
    pub(super) fn float_footer(&mut self, first: usize, top: f32) {
        if !self.kept.none() {
            let mut range = self.here();
            (range.first, range.top) = (first, top);
            // Across the page, the footers of all the columns.
            if let Some(before) = self.kept.float_footer.take().filter(|b| self.report.horizontal && b.page == range.page) {
                (range.first, range.column) = (before.first, before.column);
            }
            self.kept.float_footer = Some(range);
        }
    }

    /// Takes off the page that ends what goes to the next one.
    pub(super) fn take_moving(&mut self, moving: &mut Moving) {
        if self.kept.none() {
            return;
        }
        moving.group = self.kept.moving_group();
        let ranges = match moving.group {
            Some(g) => vec![self.kept.groups[g].clone()],
            None => vec![self.kept.orphan_detail.clone(), self.kept.orphan_footers.clone()],
        };
        let ranges: Vec<Range> = ranges.into_iter().flatten().collect();
        let Some(first) = ranges.first() else { return };
        if let Some(float) = self.kept.float_footer.take() {
            // Across the page, only from the row that leaves on.
            let to = match ranges.get(1) {
                _ if !self.report.horizontal || first.column == 0 => Some(first.top),
                Some(footers) => Some(footers.top),
                None => None,
            };
            if let Some(to) = to {
                self.shift(&float, to - float.top);
            }
        }
        // The last one first, so that the places of the others stay good.
        moving.parts = ranges.into_iter().rev().map(|r| self.take(r)).collect();
        moving.parts.reverse();
    }

    fn take(&mut self, range: Range) -> Taken {
        let mut taken = Taken { items: Vec::new(), waiting: Vec::new(), range };
        let range = &taken.range;
        if range.page < self.page_base {
            return taken;
        }
        let items = &mut self.pages[range.page - self.page_base].items;
        let end = range.end.min(items.len());
        let first = range.first.min(end);
        taken.items = items.drain(first..end).collect();
        for (list, last) in [(&mut self.pending, false), (&mut self.pending_final, true)] {
            if !list.iter().rev().take_while(|p| p.page >= range.page).any(|p| p.item >= first) {
                continue;
            }
            for mut p in std::mem::take(list) {
                if p.page == range.page && p.item >= end {
                    p.item -= end - first;
                } else if p.page == range.page && p.item >= first {
                    taken.waiting.push((p.item - first, p.text, last));
                    continue;
                }
                list.push(p);
            }
        }
        taken
    }

    /// Puts what left the page before under the headers of the new page or column.
    pub(super) fn put_moving(&mut self, moving: Moving) {
        if self.kept.none() {
            return;
        }
        self.kept.orphan_detail = None;
        self.kept.orphan_footers = None;
        self.kept.detail = None;
        if let Some(g) = moving.group {
            self.kept.groups[g] = None;
        }
        if moving.parts.is_empty() {
            if let Some(position) = moving.footer.filter(|p| *p != FooterPosition::Normal) {
                // The rest of a footer that goes at the bottom goes there on this page too.
                self.kept.footers = Some(Footers { range: self.here(), position, current: position });
            }
            return;
        }
        let r = self.report;
        for part in moving.parts {
            let dx = (self.column as f32 - part.range.column as f32) * (r.column_width + r.column_spacing);
            let dy = self.offset_y - part.range.top;
            let local = self.pages.len() - 1;
            let (page, base) = (self.page_base + local, self.pages[local].items.len());
            for mut item in part.items {
                translate(&mut item, dx, dy);
                self.pages[local].items.push(item);
            }
            for (item, mut text, last) in part.waiting {
                text.x += dx;
                text.y += dy;
                let list = if last { &mut self.pending_final } else { &mut self.pending };
                list.push(Pending { page, item: base + item, text });
            }
            self.offset_y += part.range.bottom - part.range.top;
            if let Some(s) = &mut self.sub {
                s.extents[local] = s.extents[local].max(self.offset_y);
            }
        }
        self.page_has_content = true;
        self.first_on_page = false;
        self.first_on_column = false;
    }

    /// Before each band of a group's header (after the break that gives it room): from here on
    /// the group may have to move. Whether it may.
    pub(super) fn keep_group(&mut self, group: usize) {
        if self.kept.none() {
            return;
        }
        let s = &self.kept.settings[group];
        if ((s.keep_together && !self.new_column) || s.min_details > 0) && self.kept.groups[group].is_none() {
            let mut range = self.here();
            if let Some((top, height)) = self.row {
                // In the middle of a row across the page: from under it.
                (range.top, range.bottom) = (top + height, top + height);
            }
            self.kept.groups[group] = Some(range);
        }
    }

    /// The group starts: it has no rows yet.
    pub(super) fn keep_starts(&mut self, group: usize) {
        if let Some(n) = self.kept.details.get_mut(group) {
            *n = 0;
        }
    }

    /// The detail bands of a record in a report whose groups have these settings, as
    /// [`Filler::run`] prints them, remembering where the record is.
    pub(super) fn print_kept_detail(&mut self) -> Result<()> {
        let mode = Values::Estimated;
        self.kept.detail = None;
        let (mut keep, mut printed) = (true, false);
        for band in &self.report.detail {
            if !self.band_prints(band, mode)? {
                continue;
            }
            while self.lacks_room(break_height(band)) {
                self.band_moves_on(mode, true)?;
            }
            if keep && self.kept.detail.is_none() {
                self.kept.detail = Some(self.here());
            }
            self.print_body_band(band, mode)?;
            // A record that went on over a break stays there.
            keep &= self.kept.detail.is_some();
            self.keep_detail_here();
            printed = true;
            self.record_started = true;
        }
        if printed {
            self.keep_row();
        }
        Ok(())
    }

    /// Where a row filled across the page starts, and where one of its bands ends.
    pub(super) fn keep_detail_from(&mut self, top: f32) {
        if !self.kept.none() {
            let mut here = self.here();
            (here.top, here.bottom) = (top, top);
            self.kept.detail = Some(here);
        }
    }

    pub(super) fn keep_detail_to(&mut self, bottom: f32) {
        if let Some(range) = self.kept.detail.take() {
            let mut range = self.expanded_here(range);
            range.bottom = bottom;
            self.kept.detail = Some(range);
        }
    }

    fn keep_detail_here(&mut self) {
        if let Some(range) = self.kept.detail.take() {
            self.kept.detail = Some(self.expanded_here(range));
        }
    }

    /// A row of the data is printed.
    pub(super) fn keep_row(&mut self) {
        self.kept.details.iter_mut().for_each(|n| *n += 1);
    }

    /// Whether records are printed with [`Filler::print_kept_detail`].
    pub(super) fn keeps_rows(&self) -> bool {
        !self.kept.none()
    }

    /// A group starts here only with `least` points left. In a subreport laid out as if all of it
    /// went on one page, whether there are shows only where it is printed: the page says so.
    pub(super) fn needs_room(&mut self, least: f32) {
        if self.body_limit().is_finite() {
            return;
        }
        let r = self.report;
        let footers: f32 = [&r.column_footer, &r.page_footer].into_iter().flatten().map(|b| b.height).sum();
        let needs = self.offset_y + least + footers + r.margins.bottom;
        let local = self.pages.len() - 1;
        if let Some(s) = &mut self.sub {
            s.needs.resize(s.needs.len().max(local + 1), 0.0);
            s.needs[local] = s.needs[local].max(needs);
        }
    }

    /// Ends the column when `need` points do not fit in it, unless nothing is above and the next
    /// one would have no more room.
    pub(super) fn make_room(&mut self, need: f32, mode: Values) -> Result<()> {
        // Again where what moves to the next page leaves no room there either.
        while self.lacks_room(need) {
            self.column_break_to(self.break_values(mode), mode)?;
        }
        Ok(())
    }

    fn lacks_room(&self, need: f32) -> bool {
        need > self.body_limit() - self.offset_y + 1e-3 && (self.page_used() || self.moves_on_from_empty())
    }

    /// The bands of the footer of `group`, one of those from `from` on that end, the last of
    /// which with `preventOrphanFooter` is `orphans` (JRVerticalFiller.fillGroupFooter).
    pub(super) fn print_kept_footer(&mut self, group: usize, orphans: Option<usize>, mode: Values) -> Result<()> {
        let r = self.report;
        let guarded = orphans.is_some_and(|level| group >= level);
        if !guarded {
            self.keep_no_orphans();
        }
        let position = self.kept.settings[group].footer_position;
        for band in &r.groups[group].footer {
            if !self.band_prints(band, mode)? {
                continue;
            }
            if guarded && self.kept.orphan_detail.is_none() {
                self.kept.orphan_detail = self.kept.detail.clone();
            }
            if self.lacks_room(break_height(band)) {
                self.band_moves_on(mode, true)?;
                // It moves on once: where what moved with it leaves no room either, it is split.
                self.kept.split_here = self.lacks_room(break_height(band));
            }
            if position != FooterPosition::Normal && self.kept.footers.is_none() {
                self.kept.footers = Some(Footers { range: self.here(), position, current: position });
            }
            if let Some(f) = &mut self.kept.footers {
                f.current = position;
            }
            if self.kept.orphan_detail.is_some() {
                self.kept.orphan_footers = Some(match self.kept.orphan_footers.take() {
                    Some(range) => self.expanded_here(range),
                    None => self.here(),
                });
            }
            let printed = self.print_body_band(band, mode);
            self.kept.split_here = false;
            printed?;
            if let Some(mut f) = self.kept.footers.take() {
                f.range = self.expanded_here(f.range);
                match position {
                    FooterPosition::StackAtBottom | FooterPosition::ForceAtBottom => f.position = position,
                    FooterPosition::CollateAtBottom => {}
                    // A footer that stays keeps those inside it from going down without it.
                    FooterPosition::Normal if f.position == FooterPosition::CollateAtBottom => continue,
                    FooterPosition::Normal => {}
                }
                self.kept.footers = Some(f);
            }
        }
        if self.kept.footers.as_ref().is_some_and(|f| f.position == FooterPosition::ForceAtBottom) {
            self.end_column_at_footers();
        }
        self.kept.groups[group] = None;
        Ok(())
    }

    /// The group ends without printing its footer.
    pub(super) fn end_kept_group(&mut self, group: usize) {
        if let Some(range) = self.kept.groups.get_mut(group) {
            *range = None;
        }
    }

    /// Across the page, whether the groups from `from` on print something where they end and
    /// start: the next record then starts a row, else it goes on in the same one
    /// (`JRHorizontalFiller.fillDetail` looks only at where the last one ended).
    pub(super) fn row_ends(&self, from: usize, ending: bool) -> Result<bool> {
        if self.row.is_none() {
            return Ok(true);
        }
        for (g, group) in self.report.groups.iter().enumerate().skip(from) {
            if group.start_new_page || group.start_new_column || self.kept.setting(g).reset_page_number {
                return Ok(true);
            }
            for (bands, mode, prints) in [(&group.footer, Values::Old, ending), (&group.header, Values::Committed, true)] {
                for band in bands.iter().filter(|_| prints) {
                    if self.band_prints(band, mode)? {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// The footers at the bottom of the page end it: nothing goes under them.
    pub(super) fn end_column_at_footers(&mut self) {
        self.summary_under_footers(self.body_limit());
    }

    /// The summary goes on a page with footers at its bottom, right above `limit`: under them,
    /// where nothing fits.
    pub(super) fn summary_under_footers(&mut self, limit: f32) {
        if !limit.is_finite() && self.kept.footers.is_some() && self.breaks().on {
            // A subreport laid out as if all of it went on one page: its page ends at the bottom of
            // the room it will be given.
            self.band_space(limit);
        }
        if self.settle_footers(limit) {
            self.offset_y = limit;
            let local = self.pages.len() - 1;
            if let Some(s) = &mut self.sub {
                s.extents[local] = s.extents[local].max(limit);
            }
        }
    }

    fn keep_no_orphans(&mut self) {
        self.kept.orphan_detail = None;
        self.kept.orphan_footers = None;
        self.kept.detail = None;
    }

    /// The footers of the groups that end have printed; `last` at the end of the report, whose
    /// summary decides where the footers at the bottom of the page go.
    pub(super) fn end_kept_footers(&mut self, last: bool) {
        self.keep_no_orphans();
        if !last {
            self.end_column_at_footers();
        }
    }

    /// The innermost group from `from` on whose footer must not be alone.
    pub(super) fn orphan_level(&self, from: usize) -> Option<usize> {
        (from..self.kept.settings.len()).rev().find(|&g| self.kept.settings[g].prevent_orphan_footer)
    }
}
