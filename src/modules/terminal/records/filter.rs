use crate::core::config::DisplayMode;
use crate::modules::terminal_log::LogLine;
use eframe::egui;
use memchr::{memchr, memchr2};
use regex_automata::meta::{Config as RegexConfig, Regex};
use regex_automata::util::syntax::Config as SyntaxConfig;
use std::ops::Range;
use xilink_i18n::tr;
use xilink_ui::{controls, Icon, ThemeConfig};

const REGEX_SIZE_LIMIT: usize = 2 * 1024 * 1024;
const MAX_RULES: usize = 64;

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

enum Matcher {
    /// Exact UTF-8 bytes without U+FFFD; matches `LogLine::raw_bytes()` with zero formatting.
    ExactBytes(Vec<u8>),
    /// ASCII case-insensitive bytes; matches `LogLine::raw_bytes()` with zero formatting.
    AsciiInsensitive(Vec<u8>),
    /// Non-ASCII case-insensitive or U+FFFD text; matches `LogLine::body()`.
    UnicodeInsensitive(String),
    /// Exact byte sequence for HEX mode (e.g. `01 03` or `0103`); matches `LogLine::raw_bytes()`.
    HexBytes(Vec<u8>),
    /// Partial/irregular HEX fragment (e.g. `1 03`); matches uppercased `LogLine::body()`.
    HexText(String),
    /// Linear-time compiled regular expression; matches `LogLine::body()`.
    Regex(Regex),
}

impl Matcher {
    fn matches(&self, line: &LogLine) -> bool {
        match self {
            Self::ExactBytes(needle) => find_bytes(line.raw_bytes(), needle).is_some(),
            Self::AsciiInsensitive(lower) => {
                find_ascii_insensitive(line.raw_bytes(), lower).is_some()
            }
            Self::UnicodeInsensitive(lower) => line.body().to_lowercase().contains(lower.as_str()),
            Self::HexBytes(needle) => find_bytes(line.raw_bytes(), needle).is_some(),
            Self::HexText(upper) => find_bytes(line.body().as_bytes(), upper.as_bytes()).is_some(),
            Self::Regex(re) => re.is_match(line.body()),
        }
    }

    fn collect_highlights(&self, line: &LogLine, out: &mut Vec<Range<usize>>) {
        let base = line.body_offset();
        match self {
            Self::ExactBytes(needle) => {
                let body = line.body().as_bytes();
                let mut pos = 0;
                while let Some(rel) = find_bytes(&body[pos..], needle) {
                    let start = pos + rel;
                    let end = start + needle.len();
                    out.push((base + start)..(base + end));
                    pos = end;
                }
            }
            Self::AsciiInsensitive(lower) => {
                let body = line.body().as_bytes();
                let mut pos = 0;
                while let Some(rel) = find_ascii_insensitive(&body[pos..], lower) {
                    let start = pos + rel;
                    let end = start + lower.len();
                    out.push((base + start)..(base + end));
                    pos = end;
                }
            }
            Self::UnicodeInsensitive(lower) => {
                collect_unicode_insensitive(line.body(), lower, base, out);
            }
            Self::HexBytes(needle) => {
                let raw = line.raw_bytes();
                let mut pos = 0;
                while let Some(rel) = find_bytes(&raw[pos..], needle) {
                    let byte_start = pos + rel;
                    let byte_end = byte_start + needle.len();
                    let text_start = base + byte_start * 3;
                    let text_end = base + byte_end * 3 - 1;
                    out.push(text_start..text_end);
                    pos = byte_end;
                }
            }
            Self::HexText(upper) => {
                let body = line.body().as_bytes();
                let needle = upper.as_bytes();
                let mut pos = 0;
                while let Some(rel) = find_bytes(&body[pos..], needle) {
                    let start = pos + rel;
                    let end = start + needle.len();
                    out.push((base + start)..(base + end));
                    pos = end;
                }
            }
            Self::Regex(re) => {
                for m in re.find_iter(line.body()) {
                    if m.start() < m.end() {
                        out.push((base + m.start())..(base + m.end()));
                    }
                }
            }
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
        if self.excludes.iter().any(|rule| rule.matches(line)) {
            return false;
        }
        if self.includes.is_empty() {
            return true;
        }
        match combine {
            FilterCombine::Any => self.includes.iter().any(|rule| rule.matches(line)),
            FilterCombine::All => self.includes.iter().all(|rule| rule.matches(line)),
        }
    }

    fn collect_highlights(&self, line: &LogLine, out: &mut Vec<Range<usize>>) {
        if self.includes.is_empty() {
            return;
        }
        for rule in &self.includes {
            rule.collect_highlights(line, out);
        }
        merge_ranges(out);
    }
}

pub(crate) struct FilterState {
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

    pub(crate) fn has_active_rules(&self) -> bool {
        self.rules
            .iter()
            .any(|rule| rule.enabled && !rule.query.is_empty())
    }

    pub(crate) fn is_filtering(&mut self, mode: DisplayMode) -> bool {
        self.ensure_compiled(mode);
        self.compiled.is_active()
    }

    pub(crate) fn matches(&mut self, line: &LogLine, mode: DisplayMode) -> bool {
        self.ensure_compiled(mode);
        self.compiled.matches(line, self.combine)
    }

    pub(crate) fn collect_highlights(
        &self,
        line: &LogLine,
        mode: DisplayMode,
        out: &mut Vec<Range<usize>>,
    ) {
        if !self.highlight || self.compiled_key != Some((self.revision, mode)) {
            return;
        }
        self.compiled.collect_highlights(line, out);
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
        for (index, rule) in self.rules.iter().enumerate() {
            if !rule.enabled || rule.query.is_empty() {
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
                Ok(Some(Matcher::HexBytes(bytes)))
            } else {
                let upper = query.trim().to_ascii_uppercase();
                Ok((!upper.is_empty()).then_some(Matcher::HexText(upper)))
            }
        }
        DisplayMode::Ascii => {
            if match_case && !query.contains('\u{FFFD}') {
                Ok(Some(Matcher::ExactBytes(query.as_bytes().to_vec())))
            } else if !match_case && query.is_ascii() {
                Ok(Some(Matcher::AsciiInsensitive(
                    query.as_bytes().to_ascii_lowercase(),
                )))
            } else {
                Ok(Some(Matcher::UnicodeInsensitive(query.to_lowercase())))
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

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    if needle.len() > haystack.len() {
        return None;
    }
    let mut offset = 0;
    let limit = haystack.len() - needle.len();
    while offset <= limit {
        let rel = memchr(first, &haystack[offset..=limit])?;
        let idx = offset + rel;
        if haystack[idx + 1..idx + needle.len()] == *rest {
            return Some(idx);
        }
        offset = idx + 1;
    }
    None
}

fn find_ascii_insensitive(haystack: &[u8], lower_needle: &[u8]) -> Option<usize> {
    let (&first, rest) = lower_needle.split_first()?;
    if lower_needle.len() > haystack.len() {
        return None;
    }
    let upper = first.to_ascii_uppercase();
    let mut offset = 0;
    let limit = haystack.len() - lower_needle.len();
    while offset <= limit {
        let rel = if first == upper {
            memchr(first, &haystack[offset..=limit])?
        } else {
            memchr2(first, upper, &haystack[offset..=limit])?
        };
        let idx = offset + rel;
        if haystack[idx + 1..idx + lower_needle.len()]
            .iter()
            .zip(rest)
            .all(|(h, &n)| h.to_ascii_lowercase() == n)
        {
            return Some(idx);
        }
        offset = idx + 1;
    }
    None
}

fn collect_unicode_insensitive(
    body: &str,
    lower_needle: &str,
    base: usize,
    out: &mut Vec<Range<usize>>,
) {
    if lower_needle.is_empty() {
        return;
    }
    let mut lowered = String::with_capacity(body.len());
    let mut orig_start = Vec::with_capacity(body.len() + 1);
    for (byte_idx, ch) in body.char_indices() {
        let start_in_lower = lowered.len();
        for lc in ch.to_lowercase() {
            lowered.push(lc);
        }
        let end_in_lower = lowered.len();
        for _ in start_in_lower..end_in_lower {
            orig_start.push((byte_idx, byte_idx + ch.len_utf8()));
        }
    }
    let mut pos = 0;
    while let Some(rel) = lowered[pos..].find(lower_needle) {
        let start = pos + rel;
        let end = start + lower_needle.len();
        if let (Some(&(orig_s, _)), Some(&(_, orig_e))) =
            (orig_start.get(start), orig_start.get(end.saturating_sub(1)))
        {
            out.push((base + orig_s)..(base + orig_e));
        }
        pos = end;
    }
}

fn merge_ranges(ranges: &mut Vec<Range<usize>>) {
    if ranges.len() <= 1 {
        return;
    }
    ranges.sort_unstable_by_key(|r| (r.start, r.end));
    let mut write = 0;
    for read in 1..ranges.len() {
        let next = ranges[read].clone();
        if next.start <= ranges[write].end {
            ranges[write].end = ranges[write].end.max(next.end);
        } else {
            write += 1;
            ranges[write] = next;
        }
    }
    ranges.truncate(write + 1);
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
