use crate::core::config::DisplayMode;
use crate::modules::terminal_log::LogLine;
use eframe::egui;
use memchr::memmem::Finder;
use regex_automata::meta::{Config as RegexConfig, Regex};
use regex_automata::util::syntax::Config as SyntaxConfig;
use std::collections::HashMap;
use std::ops::Range;
use xilink_i18n::tr;
use xilink_ui::{controls, Icon, ThemeConfig};

const REGEX_SIZE_LIMIT: usize = setting!(filter.regex_size_mib) * 1024 * 1024;
const MAX_RULES: usize = setting!(filter.max_rules);
const ASCII_BLOCK: usize = setting!(filter.ascii_block_bytes);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FilterCombine {
    #[default]
    Any,
    All,
}

#[derive(Clone, Debug)]
pub(crate) struct FilterRule {
    pub(crate) id: u64,
    pub(crate) enabled: bool,
    pub(crate) exclude: bool,
    pub(crate) query: String,
}

// Local to one row. Exclusions and inclusions can share conversions without
// retaining copies of the history or reusing text after a rollover.
struct MatchRow<'a> {
    line: &'a LogLine,
    ascii: Vec<u8>,
    unicode: Option<String>,
    #[cfg(test)]
    folded_bytes: usize,
}

impl MatchRow<'_> {
    fn contains_ascii(&mut self, finder: &Finder<'_>) -> bool {
        let raw = self.line.raw_bytes();
        let len = finder.needle().len();
        if len > raw.len() {
            return false;
        }
        // If a previous rule folded the whole row, its buffer is still valid.
        if self.ascii.len() == raw.len() {
            return finder.find(&self.ascii).is_some();
        }

        // Overlap by len - 1 so boundary matches survive. Each input byte is
        // visited at most twice, even for keywords longer than the block.
        let step = ASCII_BLOCK.max(len);
        for start in (0..=raw.len() - len).step_by(step) {
            let end = (start + step + len - 1).min(raw.len());
            self.ascii.clear();
            self.ascii.extend_from_slice(&raw[start..end]);
            self.ascii.make_ascii_lowercase();
            #[cfg(test)]
            {
                self.folded_bytes += self.ascii.len();
            }
            if finder.find(&self.ascii).is_some() {
                return true;
            }
        }
        false
    }
}

enum Matcher {
    ExactBytes(Finder<'static>),
    AsciiInsensitive(Finder<'static>),
    UnicodeInsensitive(Finder<'static>),
    HexBytes(Finder<'static>),
    ExactText(Finder<'static>),
    Regex(Regex),
}

impl Matcher {
    fn matches(&self, row: &mut MatchRow<'_>) -> bool {
        match self {
            Self::ExactBytes(finder) | Self::HexBytes(finder) => {
                finder.find(row.line.raw_bytes()).is_some()
            }
            Self::AsciiInsensitive(finder) => row.contains_ascii(finder),
            Self::UnicodeInsensitive(finder) => {
                let text = row
                    .unicode
                    .get_or_insert_with(|| row.line.body().to_lowercase());
                finder.find(text.as_bytes()).is_some()
            }
            Self::ExactText(finder) => finder.find(row.line.body().as_bytes()).is_some(),
            Self::Regex(re) => re.is_match(row.line.body()),
        }
    }

    fn context(&self) -> usize {
        match self {
            Self::ExactBytes(f) | Self::AsciiInsensitive(f) | Self::ExactText(f) => {
                f.needle().len() - 1
            }
            Self::HexBytes(f) => f.needle().len() * 3,
            Self::UnicodeInsensitive(f) => f.needle().len() * 4,
            Self::Regex(_) => setting!(filter.regex_context_bytes),
        }
    }

    fn mark(
        &self,
        line: &LogLine,
        window: Range<usize>,
        marks: &mut Marks<'_>,
        regex_budget: &mut usize,
    ) {
        let body = line.body();
        let base = window.start;
        match self {
            Self::ExactBytes(finder) | Self::ExactText(finder) => {
                for at in finder.find_iter(&body.as_bytes()[window]) {
                    marks.set(base + at..base + at + finder.needle().len());
                }
            }
            Self::AsciiInsensitive(finder) => {
                let folded = body.as_bytes()[window].to_ascii_lowercase();
                for at in finder.find_iter(&folded) {
                    marks.set(base + at..base + at + finder.needle().len());
                }
            }
            Self::UnicodeInsensitive(finder) => {
                collect_unicode_insensitive(&body[window], finder, base, marks);
            }
            Self::HexBytes(finder) => {
                // Displayed HEX uses two digits per byte with a space between pairs.
                let first = base / 3;
                let bytes = &line.raw_bytes()[first..window.end.div_ceil(3)];
                for at in finder.find_iter(bytes) {
                    let start = (first + at) * 3;
                    marks.set(start..start + finder.needle().len() * 3 - 1);
                }
            }
            Self::Regex(re) => {
                // Keep anchors and word boundaries relative to the original string.
                // Successive regex searches can rescan the entire window for each hit.
                let cost = window.len();
                let input = regex_automata::Input::new(body).span(window);
                for m in re.find_iter(input).take(*regex_budget / cost) {
                    *regex_budget -= cost;
                    marks.set(m.start()..m.end());
                }
            }
        }
    }
}

// Only decoration is budgeted. Filtering and copying always use the complete record.
const MAX_VISIBLE_BYTES: usize = setting!(filter.visible_bytes);
const HIGHLIGHT_SCAN_BYTES: usize = setting!(filter.highlight_scan_kib) * 1024;
const HIGHLIGHT_RANGES: usize = setting!(filter.highlight_ranges);

pub(crate) struct Highlighter<'a> {
    rules: &'a [Matcher],
    remaining_bytes: usize,
    remaining_ranges: usize,
    regex_budget: usize,
    mask: Vec<bool>,
}

// A byte mask unions adjacent and overlapping hits as they arrive, across all rules.
struct Marks<'a> {
    start: usize,
    bytes: &'a mut [bool],
}

impl Marks<'_> {
    fn set(&mut self, hit: Range<usize>) {
        let start = hit.start.saturating_sub(self.start);
        let end = hit.end.saturating_sub(self.start).min(self.bytes.len());
        if start < end {
            self.bytes[start..end].fill(true);
        }
    }
}

impl Highlighter<'_> {
    pub(crate) fn collect(
        &mut self,
        line: &LogLine,
        visible: Range<usize>,
        out: &mut Vec<Range<usize>>,
    ) {
        if self.rules.is_empty() || self.remaining_bytes == 0 || self.remaining_ranges == 0 {
            return;
        }
        let base = line.body_offset();
        let body = line.body();
        let start = body.ceil_char_boundary(visible.start.saturating_sub(base));
        let end = body.floor_char_boundary(
            visible
                .end
                .saturating_sub(base)
                .min(start + MAX_VISIBLE_BYTES),
        );
        if start >= end {
            return;
        }
        self.mask.clear();
        self.mask.resize(end - start, false);
        let mut marks = Marks {
            start,
            bytes: &mut self.mask,
        };
        for rule in self.rules {
            // Include neighboring bytes for hits crossing either viewport edge.
            let pad = rule.context().min(MAX_VISIBLE_BYTES);
            let window = body.floor_char_boundary(start.saturating_sub(pad))
                ..body.ceil_char_boundary(end + pad);
            if window.len() > self.remaining_bytes {
                self.remaining_bytes = 0;
                break;
            }
            self.remaining_bytes -= window.len();
            rule.mark(line, window, &mut marks, &mut self.regex_budget);
            if marks.bytes.iter().all(|&marked| marked) {
                break;
            }
        }
        let mut offset = base + start;
        for run in self.mask.chunk_by(|a, b| a == b) {
            if run[0] {
                out.push(offset..offset + run.len());
                self.remaining_ranges -= 1;
                if self.remaining_ranges == 0 {
                    break;
                }
            }
            offset += run.len();
        }
    }
}

#[derive(Default)]
struct CompiledFilter {
    includes: Vec<Matcher>,
    excludes: Vec<Matcher>,
    errors: Vec<Option<String>>,
}

impl CompiledFilter {
    fn is_active(&self) -> bool {
        !self.includes.is_empty() || !self.excludes.is_empty()
    }

    fn matches(&self, line: &LogLine, combine: FilterCombine) -> bool {
        if !self.is_active() {
            return true;
        }
        let mut row = MatchRow {
            line,
            ascii: Vec::new(),
            unicode: None,
            #[cfg(test)]
            folded_bytes: 0,
        };
        if self.excludes.iter().any(|rule| rule.matches(&mut row)) {
            return false;
        }
        if self.includes.is_empty() {
            return true;
        }
        match combine {
            FilterCombine::Any => self.includes.iter().any(|rule| rule.matches(&mut row)),
            FilterCombine::All => self.includes.iter().all(|rule| rule.matches(&mut row)),
        }
    }
}

pub(crate) struct FilterState {
    #[cfg(test)]
    pub(crate) rows_checked: usize,
    rules: Vec<FilterRule>,
    next_id: u64,
    combine: FilterCombine,
    match_case: bool,
    use_regex: bool,
    highlight: bool,
    revision: u64,
    focus_rule: Option<u64>,
    compiled_key: Option<(u64, DisplayMode)>,
    compiled: CompiledFilter,
}

impl Default for FilterState {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            rows_checked: 0,
            rules: Vec::new(),
            next_id: 1,
            combine: FilterCombine::Any,
            match_case: false,
            use_regex: false,
            highlight: true,
            revision: 0,
            focus_rule: None,
            compiled_key: None,
            compiled: CompiledFilter::default(),
        }
    }
}

impl FilterState {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn request_focus_first(&mut self) {
        if let Some(first) = self.rules.first() {
            self.focus_rule = Some(first.id);
        }
    }

    pub(crate) fn is_filtering(&mut self, mode: DisplayMode) -> bool {
        self.ensure_compiled(mode);
        self.compiled.is_active()
    }

    pub(crate) fn matches(&mut self, line: &LogLine, mode: DisplayMode) -> bool {
        #[cfg(test)]
        {
            self.rows_checked += 1;
        }
        self.ensure_compiled(mode);
        self.compiled.matches(line, self.combine)
    }

    pub(crate) fn highlighter(&self, mode: DisplayMode) -> Highlighter<'_> {
        let enabled = self.highlight && self.compiled_key == Some((self.revision, mode));
        Highlighter {
            rules: if enabled {
                &self.compiled.includes
            } else {
                &[]
            },
            remaining_bytes: HIGHLIGHT_SCAN_BYTES,
            remaining_ranges: HIGHLIGHT_RANGES,
            regex_budget: setting!(filter.regex_budget_mib) * 1024 * 1024,
            mask: Vec::new(),
        }
    }

    pub(crate) fn ensure_compiled(&mut self, mode: DisplayMode) {
        let key = (self.revision, mode);
        if self.compiled_key == Some(key) {
            return;
        }
        let mut compiled = CompiledFilter {
            includes: Vec::new(),
            excludes: Vec::new(),
            errors: vec![None; self.rules.len()],
        };
        let mut seen = HashMap::new();
        for (index, rule) in self.rules.iter().enumerate() {
            if !rule.enabled || rule.query.is_empty() {
                continue;
            }
            // Share the matcher, but keep diagnostics on every duplicate editor.
            if let Some(previous) = seen.insert((rule.exclude, rule.query.as_str()), index) {
                compiled.errors[index] = compiled.errors[previous].clone();
                continue;
            }
            match compile_matcher(&rule.query, mode, self.match_case, self.use_regex) {
                Ok(Some(matcher)) => {
                    if rule.exclude {
                        compiled.excludes.push(matcher);
                    } else {
                        compiled.includes.push(matcher);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    compiled.errors[index] = Some(tr!(filter.invalid_regex, error = error));
                }
            }
        }
        self.compiled = compiled;
        self.compiled_key = Some(key);
    }

    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn add_rule(&mut self) {
        if self.rules.len() >= MAX_RULES {
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.rules.push(FilterRule {
            id,
            enabled: true,
            exclude: false,
            query: String::new(),
        });
        self.focus_rule = Some(id);
        self.bump();
    }

    pub(crate) fn show_panel(
        &mut self,
        ui: &mut egui::Ui,
        t: &ThemeConfig,
        mode: DisplayMode,
        matched_count: usize,
        total_count: usize,
    ) -> bool {
        self.ensure_compiled(mode);
        let mut close_requested = false;
        let filtering = self.compiled.is_active();

        // Header row: icon + title on left, optional count + collapse button on right
        ui.horizontal(|ui| {
            controls::heading(ui, t, Icon::Filter, tr!(filter.title));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let collapse =
                    controls::IconButton::new(t, Icon::ChevronRight, tr!(filter.collapse))
                        .id("collapse-filter")
                        .show(ui);
                if collapse.clicked() {
                    close_requested = true;
                }
                if filtering {
                    controls::label(
                        ui,
                        controls::secondary(t, format!("{matched_count} / {total_count}")),
                    );
                }
            });
        });
        controls::divider(ui, t);

        // The scroll margin is part of the 8-point gap below this divider, matching the left sidebar.
        ui.add_space(-f32::from(ui.spacing().scroll.content_margin.top));

        let include_count = self
            .rules
            .iter()
            .filter(|r| r.enabled && !r.exclude && !r.query.is_empty())
            .count();
        let show_combine = include_count >= 2;

        let placeholder = if self.use_regex {
            tr!(filter.placeholder_regex)
        } else if mode == DisplayMode::Hex {
            tr!(filter.placeholder_hex)
        } else {
            tr!(filter.placeholder_utf8)
        };

        let mut remove_index = None;
        let mut add_requested = false;
        let mut changed = false;
        let mut highlight_changed = false;
        let focus_target = self.focus_rule.take();

        controls::vertical_scroll_area()
            .id_salt("filter-rules")
            .min_scrolled_height(0.)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let inner_w = ui.available_width();
                for index in 0..self.rules.len() {
                    let error = self.compiled.errors.get(index).and_then(Option::as_deref);
                    let rule = &mut self.rules[index];
                    let outcome = controls::filter_rule_row(
                        ui,
                        controls::FilterRuleProps {
                            theme: t,
                            id: egui::IdSalt::new(("filter-rule", rule.id)),
                            width: inner_w,
                            enabled: &mut rule.enabled,
                            is_exclude: &mut rule.exclude,
                            query: &mut rule.query,
                            placeholder,
                            include_label: tr!(filter.include),
                            exclude_label: tr!(filter.exclude),
                            switch_to_exclude: tr!(filter.switch_to_exclude),
                            switch_to_include: tr!(filter.switch_to_include),
                            toggle_label: tr!(filter.toggle_rule),
                            remove_label: tr!(filter.remove_rule),
                            error,
                            request_focus: focus_target == Some(rule.id),
                        },
                    );
                    if outcome.changed {
                        changed = true;
                    }
                    if outcome.submitted {
                        add_requested = true;
                    }
                    if outcome.remove {
                        remove_index = Some(index);
                    }
                }
                if self.rules.len() < MAX_RULES
                    && controls::Button::new(t, tr!(filter.add_rule))
                        .id("add-filter-rule")
                        .icon(Icon::Plus)
                        .show_width(ui, inner_w)
                        .clicked()
                {
                    add_requested = true;
                }

                ui.add_space(4.);
                controls::divider(ui, t);
                ui.add_space(4.);

                if show_combine
                    && controls::filter_choice_row(
                        ui,
                        t,
                        "filter-combine",
                        inner_w,
                        tr!(filter.combine),
                        &[
                            (FilterCombine::Any, tr!(filter.match_any)),
                            (FilterCombine::All, tr!(filter.match_all)),
                        ],
                        &mut self.combine,
                    )
                {
                    changed = true;
                }

                let case_enabled = self.use_regex || mode == DisplayMode::Ascii;
                ui.add_enabled_ui(case_enabled, |ui| {
                    if controls::switch(
                        ui,
                        t,
                        inner_w,
                        tr!(filter.match_case),
                        &mut self.match_case,
                    )
                    .changed()
                    {
                        changed = true;
                    }
                });
                if controls::switch(ui, t, inner_w, tr!(filter.use_regex), &mut self.use_regex)
                    .changed()
                {
                    changed = true;
                }
                highlight_changed =
                    controls::switch(ui, t, inner_w, tr!(filter.highlight), &mut self.highlight)
                        .changed();
            });

        if let Some(index) = remove_index {
            self.rules.remove(index);
            changed = true;
        }
        if add_requested {
            self.add_rule();
            changed = false; // add_rule already bumped revision
        }
        if changed {
            self.bump();
        }
        if changed || add_requested || highlight_changed || close_requested {
            ui.ctx().request_discard("filter panel updated");
        }

        close_requested
    }
}

fn compile_matcher(
    query: &str,
    mode: DisplayMode,
    match_case: bool,
    use_regex: bool,
) -> Result<Option<Matcher>, String> {
    if query.is_empty() {
        return Ok(None);
    }
    if use_regex {
        let re = Regex::builder()
            .syntax(SyntaxConfig::new().case_insensitive(!match_case))
            .configure(RegexConfig::new().nfa_size_limit(Some(REGEX_SIZE_LIMIT)))
            .build(query)
            .map_err(|err| err.to_string())?;
        return Ok(Some(Matcher::Regex(re)));
    }
    match mode {
        DisplayMode::Hex => {
            if let Some(bytes) = parse_relaxed_hex_bytes(query) {
                Ok(Some(Matcher::HexBytes(Finder::new(&bytes).into_owned())))
            } else {
                let upper = query.trim().to_ascii_uppercase();
                Ok((!upper.is_empty())
                    .then(|| Matcher::ExactText(Finder::new(&upper).into_owned())))
            }
        }
        DisplayMode::Ascii => {
            if match_case {
                let finder = Finder::new(query).into_owned();
                // Invalid bytes appear as replacement characters only in the displayed body.
                Ok(Some(if query.contains('\u{FFFD}') {
                    Matcher::ExactText(finder)
                } else {
                    Matcher::ExactBytes(finder)
                }))
            } else if query.is_ascii() {
                if !query.bytes().any(|b| b.is_ascii_alphabetic()) {
                    return Ok(Some(Matcher::ExactBytes(Finder::new(query).into_owned())));
                }
                Ok(Some(Matcher::AsciiInsensitive(
                    Finder::new(&query.to_ascii_lowercase()).into_owned(),
                )))
            } else {
                Ok(Some(Matcher::UnicodeInsensitive(
                    Finder::new(&query.to_lowercase()).into_owned(),
                )))
            }
        }
    }
}

fn parse_relaxed_hex_bytes(query: &str) -> Option<Vec<u8>> {
    let mut digits = Vec::new();
    for ch in query.chars() {
        if ch.is_whitespace() {
            continue;
        }
        digits.push(ch.to_digit(16)? as u8);
    }
    if digits.is_empty() || digits.len() % 2 != 0 {
        return None;
    }
    let (pairs, _) = digits.as_chunks::<2>();
    let mut bytes = Vec::with_capacity(pairs.len());
    for &[high, low] in pairs {
        bytes.push((high << 4) | low);
    }
    Some(bytes)
}

fn collect_unicode_insensitive(
    body: &str,
    finder: &Finder<'_>,
    base: usize,
    marks: &mut Marks<'_>,
) {
    // MatchRow folds whole strings (notably Greek final sigma). Individual
    // mappings give the same encoded lengths, but can differ in spelling.
    let lowered = body.to_lowercase();
    let mut orig_start = Vec::with_capacity(lowered.len());
    for (byte_idx, ch) in body.char_indices() {
        let len: usize = ch.to_lowercase().map(char::len_utf8).sum();
        orig_start.resize(orig_start.len() + len, (byte_idx, byte_idx + ch.len_utf8()));
    }
    for start in finder.find_iter(lowered.as_bytes()) {
        let end = start + finder.needle().len();
        if let (Some(&(orig_s, _)), Some(&(_, orig_e))) =
            (orig_start.get(start), orig_start.get(end.saturating_sub(1)))
        {
            marks.set((base + orig_s)..(base + orig_e));
        }
    }
}

#[cfg(test)]
impl FilterState {
    pub(crate) fn set_rules(&mut self, rules: Vec<FilterRule>) {
        self.rules = rules;
        self.next_id = self.rules.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        self.bump();
    }

    pub(crate) fn set_options(
        &mut self,
        combine: FilterCombine,
        match_case: bool,
        use_regex: bool,
        highlight: bool,
    ) {
        self.combine = combine;
        self.match_case = match_case;
        self.use_regex = use_regex;
        self.highlight = highlight;
        self.bump();
    }

    pub(crate) fn rule_errors(&mut self, mode: DisplayMode) -> &[Option<String>] {
        self.ensure_compiled(mode);
        &self.compiled.errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::terminal_log::{LogCache, Packet};
    use chrono::Local;

    fn line(bytes: &[u8], mode: DisplayMode) -> LogLine {
        let packet = Packet::fragment(Local::now(), bytes.to_vec(), true, Some((1, true)));
        LogCache::default()
            .render([&packet], mode, true)
            .pop()
            .unwrap()
    }

    fn filter(queries: &[&str], regex: bool, mode: DisplayMode) -> FilterState {
        let mut filter = FilterState::default();
        filter.set_rules(
            queries
                .iter()
                .enumerate()
                .map(|(id, query)| FilterRule {
                    id: id as u64,
                    enabled: true,
                    exclude: false,
                    query: query.to_string(),
                })
                .collect(),
        );
        filter.set_options(FilterCombine::Any, false, regex, true);
        assert!(filter.is_filtering(mode));
        filter
    }

    #[test]
    fn ascii_search_bounds_work_and_scratch_space_on_repeated_prefixes() {
        let data = vec![b'A'; 1024 * 1024];
        let record = line(&data, DisplayMode::Ascii);
        for len in [1, 16, 1024, 8191, 8192, 8193, 32768] {
            let mut row = MatchRow {
                line: &record,
                ascii: Vec::new(),
                unicode: None,
                folded_bytes: 0,
            };
            let query = format!("{}B", "A".repeat(len));
            let matcher = compile_matcher(&query, DisplayMode::Ascii, false, false)
                .unwrap()
                .unwrap();
            assert!(!matcher.matches(&mut row));
            assert!(
                (data.len()..=2 * data.len()).contains(&row.folded_bytes),
                "prefix={len}, folded={}",
                row.folded_bytes
            );
            assert!(
                row.ascii.capacity() <= 2 * 8192.max(query.len()),
                "prefix={len}, scratch={}",
                row.ascii.capacity()
            );
        }
    }

    #[test]
    fn distinct_dense_rules_share_one_frame_budget() {
        let mode = DisplayMode::Ascii;
        let data = format!("{}B", "A".repeat(511)).repeat(32);
        let record = line(data.as_bytes(), mode);
        // Vary the rules so deduplication cannot turn this into a single search.
        let queries: Vec<_> = (1..=64).map(|n| format!("{}B", "A".repeat(n))).collect();
        let refs: Vec<_> = queries.iter().map(String::as_str).collect();
        let mut f = filter(&refs, false, mode);
        assert_eq!(f.compiled.includes.len(), 64);
        assert!(f.matches(&record, mode));
        let mut hl = f.highlighter(mode);
        assert!(hl.remaining_bytes <= 512 * 1024);
        assert!(hl.remaining_ranges <= 4096);
        let mut ranges = Vec::new();
        let mut total = 0;
        for _ in 0..64 {
            ranges.clear();
            hl.collect(&record, 5000..9096, &mut ranges);
            total += ranges.len();
            assert!(hl.mask.capacity() <= 4096);
        }
        assert!(total > 0 && total <= 4096);
        assert_eq!(hl.remaining_bytes, 0);
        assert!(ranges.is_empty());
        assert!(f.matches(&record, mode));
    }

    #[test]
    fn repeated_prefix_miss_on_a_megabyte_does_not_rescan_the_keyword() {
        use std::time::{Duration, Instant};
        let mode = DisplayMode::Ascii;
        let row = line(&vec![b'A'; 1024 * 1024], mode);
        let timings = [1, 16, 64, 256, 1024].map(|len| {
            let query = format!("{}B", "A".repeat(len));
            let mut f = filter(&[&query], false, mode);
            let mut samples = [Duration::ZERO; 3];
            for sample in &mut samples {
                let start = Instant::now();
                assert!(!f.matches(&row, mode));
                *sample = start.elapsed();
            }
            samples.sort();
            eprintln!("prefix={len}, median={:?}", samples[1]);
            samples[1]
        });
        // Compare on the same machine, with generous headroom for timer noise.
        assert!(
            timings[4] <= timings[1] * 12 + Duration::from_millis(30),
            "{timings:?}"
        );
    }

    #[test]
    fn repeated_prefix_matches_across_blocks_and_at_the_last_byte() {
        let mode = DisplayMode::Ascii;
        for len in [1, 16, 1024, ASCII_BLOCK + 1] {
            let query = format!("{}B", "a".repeat(len));
            let mut f = filter(&[&query], false, mode);
            let step = ASCII_BLOCK.max(query.len());
            for end in [step, step + 1, step + len, 3 * step] {
                let mut input = vec![b'A'; end];
                assert!(!f.matches(&line(&input, mode), mode));
                input[end - 1] = b'b';
                assert!(f.matches(&line(&input, mode), mode), "len={len}, end={end}");
            }
        }
    }

    #[test]
    fn repeated_prefix_exact_and_hex_match_only_the_complete_bytes() {
        for (mode, query, byte, tail) in [
            (
                DisplayMode::Ascii,
                format!("{}B", "A".repeat(1024)),
                b'A',
                b'B',
            ),
            (
                DisplayMode::Hex,
                format!("{}FE", "FF ".repeat(1024)),
                0xff,
                0xfe,
            ),
        ] {
            let mut f = filter(&[&query], false, mode);
            f.set_options(FilterCombine::Any, true, false, true);
            let mut input = vec![byte; 1024 * 1024];
            assert!(!f.matches(&line(&input, mode), mode));
            *input.last_mut().unwrap() = tail;
            assert!(f.matches(&line(&input, mode), mode));
            if mode == DisplayMode::Ascii {
                *input.last_mut().unwrap() = b'b';
                assert!(!f.matches(&line(&input, mode), mode));
            }
        }
    }

    #[test]
    fn repeated_prefix_rules_reuse_searches_but_keep_exclusions_separate() {
        let mode = DisplayMode::Ascii;
        let query = format!("{}B", "A".repeat(1024));
        let mut f = filter(&[query.as_str(); MAX_RULES], false, mode);
        assert_eq!(f.compiled.includes.len(), 1);
        let record = line(query.as_bytes(), mode);
        assert!(f.matches(&record, mode));
        f.rules[0].exclude = true;
        f.set_options(FilterCombine::All, false, false, true);
        assert!(!f.matches(&record, mode));
        assert_eq!(f.compiled.includes.len(), 1);
        assert_eq!(f.compiled.excludes.len(), 1);
    }

    #[test]
    fn duplicate_regexes_share_matching_and_retain_each_error() {
        let mode = DisplayMode::Ascii;
        let mut f = filter(&["^A", "^A", "[", "["], true, mode);
        assert_eq!(f.compiled.includes.len(), 1);
        assert!(f.compiled.errors[2].is_some());
        assert_eq!(f.compiled.errors[2], f.compiled.errors[3]);
        f.rules[1].exclude = true;
        f.bump();
        assert!(!f.matches(&line(b"AB", mode), mode));
        assert_eq!(f.compiled.excludes.len(), 1);
    }

    #[test]
    fn contextual_lowercase_matches_and_highlights_the_same_text() {
        let mode = DisplayMode::Ascii;
        let word = "\u{039f}\u{03a3}";
        let mut f = filter(&[word], false, mode);
        let record = line(word.as_bytes(), mode);
        assert!(f.matches(&record, mode));
        let mut ranges = Vec::new();
        f.highlighter(mode)
            .collect(&record, 0..record.text().len(), &mut ranges);
        assert_eq!(ranges, vec![record.body_offset()..record.text().len()]);
    }

    #[test]
    fn case_sensitive_lossy_text_preserves_letter_case() {
        let mode = DisplayMode::Ascii;
        let mut f = filter(&["A\u{fffd}"], false, mode);
        f.set_options(FilterCombine::Any, true, false, true);
        assert!(f.matches(&line(b"A\xff", mode), mode));
        assert!(!f.matches(&line(b"a\xff", mode), mode));
    }

    #[test]
    fn case_folding_preserves_raw_bytes_and_is_local_to_each_record() {
        let mode = DisplayMode::Ascii;
        let mut f = filter(&["ä", "İ", "abc", "12"], false, mode);
        f.set_options(FilterCombine::All, false, false, true);
        assert!(f.matches(&line("Äi\u{307}AbC12".as_bytes(), mode), mode));
        assert!(!f.matches(&line("ÄiAbC12".as_bytes(), mode), mode));
        let mut f = filter(&["AbC", "é"], false, mode);
        let mut input = vec![0xff; ASCII_BLOCK - 1];
        input.extend_from_slice(b"abc");
        assert!(f.matches(&line(&input, mode), mode));
        assert!(f.matches(&line("É".as_bytes(), mode), mode));
        assert!(!f.matches(&line(b"xyz", mode), mode));
    }

    #[test]
    fn highlights_clip_crossing_hits_and_skip_the_timestamp_and_direction() {
        let mixed = format!("aÄ{}Z", tr!(sample.first));
        let query = format!("ä{}z", tr!(sample.first));
        for (mode, body, queries, span) in [
            (DisplayMode::Ascii, "abcd", vec!["ab", "bC", "cd"], 1..3),
            (
                DisplayMode::Ascii,
                mixed.as_str(),
                vec![query.as_str()],
                3..6,
            ),
            (DisplayMode::Hex, "ABCD", vec!["4142", "4243"], 1..7),
            (DisplayMode::Hex, "ABCD", vec!["1 42"], 2..4),
        ] {
            let line = line(body.as_bytes(), mode);
            let base = line.body_offset();
            let filter = filter(&queries, false, mode);
            let mut hl = filter.highlighter(mode);
            let mut out = Vec::new();
            hl.collect(&line, 0..base, &mut out);
            assert!(out.is_empty());
            let expected = base + span.start..base + span.end;
            hl.collect(&line, expected.clone(), &mut out);
            assert_eq!(out, vec![expected]);
        }
    }

    #[test]
    fn regex_anchors_use_real_line_edges_when_scrolled() {
        let mode = DisplayMode::Ascii;
        let line = line(&vec![b'A'; 16384], mode);
        let base = line.body_offset();
        let mut f = filter(&["^A{260}", "A{260}$"], true, mode);
        assert!(f.matches(&line, mode));
        let span = base + 8000..base + 8100;
        let mut ranges = Vec::new();
        let mut hl = f.highlighter(mode);
        hl.collect(&line, span.clone(), &mut ranges);
        assert!(ranges.is_empty());
        let mut dense = filter(&["a"], true, mode);
        let mut hl = dense.highlighter(mode);
        hl.regex_budget = 1;
        hl.collect(&line, span.clone(), &mut ranges);
        assert!(ranges.is_empty());
        assert!(dense.matches(&line, mode));
        let f = filter(&["a+"], true, mode);
        f.highlighter(mode)
            .collect(&line, span.clone(), &mut ranges);
        assert_eq!(ranges, vec![span]);
    }

    #[test]
    fn exhausting_highlight_limits_never_changes_filtering() {
        let mode = DisplayMode::Ascii;
        let line = line("AB".repeat(4096).as_bytes(), mode);
        let mut f = filter(&["A"], false, mode);
        let mut ranges = Vec::new();
        let mut hl = f.highlighter(mode);
        let mut emitted = 0;
        for _ in 0..8 {
            ranges.clear();
            hl.collect(&line, 0..line.text().len(), &mut ranges);
            emitted += ranges.len();
        }
        assert_eq!(emitted, HIGHLIGHT_RANGES);
        assert!(ranges.is_empty());
        assert!(hl.mask.len() <= MAX_VISIBLE_BYTES);
        assert!(f.matches(&line, mode));
        let mut hl = f.highlighter(mode);
        hl.remaining_bytes = 1;
        hl.collect(&line, 0..line.text().len(), &mut ranges);
        assert!(ranges.is_empty());
        assert!(f.matches(&line, mode));
        f.set_options(FilterCombine::Any, false, false, false);
        assert!(f.matches(&line, mode));
        f.highlighter(mode)
            .collect(&line, 0..line.text().len(), &mut ranges);
        assert!(ranges.is_empty());
    }
}
