use crate::core::config::{DisplayMode, HistoryPreferences};
use crate::core::data_pipeline::incomplete_utf8_suffix;
use chrono::{DateTime, Local};
use memchr::memchr2;
use std::cell::OnceCell;
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct PacketData {
    id: u64,
    time: DateTime<Local>,
    bytes: Vec<u8>,
    sent: bool,
    transfer: Option<(u64, bool)>,
    continuous_rx: bool,
}

pub(super) enum Packet {
    Data(PacketData),
    SessionBoundary,
    RxGap,
    TxGap,
}

impl Packet {
    pub(super) fn has_data(&self) -> bool {
        matches!(self, Self::Data(packet) if !packet.bytes.is_empty())
    }

    pub(super) fn fragment(
        time: DateTime<Local>,
        bytes: Vec<u8>,
        sent: bool,
        transfer: Option<(u64, bool)>,
    ) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        Self::Data(PacketData {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            time,
            continuous_rx: !sent && !bytes.is_empty() && memchr2(b'\r', b'\n', &bytes).is_none(),
            bytes,
            sent,
            transfer,
        })
    }
}

struct LogRecord {
    bytes: Vec<u8>,
}

// Packet id and byte offset within it, independent of display text and ring index.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct LogPosition(u64, usize);

#[derive(Clone)]
pub(super) struct LogLine {
    pub(super) position: LogPosition,
    pub(super) sent: bool,
    text: Rc<LineText>,
}

enum LineSource {
    Record(Rc<OnceCell<LogRecord>>),
    Continuous(Rc<Vec<u8>>),
}

struct LineText {
    source: LineSource,
    bytes: Range<usize>,
    time: Option<DateTime<Local>>,
    mode: DisplayMode,
    formatted: OnceCell<String>,
}

fn prefix(text: &mut String, time: DateTime<Local>, space: bool) {
    let _ = write!(text, "[{}]", time.format("%H:%M:%S.%3f"));
    if space {
        text.push(' ');
    }
}

struct RawRow {
    position: LogPosition,
    time: DateTime<Local>,
    sent: bool,
    record: Rc<OnceCell<LogRecord>>,
    bytes: Range<usize>,
}

impl RawRow {
    fn display_bytes(&self, mode: DisplayMode) -> Option<Range<usize>> {
        match mode {
            DisplayMode::Ascii => {
                let payload = line_payload(&self.record.get().expect("record is finalized").bytes);
                let visible = ascii_display_bytes(payload, &self.bytes);
                (!visible.is_empty() || (payload.is_empty() && self.bytes.start == 0))
                    .then_some(visible)
            }
            DisplayMode::Hex => Some(self.bytes.clone()),
        }
    }
}

impl LogLine {
    pub(super) fn text(&self) -> &str {
        self.text
            .formatted
            .get_or_init(|| self.text.format(self.sent))
    }

    pub(super) fn raw_bytes(&self) -> &[u8] {
        let bytes = match &self.text.source {
            LineSource::Record(record) => &record.get().expect("record is finalized").bytes,
            LineSource::Continuous(stream) => stream.as_ref(),
        };
        &bytes[self.text.bytes.clone()]
    }

    pub(super) fn body_offset(&self) -> usize {
        let has_bytes = !self.text.bytes.is_empty();
        let mut offset = 0;
        if self.text.time.is_some() {
            offset += 14;
            if self.sent || has_bytes {
                offset += 1;
            }
        }
        if self.sent {
            offset += 3;
            if has_bytes {
                offset += 1;
            }
        }
        offset
    }

    pub(super) fn body(&self) -> &str {
        let text = self.text();
        let offset = self.body_offset().min(text.len());
        &text[offset..]
    }

    fn new(row: RawRow, display_bytes: Range<usize>, mode: DisplayMode, timestamp: bool) -> Self {
        Self {
            position: row.position,
            sent: row.sent,
            text: Rc::new(LineText {
                source: LineSource::Record(row.record),
                bytes: display_bytes,
                time: timestamp.then_some(row.time),
                mode,
                formatted: OnceCell::new(),
            }),
        }
    }
}

impl LineText {
    fn format(&self, sent: bool) -> String {
        let bytes = match &self.source {
            LineSource::Record(record) => &record.get().expect("record is finalized").bytes,
            LineSource::Continuous(stream) => stream.as_ref(),
        };
        let visible = &bytes[self.bytes.clone()];
        let mut text = String::new();
        if let Some(time) = self.time {
            prefix(&mut text, time, sent || !visible.is_empty());
        }
        if sent {
            text.push_str(">>>");
            if !visible.is_empty() {
                text.push(' ');
            }
        }
        match self.mode {
            DisplayMode::Ascii => {
                text.push_str(&String::from_utf8_lossy(visible));
            }
            DisplayMode::Hex => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                text.reserve(visible.len() * 3);
                for (index, &byte) in visible.iter().enumerate() {
                    if index > 0 {
                        text.push(' ');
                    }
                    text.push(char::from(HEX[usize::from(byte >> 4)]));
                    text.push(char::from(HEX[usize::from(byte & 0x0f)]));
                }
            }
        }
        text
    }
}

pub(super) fn line_payload(mut bytes: &[u8]) -> &[u8] {
    while let Some((b'\r' | b'\n', rest)) = bytes.split_last() {
        bytes = rest;
    }
    bytes
}

fn ascii_display_bytes(payload: &[u8], raw: &Range<usize>) -> Range<usize> {
    utf8_boundary(payload, raw.start.min(payload.len()))
        ..utf8_boundary(payload, raw.end.min(payload.len()))
}

fn utf8_boundary(bytes: &[u8], at: usize) -> usize {
    let is_continuation = |byte: u8| byte & 0xc0 == 0x80;
    if at >= bytes.len() || !is_continuation(bytes[at]) {
        return at;
    }
    let Some(start) = (at.saturating_sub(3)..at)
        .rev()
        .find(|&i| !is_continuation(bytes[i]))
    else {
        return at;
    };
    let window = &bytes[start..bytes.len().min(start + 4)];
    let chunk = window.utf8_chunks().next().expect("window is not empty");
    let first = chunk
        .valid()
        .chars()
        .next()
        .map_or(chunk.invalid().len(), char::len_utf8);
    if start + first > at {
        start
    } else {
        at
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HexError {
    InvalidDigit,
    OddLength,
}

fn for_each_hex_byte(value: &str, mut emit: impl FnMut(u8)) -> Result<(), HexError> {
    for group in value.split_whitespace() {
        let mut digits = group.chars();
        while let Some(high) = digits.next() {
            let high = high.to_digit(16).ok_or(HexError::InvalidDigit)?;
            let low = digits.next().ok_or(HexError::OddLength)?;
            let low = low.to_digit(16).ok_or(HexError::InvalidDigit)?;
            emit((high * 16 + low) as u8);
        }
    }
    Ok(())
}

pub(super) fn validate_hex(value: &str) -> Result<(), HexError> {
    for_each_hex_byte(value, |_| {})
}

pub(super) fn parse_hex(value: &str) -> Result<Vec<u8>, HexError> {
    let mut bytes = Vec::new();
    for_each_hex_byte(value, |byte| bytes.push(byte))?;
    Ok(bytes)
}

struct RawRows {
    fragments: VecDeque<(RawRow, bool)>,
    visible: usize,
    limit: usize,
    mode: DisplayMode,
}

impl RawRows {
    fn new(mode: DisplayMode, limit: usize) -> Self {
        Self {
            fragments: VecDeque::new(),
            visible: 0,
            limit,
            mode,
        }
    }

    fn push(&mut self, row: RawRow, bytes: &[u8], finished: bool) {
        let visible = match self.mode {
            DisplayMode::Ascii => {
                let payload = line_payload(bytes);
                let stable_end = if !finished && payload.len() == bytes.len() {
                    payload.len() - incomplete_utf8_suffix(payload)
                } else {
                    payload.len()
                };
                let visible = ascii_display_bytes(&payload[..stable_end], &row.bytes);
                if visible.is_empty() && row.bytes.start != 0 && stable_end == payload.len() {
                    return;
                }
                !visible.is_empty() || (payload.is_empty() && row.bytes.start == 0)
            }
            DisplayMode::Hex => true,
        };
        self.visible += usize::from(visible);
        while self.visible > self.limit {
            let (_, visible) = self.fragments.pop_front().expect("a visible row exists");
            self.visible -= usize::from(visible);
        }
        self.fragments.push_back((row, visible));
    }
}

#[derive(Default)]
struct RecordBuilder {
    bytes: Vec<u8>,
    record: Option<Rc<OnceCell<LogRecord>>>,
    fragment: Option<RawRow>,
}

impl RecordBuilder {
    fn push(&mut self, packet: &PacketData, rows: &mut RawRows) {
        if rows.mode == DisplayMode::Hex {
            // A read is the only available RX boundary. TX has explicit transfer boundaries.
            self.push_part(packet, 0..packet.bytes.len());
            if !packet.sent {
                self.finish(rows);
            }
            return;
        }
        let mut offset = 0;
        while offset < packet.bytes.len() {
            if self.bytes.last() == Some(&b'\r') {
                if packet.bytes[offset] == b'\n' {
                    self.push_part(packet, offset..offset + 1);
                    offset += 1;
                }
                self.finish(rows);
            }
            if offset == packet.bytes.len() {
                break;
            }
            let remaining = &packet.bytes[offset..];
            let len = memchr2(b'\r', b'\n', remaining).map_or(remaining.len(), |index| index + 1);
            self.push_part(packet, offset..offset + len);
            offset += len;
            if self.bytes.last() == Some(&b'\n') {
                self.finish(rows);
            }
        }
    }

    fn push_part(&mut self, packet: &PacketData, part: Range<usize>) {
        let row = self.fragment.get_or_insert_with(|| RawRow {
            position: LogPosition(packet.id, part.start),
            time: packet.time,
            sent: packet.sent,
            record: self
                .record
                .get_or_insert_with(|| Rc::new(OnceCell::new()))
                .clone(),
            bytes: self.bytes.len()..self.bytes.len(),
        });
        self.bytes.extend_from_slice(&packet.bytes[part]);
        row.bytes.end = self.bytes.len();
    }

    fn flush_fragment(&mut self, rows: &mut RawRows, finished: bool) {
        if let Some(row) = self.fragment.take() {
            rows.push(row, &self.bytes, finished);
        }
    }

    fn finish(&mut self, rows: &mut RawRows) {
        self.flush_fragment(rows, true);
        if let Some(record) = self.record.take() {
            let bytes = std::mem::take(&mut self.bytes);
            assert!(record.set(LogRecord { bytes }).is_ok());
        }
    }
}

pub(super) struct LogCache {
    max_rows: usize,
    rows_clipped: bool,
    format: Option<(DisplayMode, bool)>,
    chunks: HashMap<(u64, u64, usize), Vec<LogLine>>,
    stream: TextStream,
}

impl Default for LogCache {
    fn default() -> Self {
        Self::new(HistoryPreferences::default().max_rows as usize)
    }
}

#[derive(Default)]
struct TextStream {
    bytes: Rc<Vec<u8>>,
    last_id: Option<u64>,
}

impl TextStream {
    // The ring only appends and evicts from its front. Its leading fragment can
    // shift on every read, so keep the bytes and re-index, not re-decode, them.
    fn render(&mut self, packets: &[&Packet], timestamp: bool) -> Vec<LogLine> {
        let mut data = packets.iter().map(|packet| match packet {
            Packet::Data(data) => data,
            _ => unreachable!(),
        });
        let reuse = data
            .clone()
            .rposition(|d| Some(d.id) == self.last_id)
            .map_or(0, |i| i + 1);
        let retained: usize = data.clone().take(reuse).map(|d| d.bytes.len()).sum();
        let raw = Rc::make_mut(&mut self.bytes);
        let mut offset = raw.len() - retained;
        if offset >= retained / 2 {
            raw.drain(..offset);
            offset = 0;
        }
        for packet in data.clone().skip(reuse) {
            raw.extend_from_slice(&packet.bytes);
            self.last_id = Some(packet.id);
        }
        let first = data.next().expect("nonempty stream");
        vec![LogLine {
            position: LogPosition(first.id, 0),
            sent: false,
            text: Rc::new(LineText {
                source: LineSource::Continuous(Rc::clone(&self.bytes)),
                bytes: offset..self.bytes.len(),
                time: timestamp.then_some(first.time),
                mode: DisplayMode::Ascii,
                formatted: OnceCell::new(),
            }),
        }]
    }
}

impl LogCache {
    pub(super) fn new(max_rows: usize) -> Self {
        Self {
            max_rows,
            rows_clipped: false,
            format: None,
            chunks: HashMap::new(),
            stream: TextStream::default(),
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::new(self.max_rows);
    }

    pub(super) fn rows_clipped(&self) -> bool {
        self.rows_clipped
    }

    pub(super) fn format_changed(&self, mode: DisplayMode, timestamp: bool) -> bool {
        self.format != Some((mode, timestamp))
    }

    pub(super) fn render<'a>(
        &mut self,
        packets: impl IntoIterator<Item = &'a Packet>,
        mode: DisplayMode,
        timestamp: bool,
    ) -> Vec<LogLine> {
        self.rows_clipped = false;
        if self.format_changed(mode, timestamp) {
            self.chunks.clear();
            self.format = Some((mode, timestamp));
        }
        let packets: Vec<_> = packets.into_iter().collect();
        if mode == DisplayMode::Ascii
            && !packets.is_empty()
            && packets
                .iter()
                .all(|p| matches!(p, Packet::Data(data) if data.continuous_rx))
        {
            self.chunks.clear();
            return self.stream.render(&packets, timestamp);
        }
        self.stream = TextStream::default();
        let mut split = vec![0];
        let mut rx_closed = true;
        let mut tx_closed = true;
        let mut bucket = None;
        for (index, packet) in packets.iter().enumerate() {
            match packet {
                Packet::SessionBoundary => (rx_closed, tx_closed) = (true, true),
                Packet::RxGap => rx_closed = true,
                Packet::TxGap => tx_closed = true,
                Packet::Data(packet) if !packet.bytes.is_empty() => {
                    if packet.sent {
                        tx_closed = packet.transfer.is_none_or(|(_, finished)| finished);
                    } else {
                        rx_closed = mode == DisplayMode::Hex || packet.bytes.last() == Some(&b'\n');
                    }
                    let current = packet.id / setting!(history.cache_chunk_packets);
                    if *bucket.get_or_insert(current) != current && rx_closed && tx_closed {
                        split.push(index + 1);
                        bucket = Some(current);
                    }
                }
                Packet::Data(_) => {}
            }
        }
        if split.last() != Some(&packets.len()) {
            split.push(packets.len());
        }
        let mut next = HashMap::new();
        let mut groups = Vec::new();
        let mut remaining = self.max_rows;
        for bounds in split.windows(2).rev() {
            let range = &packets[bounds[0]..bounds[1]];
            let id = |p: &&Packet| match p {
                Packet::Data(data) => Some(data.id),
                _ => None,
            };
            let key = range
                .iter()
                .find_map(id)
                .zip(range.iter().rev().find_map(id))
                .map(|(first, last)| (first, last, range.len()));
            let lines = key
                .and_then(|key| self.chunks.remove(&key))
                // One extra row distinguishes a full view from a clipped one.
                .unwrap_or_else(|| build_log_lines(range, mode, timestamp, self.max_rows + 1));
            let count = remaining.min(lines.len());
            if count == remaining {
                // Each preceding chunk ends with a nonempty data packet.
                self.rows_clipped = count < lines.len() || bounds[0] != 0;
            }
            groups.push((lines, count, key));
            remaining -= count;
            if remaining == 0 {
                break;
            }
        }
        let mut output = Vec::with_capacity(self.max_rows - remaining);
        for (lines, count, key) in groups.into_iter().rev() {
            output.extend_from_slice(&lines[lines.len() - count..]);
            if let Some(key) = key.filter(|_| count == lines.len() || count == self.max_rows) {
                next.insert(key, lines);
            }
        }
        self.chunks = next;
        output
    }
}

fn build_log_lines(
    packets: &[&Packet],
    mode: DisplayMode,
    timestamp: bool,
    limit: usize,
) -> Vec<LogLine> {
    let mut rows = RawRows::new(mode, limit);
    let mut received = RecordBuilder::default();
    let mut sent = RecordBuilder::default();
    let mut transfer = None;
    for packet in packets {
        match packet {
            Packet::Data(packet) if packet.sent && !packet.bytes.is_empty() => {
                received.flush_fragment(&mut rows, false);
                let id = packet.transfer.map(|(id, _)| id);
                if transfer != id {
                    sent.finish(&mut rows);
                }
                transfer = id;
                sent.push(packet, &mut rows);
                if packet.transfer.is_none_or(|(_, finished)| finished) {
                    sent.finish(&mut rows);
                }
            }
            Packet::Data(packet) if !packet.sent && !packet.bytes.is_empty() => {
                sent.flush_fragment(&mut rows, false);
                received.push(packet, &mut rows);
            }
            Packet::SessionBoundary => {
                received.finish(&mut rows);
                sent.finish(&mut rows);
            }
            Packet::RxGap => received.finish(&mut rows),
            Packet::TxGap => sent.finish(&mut rows),
            Packet::Data(_) => {}
        }
    }
    received.finish(&mut rows);
    sent.finish(&mut rows);
    let mut lines: Vec<_> = rows
        .fragments
        .into_iter()
        .rev()
        .filter_map(|(row, _)| {
            let display_bytes = row.display_bytes(mode)?;
            Some(LogLine::new(row, display_bytes, mode, timestamp))
        })
        .take(limit)
        .collect();
    lines.reverse();
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use xilink_i18n::tr;

    #[test]
    fn hex_whitespace_may_separate_bytes_but_never_split_one() {
        for input in [
            "1 2",
            "1 2 3 4",
            "AA B C DD",
            "ABC\tD",
            "F\r\n0",
            "a\u{3000}b",
        ] {
            assert_eq!(validate_hex(input), Err(HexError::OddLength), "{input:?}");
            assert_eq!(parse_hex(input), Err(HexError::OddLength), "{input:?}");
        }
        let input = "  0102\tAB  cd\r\n00\u{3000}ff ";
        assert_eq!(validate_hex(input), Ok(()));
        assert_eq!(parse_hex(input).unwrap(), [1, 2, 0xab, 0xcd, 0, 0xff]);
    }

    fn lines(cache: &mut LogCache, packets: &[Packet], mode: DisplayMode) -> Vec<String> {
        cache
            .render(packets, mode, false)
            .into_iter()
            .map(|line| line.text().to_owned())
            .collect()
    }

    #[test]
    fn history_formats_only_requested_rows_after_a_format_change() {
        let now = Local::now();
        let packets: Vec<_> = (0..4096)
            .map(|_| Packet::fragment(now, vec![0x41; 4096], false, None))
            .collect();
        let mut cache = LogCache::default();
        let formatted = |rows: &[LogLine]| {
            rows.iter()
                .filter(|line| line.text.formatted.get().is_some())
                .count()
        };
        let text = cache.render(&packets, DisplayMode::Ascii, false);
        assert_eq!(formatted(&text), 0);
        let hex = cache.render(&packets, DisplayMode::Hex, true);
        assert_eq!(hex.len(), 4096);
        let expected = format!("[{}] {}41", now.format("%H:%M:%S.%3f"), "41 ".repeat(4095));
        for line in &hex[2000..2010] {
            assert_eq!(line.text(), expected);
        }
        assert_eq!(formatted(&hex), 10);
        assert_eq!(text.len(), 1);
        assert_eq!(text[0].text().len(), 16 * 1024 * 1024);
        assert!(text[0].text().bytes().all(|byte| byte == b'A'));
        let again = cache.render(&packets, DisplayMode::Hex, true);
        assert_eq!(formatted(&again), 10);
        assert!(std::ptr::eq(again[2000].text(), hex[2000].text()));
        assert_eq!(again.last().unwrap().text(), expected);
        assert_eq!(formatted(&again), 11);
    }

    #[test]
    fn repeated_render_reuses_finished_rows_and_releases_evicted_data() {
        let now = Local::now();
        let packets: Vec<_> = (0..256)
            .map(|i| Packet::fragment(now, format!("{i}\n").into_bytes(), false, None))
            .collect();
        let mut cache = LogCache::default();
        let initial = cache.render(&packets[..240], DisplayMode::Ascii, false);
        let updated = cache.render(&packets, DisplayMode::Ascii, false);
        assert!(Rc::ptr_eq(&initial[0].text, &updated[0].text));
        assert_eq!(updated.last().unwrap().text(), "255");
        let old = Rc::downgrade(&initial[0].text);
        drop((initial, updated));
        let tail = cache.render(&packets[200..], DisplayMode::Ascii, false);
        assert_eq!(tail[0].text(), "200");
        assert!(old.upgrade().is_none());
    }

    #[test]
    fn newline_flood_keeps_exactly_the_most_recent_twenty_thousand_rows() {
        let now = Local::now();
        let packets: Vec<_> = (0..220)
            .map(|batch| {
                let text: String = (0..100).map(|i| format!("{}\n", batch * 100 + i)).collect();
                Packet::fragment(now, text.into_bytes(), false, None)
            })
            .collect();
        let mut cache = LogCache::default();
        let output = cache.render(&packets, DisplayMode::Ascii, false);
        assert_eq!(output.len(), 20_000);
        assert_eq!(output.first().unwrap().text(), "2000");
        assert_eq!(output.last().unwrap().text(), "21999");
    }

    #[test]
    fn long_transfers_have_one_timestamp_and_one_direction_marker() {
        let now = Local::now();
        let packets = [
            Packet::fragment(now, vec![b'A'; 1024], true, Some((1, false))),
            Packet::fragment(now, vec![b'B'; 1025], true, Some((1, true))),
            Packet::fragment(now, b"next".to_vec(), true, Some((2, true))),
        ];
        let mut cache = LogCache::default();
        for mode in [DisplayMode::Ascii, DisplayMode::Hex] {
            let lines = cache.render(&packets, mode, true);
            assert_eq!(lines.len(), 2);
            let body = if mode == DisplayMode::Ascii {
                format!("{}{}", "A".repeat(1024), "B".repeat(1025))
            } else {
                format!("{}{}42", "41 ".repeat(1024), "42 ".repeat(1024))
            };
            assert_eq!(
                lines[0].text(),
                format!("[{}] >>> {body}", now.format("%H:%M:%S.%3f"))
            );
        }
    }

    #[test]
    fn hex_keeps_cr_and_lf_inside_a_transfer_and_respects_the_next_send() {
        let now = Local::now();
        let packets = [
            Packet::fragment(now, vec![1, 3, 0, 0, 0, 10], true, Some((1, false))),
            Packet::fragment(now, vec![0xc5, 0xcd], true, Some((1, true))),
            Packet::fragment(now, b"A\r\nB".to_vec(), true, Some((2, true))),
        ];
        let mut cache = LogCache::default();
        let expected = [">>> 01 03 00 00 00 0A C5 CD", ">>> 41 0D 0A 42"];
        assert_eq!(lines(&mut cache, &packets, DisplayMode::Hex), expected);
        assert_eq!(
            lines(&mut cache, &packets[2..], DisplayMode::Ascii),
            [">>> A", ">>> B"]
        );
        assert_eq!(lines(&mut cache, &packets, DisplayMode::Hex), expected);
    }

    #[test]
    fn hex_receives_binary_bytes_while_text_still_joins_split_crlf() {
        let now = Local::now();
        let packets = [
            Packet::fragment(now, b"A\nB\r".to_vec(), false, None),
            Packet::fragment(now, b"\nC\rD".to_vec(), false, None),
        ];
        let mut cache = LogCache::default();
        assert_eq!(
            lines(&mut cache, &packets, DisplayMode::Hex),
            ["41 0A 42 0D", "0A 43 0D 44"]
        );
        assert_eq!(
            lines(&mut cache, &packets, DisplayMode::Ascii),
            ["A", "B", "C", "D"]
        );
    }

    #[test]
    fn stream_matches_full_decode_through_utf8_splits_eviction_and_gaps() {
        let now = Local::now();
        let mut bytes = concat!("ab", tr!(sample.emoji)).repeat(5100).into_bytes();
        bytes[1050] = 0xff;
        let mut packets: Vec<_> = bytes
            .chunks(397)
            .enumerate()
            .map(|(i, chunk)| {
                Packet::fragment(
                    now + chrono::Duration::milliseconds(i as i64),
                    chunk.to_vec(),
                    false,
                    None,
                )
            })
            .collect();
        packets.push(Packet::RxGap);
        packets.push(Packet::fragment(now, b"end\r\n".to_vec(), false, None));
        let mut cache = LogCache::default();
        let mut frozen = Vec::new();
        for end in 1..=packets.len() {
            let current = &packets[end.saturating_sub(31)..end];
            let stamp = end % 5 != 0;
            let actual = cache.render(current, DisplayMode::Ascii, stamp);
            let expected = build_log_lines(
                &current.iter().collect::<Vec<_>>(),
                DisplayMode::Ascii,
                stamp,
                cache.max_rows,
            );
            if end == 23 {
                frozen = actual;
                continue;
            }
            assert!(
                actual
                    .iter()
                    .map(LogLine::text)
                    .eq(expected.iter().map(LogLine::text)),
                "at {end}"
            );
        }
        let reference = build_log_lines(
            &packets[..23].iter().collect::<Vec<_>>(),
            DisplayMode::Ascii,
            true,
            cache.max_rows,
        );
        assert!(frozen
            .iter()
            .map(LogLine::text)
            .eq(reference.iter().map(LogLine::text)));
    }
}
