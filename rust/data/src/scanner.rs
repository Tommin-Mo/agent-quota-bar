use chrono::{DateTime, Local, NaiveDate};
use memchr::{memchr, memmem::Finder, memrchr};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, BufReader, Read},
    os::unix::fs::FileExt,
};

const BUFFER: usize = 256 * 1024;
const TOKEN: &[u8] = b"\"token_count\"";
const SETTINGS: &[u8] = b"\"thread_settings_applied\"";
pub(super) const LIMIT: i64 = i64::MAX / (crate::RETENTION_DAYS as i64 * 2);

#[derive(Deserialize)]
struct Record {
    timestamp: String,
    payload: Payload,
}
#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "type")]
    kind: String,
    info: Option<Info>,
    thread_settings: Option<Settings>,
    rate_limits: Option<Meters>,
}
#[derive(Deserialize)]
struct Settings {
    model: Option<String>,
}
#[derive(Deserialize)]
struct Info {
    last_token_usage: Option<Value>,
    total_token_usage: Option<Value>,
}
#[derive(Deserialize)]
struct Meters {
    limit_id: Option<String>,
    primary: Option<Value>,
    secondary: Option<Value>,
}
impl Meters {
    fn weekly(self) -> Option<Value> {
        if self.limit_id.as_deref() != Some("codex") {
            return None;
        }
        let mut candidates = [self.primary, self.secondary]
            .into_iter()
            .flatten()
            .filter(|m| num(&m["window_minutes"]) == 10080);
        let meter = candidates.next()?;
        // Two weekly meters do not identify which one belongs to the
        // provider's sole weekly reading. Do not combine or guess.
        candidates.next().is_none().then_some(meter)
    }
}
#[derive(Default, PartialEq, Clone)]
pub(super) struct Day {
    pub(super) counts: [i64; 4],
    pub(super) lines: Vec<[usize; 2]>,
    pub(super) models: BTreeSet<String>,
    pub(super) weekly: Option<(f64, f64, f64)>,
}
#[derive(Default, PartialEq, Clone)]
pub(super) struct Summary {
    pub(super) last: Option<[usize; 2]>,
    pub(super) days: BTreeMap<NaiveDate, Day>,
    pub(super) usage_fingerprint: Option<[u8; 32]>,
    previous: Option<(i64, [i64; 4])>,
}

fn num(value: &Value) -> i64 {
    if let Some(n) = value.as_i64() {
        return n;
    }
    if let Some(x) = value.as_f64().filter(|v| v.fract() == 0.0) {
        return x as i64;
    }
    0
}
impl Summary {
    fn consume(&mut self, record: Record, line: [usize; 2]) {
        let Ok(ts) = DateTime::parse_from_rfc3339(&record.timestamp) else {
            return;
        };
        let key = ts.with_timezone(&Local).date_naive();
        let p = record.payload;
        if p.kind == "thread_settings_applied" {
            if let Some(model) = p.thread_settings.and_then(|s| s.model) {
                let entry = self.days.entry(key).or_default();
                if model.len() <= 512 && !model.is_empty() && entry.models.insert(model) {
                    entry.lines.push(line)
                }
            }
            return;
        }
        if p.kind != "token_count" {
            return;
        }
        let Some(info) = p.info else { return };
        let Some(usage) = info.last_token_usage.filter(|u| u.is_object()) else {
            return;
        };
        let counts = [
            "total_tokens",
            "input_tokens",
            "output_tokens",
            "cached_input_tokens",
        ]
        .map(|k| num(&usage[k]));
        if counts[0] <= 0 {
            return;
        }
        if let Some(m) = p.rate_limits.and_then(Meters::weekly) {
            let time = ts.timestamp_millis() as f64 / 1000.;
            if let (Some(reset), Some(used)) = (m["resets_at"].as_f64(), m["used_percent"].as_f64())
            {
                if reset > time && (0.0..=100.0).contains(&used) {
                    let day = self.days.entry(key).or_default();
                    if day.weekly.is_none_or(|(t, _, _)| time < t) {
                        day.weekly = Some((time, reset, used));
                    }
                }
            }
        }
        let cumulative = info
            .total_token_usage
            .as_ref()
            .map(|v| num(&v["total_tokens"]))
            .unwrap_or(0);
        if cumulative > 0 {
            // Replayed events may omit optional counters or add zero fields.
            // Compare only the four measured counts and the running total.
            let sample = (cumulative, counts);
            if self.previous == Some(sample) {
                return;
            }
            self.last = Some(line);
            self.previous = Some(sample);
        } else {
            self.last = None;
            self.previous = None;
        }
        let mut summed = self.days.get(&key).map_or([0; 4], |d| d.counts);
        for (n, v) in summed.iter_mut().zip(counts) {
            if !(0..=LIMIT).contains(&v) || *n > LIMIT - v {
                return;
            }
            *n += v;
        }
        // A second, timestamp-independent proof is used only to distinguish
        // corrected dates from missing logs. Never infer a move from totals
        // alone or from a stream with missing cumulative counters.
        if cumulative <= 0 {
            self.usage_fingerprint = None;
        } else if let Some(proof) = &mut self.usage_fingerprint {
            let mut hash = Context::new(&ring::digest::SHA256);
            hash.update(proof);
            for n in [line[0] as i64, line[1] as i64, cumulative]
                .into_iter()
                .chain(counts)
            {
                hash.update(&n.to_le_bytes());
            }
            proof.copy_from_slice(hash.finish().as_ref());
        }
        self.days.entry(key).or_default().counts = summed;
    }
}

// A split matching line may contain very large unrelated fields. Re-read it
// through a bounded view. Serde ignores unrelated keys without building a DOM.
struct Slice<'a> {
    file: &'a File,
    pos: u64,
}
impl Read for Slice<'_> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read_at(dst, self.pos)?;
        self.pos += n as u64;
        Ok(n)
    }
}

use base64::{engine::general_purpose::STANDARD, Engine};
use ring::digest::Context;
// Model and deduplication checkpoints may reference an unusually long row.
// Re-read that row with bounded scratch, never invalidate the entire file
// merely because the referenced event spans more than one scan block.
fn checkpoint(file: &File, [start, end]: [usize; 2]) -> io::Result<Record> {
    let len = end
        .checked_sub(start)
        .filter(|n| *n > 0)
        .ok_or_else(crate::store::invalid)?;
    if len <= BUFFER {
        let mut data = vec![0; len];
        file.read_exact_at(&mut data, start as u64)?;
        return serde_json::from_slice(&data).map_err(|_| crate::store::invalid());
    }
    let mut range = Slice {
        file,
        pos: start as u64,
    }
    .take(len as u64);
    let record = serde_json::from_reader(BufReader::with_capacity(32 * 1024, &mut range))
        .map_err(|_| crate::store::invalid())?;
    if range.limit() != 0 {
        return Err(crate::store::invalid());
    }
    Ok(record)
}
pub(super) fn restore(file: &File, range: [usize; 2], totals: &mut Summary) -> io::Result<()> {
    let record = checkpoint(file, range)?;
    if record.payload.kind != "thread_settings_applied" {
        return Err(crate::store::invalid());
    }
    totals.consume(record, range);
    Ok(())
}
impl Summary {
    pub(super) fn resume(&mut self, file: &File, range: [usize; 2]) -> io::Result<()> {
        let record = checkpoint(file, range)?;
        let mut tmp = Self::default();
        tmp.consume(record, range);
        self.previous = tmp.previous;
        self.last = tmp.last;
        if self.last != Some(range) {
            return Err(crate::store::invalid());
        }
        Ok(())
    }
}
/// A previous prefix is reusable only if every candidate row is identical
/// at the same byte offset. The raw bytes of skipped conversations never
/// enter a checkpoint. A boundary crossing does not invalidate this proof.
pub(super) fn digest(hash: &Context) -> String {
    STANDARD.encode(hash.clone().finish())
}

pub(super) fn scan(
    file: &File,
    from: usize,
    size: usize,
    mut totals: Option<&mut Summary>,
    hash: &mut Context,
) -> io::Result<()> {
    let token = Finder::new(TOKEN);
    let settings = Finder::new(SETTINGS);
    let overlap = TOKEN.len().max(SETTINGS.len()) - 1;
    let mut data = vec![0u8; BUFFER];
    let mut split = Vec::new();
    let mut large = Vec::new();
    let (mut row, mut offset, mut matched) = (from, from, false);
    while offset < size {
        let start = row.max(offset.saturating_sub(overlap));
        let count = (size - start).min(BUFFER);
        let block = &mut data[..count];
        file.read_exact_at(block, start as u64)?;
        offset = start + count;
        // An attachment can span many blocks. Neither marker can begin in a
        // block with no quote; no newline means the row start stays unchanged.
        // Read the usual overlap again, including partial markers on the edge.
        if !matched && memchr::memchr2(b'"', b'\n', block).is_none() {
            continue;
        }
        // Search each block twice instead of looking for both markers on
        // every conversation line. Merge marker positions in source order.
        let mut tokens = token.find_iter(block).peekable();
        let mut models = settings.find_iter(block).peekable();
        let markers = std::iter::from_fn(|| match (tokens.peek(), models.peek()) {
            (Some(a), Some(b)) if b < a => models.next(),
            (Some(_), _) => tokens.next(),
            _ => models.next(),
        });
        let mut next = 0;
        for hit in matched.then_some(0).into_iter().chain(markers) {
            if hit < next {
                continue;
            }
            if let Some(last) = memrchr(b'\n', &block[next..hit]) {
                row = start + next + last + 1;
            }
            let end = memchr(b'\n', &block[hit..]).map_or(count, |n| hit + n);
            matched = end == count && offset < size;
            if matched {
                break;
            }
            let len = start + end - row;
            // The usual case borrows the block. A split event is reread into
            // reusable bounded scratch. Even very long events are streamed.
            let part = if row >= start {
                Some(&block[row - start..end])
            } else if len <= BUFFER {
                split.resize(len, 0);
                file.read_exact_at(&mut split, row as u64)?;
                Some(split.as_slice())
            } else {
                None
            };
            hash.update(&(row as u64).to_le_bytes());
            hash.update(&(len as u64).to_le_bytes());
            if let Some(bytes) = part {
                hash.update(bytes);
            } else {
                // Preserve the legacy offset/length/row digest even when one
                // matching JSON line exceeds our fixed-size parsing buffer.
                large.resize(32 * 1024, 0);
                let mut pos = row;
                while pos < row + len {
                    let n = (row + len - pos).min(large.len());
                    file.read_exact_at(&mut large[..n], pos as u64)?;
                    hash.update(&large[..n]);
                    pos += n;
                }
            }
            if let Some(totals) = totals.as_deref_mut() {
                let result = if let Some(bytes) = part {
                    serde_json::from_slice::<Record>(bytes)
                } else {
                    let stream = Slice {
                        file,
                        pos: row as u64,
                    }
                    .take(len as u64);
                    serde_json::from_reader(BufReader::with_capacity(32 * 1024, stream))
                };
                match result {
                    Ok(record) => totals.consume(record, [row, start + end]),
                    Err(e) if e.is_io() => return Err(io::Error::other("input read failed")),
                    Err(_) => {}
                }
            }
            next = end + 1;
            row = start + next;
        }
        if !matched && next < count {
            if let Some(last) = memrchr(b'\n', &block[next..]) {
                row = start + next + last + 1;
            }
        }
    }
    Ok(())
}
