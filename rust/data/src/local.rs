use crate::{
    calendar, cost,
    model::enabled,
    scanner::{self, Summary, LIMIT},
    store, RETENTION_DAYS,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{Days, Local};
use ring::digest::{digest, Context, SHA256};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, Metadata},
    io,
    os::unix::fs::{FileExt, MetadataExt},
    path::Path,
    sync::Mutex,
};
use walkdir::WalkDir;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Weekly {
    time: f64,
    reset: f64,
    used: f64,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Row {
    tokens: i64,
    open_code_tokens: i64,
    input_tokens: i64,
    output_tokens: i64,
    cached_tokens: i64,
    #[serde(rename = "costUSD")]
    cost: f64,
    has_cost: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_weekly: Option<Weekly>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    model_lines: Vec<[usize; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    event_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    usage_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resume_line: Option<[usize; 2]>,
    #[serde(skip)]
    models: BTreeSet<String>,
}
impl Row {
    fn valid(&self) -> bool {
        (0..=self.tokens).contains(&self.open_code_tokens)
            && [
                self.tokens,
                self.input_tokens,
                self.output_tokens,
                self.cached_tokens,
            ]
            .into_iter()
            .all(|n| (0..=LIMIT).contains(&n))
            && self.cost.is_finite()
            && self.cost >= 0.
            && self
                .first_weekly
                .as_ref()
                .is_none_or(|w| w.time > 0. && w.reset > w.time && (0.0..=100.).contains(&w.used))
    }
    fn empty(&self) -> bool {
        self.tokens == 0 && !self.has_cost
    }
    fn add(&mut self, other: &Self) -> io::Result<()> {
        if !other.valid() {
            return Err(store::invalid());
        }
        self.tokens += other.tokens;
        self.open_code_tokens += other.open_code_tokens;
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cached_tokens += other.cached_tokens;
        self.cost += other.cost;
        self.has_cost |= other.has_cost;
        self.models.extend(other.models.iter().cloned());
        if other
            .first_weekly
            .as_ref()
            .is_some_and(|w| self.first_weekly.as_ref().is_none_or(|v| w.time < v.time))
        {
            self.first_weekly = other.first_weekly.clone();
        }
        if !self.valid() {
            return Err(store::invalid());
        }
        Ok(())
    }
}

type ByFile = BTreeMap<String, Row>;
type Rollouts = BTreeMap<String, ByFile>;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Archive<T = ByFile> {
    #[serde(rename = "timeZone")]
    zone: String,
    codex: BTreeMap<String, T>,
    opencode: BTreeMap<String, Row>,
}

fn zone() -> String {
    std::env::var("TZ")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| iana_time_zone::get_timezone().ok())
        .unwrap_or_else(|| Local::now().offset().to_string())
}
// Preserve a valid foreign-zone archive, but never merge its calendar
// dates into another local timezone.
fn decode(bytes: Option<&[u8]>, zone: &str) -> (Archive, bool) {
    let archive = bytes.and_then(|b| serde_json::from_slice::<Archive>(b).ok());
    let foreign = archive.as_ref().is_some_and(|a| a.zone != zone);
    let saved = archive
        .filter(|v| v.zone == zone)
        .unwrap_or_else(|| Archive {
            zone: zone.to_string(),
            codex: BTreeMap::new(),
            opencode: BTreeMap::new(),
        });
    (saved, foreign)
}

fn opencode(config: &Value) -> bool {
    enabled(config, "opencode") && config["providers"]["opencode"]["costEnabled"] != false
}

fn live_codex_day(day: &str, saved: &Rollouts, seen: &Rollouts) -> io::Result<(Row, bool)> {
    let mut total = Row::default();
    let mut retained = false;
    for (id, r) in saved
        .get(day)
        .into_iter()
        .flatten()
        .filter(|(_, r)| r.valid() && r.open_code_tokens == 0 && !r.empty())
    {
        total.add(r)?;
        retained |= !seen
            .get(day)
            .and_then(|m| m.get(id))
            .is_some_and(|live| !live.empty() && live.valid());
    }
    for row in seen.get(day).into_iter().flatten().map(|(_, row)| row) {
        total.models.extend(row.models.iter().cloned());
    }
    Ok((total, retained))
}

fn render(
    database: &BTreeMap<String, Row>,
    config: &Value,
    days: &[String],
    live_db: &BTreeSet<String>,
    mut codex: impl FnMut(&str) -> io::Result<(Row, bool)>,
) -> io::Result<Value> {
    let mut result = json!({});
    for day in days {
        let mut retained = BTreeSet::new();
        let mut total = Row::default();
        if enabled(config, "codex") {
            let (daily, archived) = codex(day)?;
            total = daily;
            if archived {
                retained.insert("codex");
            }
        }
        if opencode(config) {
            if let Some(row) = database
                .get(day)
                .filter(|r| r.valid() && r.open_code_tokens == r.tokens && !r.empty())
            {
                total.add(row)?;
                if !live_db.contains(day) {
                    retained.insert("opencode");
                }
            }
        }
        if !total.empty() {
            let mut v = serde_json::to_value(&total)?;
            v["codexTokens"] = json!(total.tokens - total.open_code_tokens);
            v["models"] = json!(total.models);
            v["retainedSources"] = json!(retained);
            result[day] = v;
        }
    }
    Ok(result)
}

// A preview needs one total per day, never per-file checkpoints. Fold the
// JSON map as it is read so large archives do not materialize a second ledger.
#[derive(Deserialize)]
struct ArchivedDay(#[serde(deserialize_with = "sum_files")] Row);
fn sum_files<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Row, D::Error> {
    use serde::de::{Error, MapAccess, Visitor};
    struct Sum;
    impl<'de> Visitor<'de> for Sum {
        type Value = Row;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("daily rollout statistics")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut m: M) -> Result<Row, M::Error> {
            let mut total = Row::default();
            let mut ids = std::collections::HashSet::new();
            while let Some((id, row)) = m.next_entry::<String, Row>()? {
                if !ids.insert(id) {
                    return Err(M::Error::custom("duplicate rollout"));
                }
                if row.valid() && row.open_code_tokens == 0 && !row.empty() {
                    total.add(&row).map_err(M::Error::custom)?;
                }
            }
            Ok(total)
        }
    }
    de.deserialize_map(Sum)
}

/// Read-only preview. Never opens source logs, rewrites the archive, or requests a lock.
pub fn load_local(dir: &Path, config: &Value) -> io::Result<Value> {
    if !enabled(config, "codex") && !opencode(config) {
        return Ok(json!({}));
    }
    let path = dir.join("local-usage.json");
    let file = match store::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(e),
    };
    let mut archive: Archive<ArchivedDay> =
        serde_json::from_reader(io::BufReader::with_capacity(32 * 1024, file))
            .map_err(|_| store::invalid())?;
    if archive.zone != zone() {
        return Ok(json!({}));
    }
    render(
        &archive.opencode,
        config,
        &calendar::keys(Local::now().date_naive(), RETENTION_DAYS),
        &BTreeSet::new(),
        |day| {
            let sum = archive
                .codex
                .remove(day)
                .map(|entry| entry.0)
                .unwrap_or_default();
            let retained = !sum.empty();
            Ok((sum, retained))
        },
    )
}

/// An opaque, in-memory identity for the rendered daily totals. Never persists
/// models or source identifiers. Recheck before reuse, including at local midnight.
pub fn local_key(dir: &Path, config: &Value) -> Option<String> {
    let m = dir.join("local-usage.json").symlink_metadata().ok()?;
    m.is_file().then(|| {
        format!(
            "{}:{}:{}:{}:{}",
            version(&m),
            zone(),
            calendar::today(),
            enabled(config, "codex"),
            opencode(config)
        )
    })
}

fn version(m: &Metadata) -> String {
    let stamp = format!(
        "v1:{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec()
    );
    STANDARD.encode(digest(&SHA256, stamp.as_bytes()))
}

fn restore(file: &File, bytes: usize, prior: &ByFile) -> io::Result<Summary> {
    let mut totals = Summary::default();
    for (date, row) in prior {
        let key = calendar::day(date).ok_or_else(store::invalid)?;
        for &line in &row.model_lines {
            if line[1] > bytes {
                return Err(store::invalid());
            }
            scanner::restore(file, line, &mut totals)?;
        }
        let d = totals.days.entry(key).or_default();
        d.counts = [
            row.tokens,
            row.input_tokens,
            row.output_tokens,
            row.cached_tokens,
        ];
        d.weekly = row.first_weekly.as_ref().map(|w| (w.time, w.reset, w.used));
    }
    Ok(totals)
}

fn read_rollout(file: &File, m: &Metadata, prior: &ByFile) -> io::Result<ByFile> {
    let size = m.len() as usize;
    let version = version(m);
    let mut hash = Context::new(&SHA256);
    let mut from = 0;
    let mut totals = Summary::default();
    let cache = prior.values().next().filter(|first| {
        first.file_bytes.is_some()
            && first.file_version.is_some()
            && prior.values().all(|r| {
                r.valid()
                    && r.open_code_tokens == 0
                    && r.file_bytes == first.file_bytes
                    && r.file_version == first.file_version
                    && r.event_digest == first.event_digest
                    && r.usage_fingerprint == first.usage_fingerprint
                    && r.resume_line == first.resume_line
            })
    });
    if let Some(first) = cache {
        let limit = first.file_bytes.unwrap();
        let same = limit == size && first.file_version.as_deref() == Some(&version);
        // Growth alone does not prove append-only writes. Recheck marker positions and
        // matching bytes in the prefix before skipping their JSON and date decoding.
        let growing = limit > 0 && limit < size && first.event_digest.is_some();
        if growing {
            scanner::scan(file, 0, limit, None, &mut hash)?;
        }
        if same || growing && Some(scanner::digest(&hash)) == first.event_digest {
            if let Ok(mut cached) = restore(file, limit, prior) {
                let resumed = same
                    || first
                        .resume_line
                        .is_none_or(|line| line[1] <= limit && cached.resume(file, line).is_ok());
                if resumed {
                    totals = cached;
                    from = limit;
                }
            }
        }
        if from == 0 {
            hash = Context::new(&SHA256);
        }
    }
    totals.usage_fingerprint = if from == 0 {
        // Scope the proof to this physical file as well as the rollout ID.
        // No path, content or raw filesystem identifiers are persisted.
        let source = format!("{}:{}", m.dev(), m.ino());
        digest(&SHA256, source.as_bytes()).as_ref().try_into().ok()
    } else {
        // Older checkpoints remain usable; never rescan just for a proof.
        cache
            .and_then(|c| c.usage_fingerprint.as_ref())
            .and_then(|s| STANDARD.decode(s).ok()?.try_into().ok())
    };
    if from < size {
        scanner::scan(file, from, size, Some(&mut totals), &mut hash)?;
    }
    let fingerprint = totals.usage_fingerprint.map(|v| STANDARD.encode(v));
    let mut last = [0; 1];
    if size > 0 {
        file.read_exact_at(&mut last, (size - 1) as u64)?;
    }
    let proof = if last != [b'\n'] {
        None
    } else if from == size {
        cache.and_then(|c| c.event_digest.clone())
    } else {
        Some(scanner::digest(&hash))
    };
    let resume = if from == size {
        cache.and_then(|c| c.resume_line)
    } else {
        totals.last
    };
    let after = file.metadata()?;
    if after.len() < m.len() || (after.len() == m.len() && self::version(&after) != version) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut days = ByFile::new();
    for (date, d) in totals.days {
        let [tokens, input_tokens, output_tokens, cached_tokens] = d.counts;
        let row = Row {
            tokens,
            input_tokens,
            output_tokens,
            cached_tokens,
            models: d.models,
            model_lines: d.lines,
            first_weekly: d
                .weekly
                .map(|(time, reset, used)| Weekly { time, reset, used }),
            file_version: Some(version.clone()),
            file_bytes: Some(size),
            event_digest: proof.clone(),
            usage_fingerprint: fingerprint.clone(),
            resume_line: resume,
            ..Row::default()
        };
        days.insert(date.to_string(), row);
    }
    Ok(days)
}
// A rollout with no events has no daily row to carry its version. Store only
// bounded process-local generation IDs, not source paths, models, or content.
type EmptyFiles = BTreeSet<(String, u64)>;
// Swift hashes the path suffix including the leading slash when a rollout
// has no UUID. Early Rust builds omitted the slash. Only a real source path
// can prove the two opaque keys refer to the same file.
type Aliases = BTreeMap<String, String>;
fn merge_aliases(rows: &mut Rollouts, aliases: &Aliases) -> bool {
    let mut changed = false;
    for (old, canonical) in aliases {
        for day in rows.values_mut() {
            if let Some(row) = day.remove(old) {
                // Keep a single archived observation for missing days. Live
                // observations replace it below, just like UUID-based rows.
                day.entry(canonical.clone()).or_insert(row);
                changed = true;
            }
        }
    }
    changed
}
fn read_codex(
    home: &Path,
    prior: &Rollouts,
    days: &[String],
    empty: &mut EmptyFiles,
    aliases: &mut Aliases,
) -> Rollouts {
    let previous_empty = std::mem::take(empty);
    let root = home.join(".codex/sessions");
    let cutoff = Local::now().date_naive() - Days::new(RETENTION_DAYS as u64 + 1);
    let mut result = Rollouts::new();
    for entry in WalkDir::new(&root)
        .follow_root_links(false)
        .into_iter()
        .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .flatten()
    {
        let path = entry.path();
        if !entry.file_type().is_file() || path.extension().is_none_or(|s| s != "jsonl") {
            continue;
        }
        let Ok(file) = store::open(path) else {
            continue;
        };
        let Ok(meta) = file.metadata() else { continue };
        if meta
            .modified()
            .is_ok_and(|t| chrono::DateTime::<Local>::from(t).date_naive() < cutoff)
        {
            continue;
        }
        let generation =
            (meta.len() >= 1024 * 1024 && empty.len() < 256).then(|| (version(&meta), meta.len()));
        if let Some(ref key) = generation {
            if previous_empty.contains(key) {
                empty.insert(key.clone());
                continue;
            }
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let hash = |s: &str| STANDARD.encode(digest(&SHA256, s.as_bytes()));
        let id = if let Some(uuid) = name
            .get(name.len().saturating_sub(36)..)
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
        {
            hash(&uuid.hyphenated().to_string().to_ascii_uppercase())
        } else {
            let relative = path.strip_prefix(&root).unwrap_or(path).to_string_lossy();
            let canonical = hash(&format!("/{relative}"));
            let old = hash(&relative);
            if prior.values().any(|day| day.contains_key(&old)) {
                aliases.insert(old, canonical.clone());
            }
            canonical
        };
        let cached = prior
            .iter()
            .filter_map(|(date, map)| map.get(&id).map(|r| (date.clone(), r.clone())))
            .collect();
        let Ok(rows) = read_rollout(&file, &meta, &cached) else {
            continue;
        };
        if rows.is_empty() {
            if let Some(key) = generation {
                empty.insert(key);
            }
        }
        for (date, row) in rows {
            if days.binary_search(&date).is_err() {
                continue;
            }
            let current = result.entry(date).or_default();
            if current.get(&id).is_none_or(|r| r.tokens < row.tokens) {
                current.insert(id.clone(), row);
            }
        }
    }
    result
}

fn open_row(d: &Value) -> Option<Row> {
    let t = &d["tokens"];
    let input = t["input"].as_i64()?;
    let output = t["output"].as_i64()?;
    let tokens = input.checked_add(output)?;
    let out = Row {
        tokens,
        input_tokens: input,
        output_tokens: output,
        open_code_tokens: tokens,
        cached_tokens: t["cacheRead"].as_i64()?,
        cost: d["cost"].as_f64()?,
        // Legacy OpenCode databases may have no price column at all.
        has_cost: d["cost"].as_f64()? > 0.,
        models: crate::model::array(&d["models"])
            .iter()
            .filter_map(|s| s.as_str().map(String::from))
            .collect(),
        ..Row::default()
    };
    (out.valid() && (tokens > 0 || out.cost > 0.)).then_some(out)
}

static READER: Mutex<EmptyFiles> = Mutex::new(EmptyFiles::new());

// Treat a missing day as a correction only when the same complete stream
// has moved within the retained date range. A truncated/replaced source, a
// partial line or an older checkpoint without proof cannot erase history.
fn reconcile_dates(saved: &mut Rollouts, seen: &Rollouts) -> bool {
    let mut moved = Vec::new();
    for (day, files) in saved.iter() {
        for (id, old) in files {
            if old.usage_fingerprint.is_none()
                || old.event_digest.is_none()
                || seen
                    .get(day)
                    .and_then(|m| m.get(id))
                    .is_some_and(|r| !r.empty())
            {
                continue;
            }
            let same_stream = |r: &Row| {
                r.valid()
                    && !r.empty()
                    && r.file_bytes == old.file_bytes
                    && r.usage_fingerprint == old.usage_fingerprint
                    && r.event_digest.is_some()
            };
            let total = |map: &Rollouts, changed: bool| {
                map.values()
                    .filter_map(|m| m.get(id))
                    .filter(|r| same_stream(r) && (r.event_digest != old.event_digest) == changed)
                    .map(|r| r.tokens as i128)
                    .sum::<i128>()
            };
            let new = total(seen, true);
            if new > 0 && new == total(saved, false) {
                moved.push((day.clone(), id.clone()));
            }
        }
    }
    if moved.is_empty() {
        return false;
    }
    for (day, id) in moved {
        if let Some(files) = saved.get_mut(&day) {
            files.remove(&id);
        }
    }
    saved.retain(|_, files| !files.is_empty());
    true
}

/// Synchronous background operation. A scan uses the fixed initial file length.
/// The interprocess lock is held only while merging numeric results.
pub fn refresh_local(dir: &Path, home: &Path, config: &Value) -> io::Result<Value> {
    refresh_local_keyed(dir, home, config).map(|(data, _)| data)
}

/// Capture the identity while still holding the archive lock. A parallel
/// writer cannot make a live result appear to match a later archive.
pub fn refresh_local_keyed(
    dir: &Path,
    home: &Path,
    config: &Value,
) -> io::Result<(Value, Option<String>)> {
    let mut empty = READER.lock().unwrap_or_else(|e| e.into_inner());
    if !enabled(config, "codex") && !opencode(config) {
        return Ok((json!({}), None));
    }
    let path = dir.join("local-usage.json");
    let zone = zone();
    let days = calendar::keys(Local::now().date_naive(), RETENTION_DAYS);
    let initial = store::read(&path)?;
    let (mut old, switching_zone) = decode(initial.as_deref(), &zone);
    let previous_zone = path.with_added_extension("previous-zone");
    let mut restoring = false;
    if switching_zone {
        // One bounded sibling. store::read refuses symlinks, non-files and
        // archives over 64 MiB. Never replace unknown or malformed data.
        if let Some(raw) = store::read(&previous_zone)? {
            let archive: Archive = serde_json::from_slice(&raw).map_err(|_| store::invalid())?;
            if archive.zone == zone {
                old = archive;
                restoring = true;
            }
        }
    }
    let mut aliases = Aliases::new();
    let mut seen = if enabled(config, "codex") {
        read_codex(home, &old.codex, &days, &mut empty, &mut aliases)
    } else {
        Rollouts::new()
    };
    let costs = if opencode(config) {
        cost::database_daily(&cost::database_path(home), RETENTION_DAYS).unwrap_or_default()
    } else {
        vec![]
    };
    if initial.is_none() && seen.is_empty() && !costs.iter().any(|v| open_row(v).is_some()) {
        return Ok((json!({}), None));
    }
    let _lock = store::lock(&path)?;
    let current = store::read(&path)?;
    if current.is_none() && initial.is_some() {
        return Ok((json!({}), None));
    }
    // Most scans are the sole writer. Reuse the already decoded archive instead
    // of holding three complete trees and serializing every unchanged model.
    if zone != self::zone() || days.last() != Some(&calendar::today()) {
        // Never commit a scan straddling a timezone or date change.
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut changed = merge_aliases(&mut old.codex, &aliases) || restoring;
    let (mut saved, prior) = if initial == current {
        (old, None)
    } else {
        let (mut newer, foreign) = decode(current.as_deref(), &zone);
        if switching_zone || foreign {
            return Err(io::ErrorKind::Interrupted.into());
        }
        changed = merge_aliases(&mut newer.codex, &aliases);
        (newer, Some(old))
    };
    drop(initial);
    let count = saved.codex.len() + saved.opencode.len();
    saved.codex.retain(|k, _| days.binary_search(k).is_ok());
    saved.opencode.retain(|k, _| days.binary_search(k).is_ok());
    changed |= count != saved.codex.len() + saved.opencode.len();
    if prior.is_none() {
        changed |= reconcile_dates(&mut saved.codex, &seen);
    }
    for (day, files) in &mut seen {
        files.retain(|id, row| {
            let existing = saved.codex.get(day).and_then(|m| m.get(id));
            // A parallel writer's newer observation wins, including its provenance.
            if prior
                .as_ref()
                .is_some_and(|a| existing != a.codex.get(day).and_then(|m| m.get(id)))
            {
                return false;
            }
            if row.valid() && !row.empty() {
                let models = std::mem::take(&mut row.models);
                if existing != Some(row) {
                    saved
                        .codex
                        .entry(day.clone())
                        .or_default()
                        .insert(id.clone(), row.clone());
                    changed = true;
                }
                row.models = models;
            }
            true
        });
    }
    let mut live_db = BTreeSet::new();
    for d in costs {
        let Some(day) = d["date"].as_str() else {
            continue;
        };
        if let Some(mut row) = open_row(&d) {
            let existing = saved.opencode.get(day);
            if prior
                .as_ref()
                .is_some_and(|a| existing != a.opencode.get(day))
            {
                continue;
            }
            let models = std::mem::take(&mut row.models);
            changed |= existing != Some(&row);
            row.models = models;
            saved.opencode.insert(day.to_owned(), row);
            live_db.insert(day.to_owned());
        }
    }
    drop(prior);
    if changed {
        let bytes = serde_json::to_vec(&saved)?;
        if current.as_deref() != Some(bytes.as_slice()) {
            if let Some(raw) = current {
                if switching_zone {
                    // Complete the private copy before replacing the original.
                    // No file is created if the new zone had no available data.
                    store::atomic(&previous_zone, &raw)?;
                } else if serde_json::from_slice::<Archive>(&raw).is_err() {
                    store::backup(&path, &raw, true)?;
                }
            }
            store::atomic(&path, &bytes)?;
        }
    }
    let data = render(&saved.opencode, config, &days, &live_db, |day| {
        live_codex_day(day, &saved.codex, &seen)
    })?;
    let key = if days.last() == Some(&calendar::today()) && zone == self::zone() {
        local_key(dir, config)
    } else {
        None
    };
    Ok((data, key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn empty_rollouts_are_rechecked_after_append_replace_truncate_and_delete() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".codex/sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("rollout.jsonl");
        let day = calendar::today();
        let old = Rollouts::new();
        let scan = |cache: &mut EmptyFiles| {
            read_codex(
                home.path(),
                &old,
                std::slice::from_ref(&day),
                cache,
                &mut Aliases::new(),
            )
        };
        let mut cache = EmptyFiles::new();
        let mut zeros = vec![b'x'; 1024 * 1024];
        zeros.push(b'\n');
        std::fs::write(&file, &zeros).unwrap();
        assert!(scan(&mut cache).is_empty());
        assert_eq!(cache.len(), 1);
        let first = cache.clone();
        assert!(scan(&mut cache).is_empty());
        assert_eq!(cache, first);
        let event = json!({"timestamp":Local::now().to_rfc3339(),"payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":5}}}});
        let mut f = File::options().append(true).open(&file).unwrap();
        writeln!(f, "{event}").unwrap();
        assert_eq!(scan(&mut cache)[&day].values().next().unwrap().tokens, 5);
        assert!(cache.is_empty());
        f.set_len(zeros.len() as u64).unwrap();
        assert!(scan(&mut cache).is_empty());
        assert_eq!(cache.len(), 1);
        let other = dir.join("replacement");
        let line = format!("{event}\n");
        zeros[..line.len()].copy_from_slice(line.as_bytes());
        std::fs::write(&other, &zeros).unwrap();
        std::fs::rename(&other, &file).unwrap();
        assert_eq!(scan(&mut cache)[&day].values().next().unwrap().tokens, 5);
        std::fs::write(&file, vec![b'x'; 1024 * 1024]).unwrap();
        assert!(scan(&mut cache).is_empty());
        assert_eq!(cache.len(), 1);
        std::fs::remove_file(file).unwrap();
        assert!(scan(&mut cache).is_empty());
        assert!(cache.is_empty());
    }
}
