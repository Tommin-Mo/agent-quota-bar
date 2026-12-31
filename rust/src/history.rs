//! The selected day and the seven-day trend always share the same in-memory ledger.
//! Changing the selection never opens a file or schedules another scan.
use crate::view::{Align::*, Face::*, *};
use aqb_data::{history_days, history_stats, month, token_text, RETENTION_DAYS};
use chrono::{Datelike, Duration, Local, NaiveDate};
use serde_json::Value;

pub const SIZE: (f64, f64) = (912., 588.);
pub const MIN: (f64, f64) = (808., 518.);

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn date_label(d: NaiveDate) -> String {
    format!("{}月{}日", d.month(), d.day())
}
fn relative_day(day: NaiveDate, today: NaiveDate) -> &'static str {
    match (today - day).num_days() {
        0 => "今天",
        1 => "昨天",
        2 => "前天",
        _ => "",
    }
}
fn short(d: NaiveDate) -> String {
    format!("{}/{}", d.month(), d.day())
}
fn date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}
fn label_name(s: &str) -> String {
    caption_name(s).to_owned()
}
fn range() -> (NaiveDate, NaiveDate) {
    let today = Local::now().date_naive();
    (today - Duration::days(RETENTION_DAYS as i64 - 1), today)
}
#[derive(Default)]
pub struct Ledger {
    pub history: Value,
    pub local: Value,
    pub days: Value,
    pub selected: Option<NaiveDate>,
    pub(super) preferred_day: Option<u32>,
    pub page: usize,
    pub loading: bool,
    pub error: Option<String>,
    pub detail: String,
    pub distinguish: bool,
}
impl Ledger {
    pub fn update(&mut self, cfg: &Value) {
        self.days = history_days(&self.history, &self.local, cfg);
    }
    pub fn day(&self) -> NaiveDate {
        let (lo, hi) = range();
        self.selected.unwrap_or(hi).clamp(lo, hi)
    }
    pub fn choose(&mut self, a: &Action) -> bool {
        let old = self.day();
        let (lo, hi) = range();
        let new = match a {
            Action::ShowDay(s) => date(s),
            Action::ShiftDay(n) => old.checked_add_signed(Duration::days(*n as i64)),
            Action::ShiftMonth(n) => {
                // Keep the original day across a shorter month or the retention boundary.
                let one = chrono::Months::new(1);
                let target = match n {
                    -1 => old.checked_sub_months(one),
                    1 => old.checked_add_months(one),
                    _ => None,
                };
                let Some(target) = target else { return false };
                if target.clamp(lo, hi).month() == old.month() {
                    return false;
                }
                let preferred = *self.preferred_day.get_or_insert(old.day());
                Some(target.with_day(preferred).unwrap_or(target))
            }
            Action::Today => Some(hi),
            _ => None,
        }
        .unwrap_or(old)
        .clamp(lo, hi);
        if !matches!(a, Action::ShiftMonth(_)) {
            self.preferred_day = None;
        }
        self.selected = if new == hi { None } else { Some(new) };
        if old != new {
            self.page = 0;
            true
        } else {
            false
        }
    }
    fn at(&self, d: NaiveDate) -> &Value {
        &self.days[d.to_string()]
    }
    fn day_summary(&self, day: NaiveDate, today: NaiveDate) -> String {
        let d = self.at(day);
        let mut parts = vec![format!("{} {}", date_label(day), relative_day(day, today))
            .trim_end()
            .to_owned()];
        let entries = rows(&d["entries"]);
        if entries.is_empty() {
            parts.push("没有额度快照".into())
        }
        for e in entries {
            parts.push(format!(
                "{}  {}{}",
                caption_name(text(&e["provider"])),
                if text(&e["accountScope"]).is_empty() {
                    ""
                } else {
                    "累计 "
                },
                text(&e["displayConsumed"])
            ));
        }
        if let Some(n) = d["local"]["tokens"].as_i64().filter(|x| *x > 0) {
            parts.push(format!("本机 {} Token", number(n as f64, 0)))
        }
        parts.join("，")
    }
    pub fn scene(&self, t: Theme, w: f64, h: f64) -> Scene {
        let mut c = Scene::new(w, h, t);
        let date = self.day();
        let stats = history_stats(&self.days, &date.to_string());
        let pad = 18.;
        let top = 67.;
        let bottom = 124.;
        let content = (w - 2. * pad).min(1030.);
        let x = (w - content) * 0.5;
        let left = ((content - 16.) * 0.455).floor();
        let right = content - left - 16.;
        let len = h - top - bottom - 2. * pad;
        let calendar = rect(x, top, left, len);
        let day = rect(x + left + 16., top, right, len);
        let usage = rect(x, top + len + pad, content, bottom);
        c.icon(rect(x + 3., 23., 20., 20.), "calendar", t.accent);
        c.text(
            rect(x + 33., 15., 165., 34.),
            "用量历史",
            Title,
            21.,
            t.ink,
            Left,
        );
        let edge = x + content;
        let stat_values = [
            (
                edge - 211.,
                format!("{} 月有消耗", date.month()),
                &stats["activeDays"],
            ),
            (edge - 91., "当前连续".into(), &stats["streak"]),
        ];
        c.fill(rect(edge - 113., 19., 1., 28.), t.line, 0.);
        for (sx, name, n) in stat_values {
            c.text(rect(sx, 10., 100., 17.), name, Medium, 11., t.muted, Left);
            c.text(
                rect(sx, 27., 92., 23.),
                format!("{} 天", n.as_i64().unwrap_or_default()),
                Number,
                17.,
                t.ink,
                Left,
            );
        }
        self.calendar(&mut c, calendar);
        self.daily(&mut c, day);
        self.trend(&mut c, usage, left + 8.);
        c
    }
    fn calendar(&self, c: &mut Scene, r: Rect) {
        let t = c.theme;
        c.card(r);
        let selected = self.day();
        let m = month(&selected.to_string());
        let x = r.x + 17.;
        let end = r.max_x() - 17.;
        let w = end - x;
        let (lo, today) = range();
        let month_label = format!("{} 年 {} 月", selected.year(), selected.month());
        let month_width = 126.;
        c.text(
            rect(x + 28., r.y + 12., month_width, 31.),
            month_label,
            Number,
            17.,
            t.ink,
            Center,
        );
        for (offset, title, symbol, by, key) in [
            (0., "上个月", "chevron.left", -1, "previous"),
            (28. + month_width, "下个月", "chevron.right", 1, "next"),
        ] {
            let b = rect(x + offset, r.y + 13., 28., 29.);
            c.tool(b, title, symbol, Action::ShiftMonth(by), m[key].is_string());
        }
        if selected != today {
            let today_button = rect(end - 82., r.y + 13., 82., 29.);
            c.button(today_button, "回到今天", Action::Today, false);
        }
        let sx = (w + 5.) / 7.;
        for (i, v) in ["一", "二", "三", "四", "五", "六", "日"]
            .iter()
            .enumerate()
        {
            c.text(
                rect(x + i as f64 * sx, r.y + 51., sx - 5., 18.),
                *v,
                Medium,
                12.,
                t.muted,
                Center,
            );
        }
        let start = r.y + 75.;
        let sy = (r.max_y() - start - 39.) / m["rows"].as_f64().unwrap_or(5.).max(1.);
        for (i, d) in rows(&m["days"]).iter().enumerate() {
            let Some(day) = date(text(d)) else { continue };
            let b = rect(
                x + (i % 7) as f64 * sx,
                start + (i / 7) as f64 * sy,
                sx - 5.,
                sy - 5.,
            );
            let available = (lo..=today).contains(&day);
            let level = self.at(day)["intensity"].as_u64().unwrap_or_default() as usize;
            let fg = if !available {
                t.muted.mix(t.surface, 0.55)
            } else if (1..=t.heat.len()).contains(&level) {
                let bg = t.heat[level - 1];
                let ink = bg.contrast();
                c.fill(b, bg, 6.);
                if self.distinguish {
                    // Redundant length cue only when macOS requests it.
                    c.fill(
                        rect(
                            b.x + 5.,
                            b.max_y() - 6.,
                            (b.w - 10.) * level as f64 / 5.,
                            1.6,
                        ),
                        ink,
                        1.,
                    );
                }
                ink
            } else {
                t.ink
            };
            if day == selected {
                // Ring and paper gap keep the selection legible over every heat level.
                c.outline(b.inset(2.5, 2.5), t.surface, 4., 1.5);
                c.outline(b, t.ink, 6., 2.5);
            } else if day == today {
                c.fill(rect(b.max_x() - 9., b.y + 4., 5., 5.), fg, 2.5);
            }
            c.text(
                b,
                day.day().to_string(),
                if day == selected { Number } else { Digit },
                if b.h < 26. { 12. } else { 14. },
                fg,
                Center,
            );
            let summary = if available {
                self.day_summary(day, today)
            } else if day > today {
                "未来日期".into()
            } else {
                "超出本机保留范围".into()
            };
            let button = c.hit(
                b,
                format!(
                    "{}{}，{}",
                    d.as_str().unwrap_or_default(),
                    if day == selected { "，已选" } else { "" },
                    summary
                ),
                Action::ShowDay(day.to_string()),
            );
            button.enabled = available;
        }
        let y = r.max_y() - 22.;
        let left = r.mid_x() - 48.;
        c.text(
            rect(left - 24., y - 9., 16., 18.),
            "少",
            Medium,
            12.,
            t.muted,
            Center,
        );
        for (i, color) in t.heat.into_iter().enumerate() {
            c.fill(rect(left + i as f64 * 20., y - 7., 16., 14.), color, 3.);
        }
        c.text(
            rect(left + 104., y - 9., 16., 18.),
            "多",
            Medium,
            12.,
            t.muted,
            Center,
        );
    }
    fn daily(&self, c: &mut Scene, r: Rect) {
        let t = c.theme;
        c.card(r);
        let d = self.day();
        let (lo, today) = range();
        let x = r.x + 18.;
        let end = r.max_x() - 18.;
        let header_y = r.y + 14.;
        let name = date_label(d);
        let week = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
            [d.weekday().num_days_from_monday() as usize];
        let relative = relative_day(d, today);
        let date_x = if relative.is_empty() {
            x
        } else {
            c.text(
                rect(x, header_y, 44., 29.),
                relative,
                Strong,
                18.,
                t.accent,
                Left,
            );
            x + 46.
        };
        let label_w = crate::drawing::measure(t.style, Number, 18., &name)
            .width
            .ceil()
            + 2.;
        c.text(
            rect(date_x, header_y, label_w, 29.),
            name,
            Number,
            18.,
            t.ink,
            Left,
        );
        c.text(
            rect(date_x + label_w + 7., header_y + 1., 40., 28.),
            week,
            Medium,
            13.,
            t.muted,
            Left,
        );
        for (skip, sym, title, by, on) in [
            (148., "chevron.left", "前一天", -1, d > lo),
            (71., "chevron.right", "后一天", 1, d < today),
        ] {
            let b = rect(end - skip, header_y, 71., 29.);
            let color = if on {
                t.accent
            } else {
                t.muted.mix(t.surface, 0.52)
            };
            c.fill(
                b,
                if on {
                    t.wash
                } else {
                    t.wash.mix(t.surface, 0.52)
                },
                6.,
            );
            c.icon(
                rect(
                    if by < 0 { b.x + 7. } else { b.max_x() - 20. },
                    b.mid_y() - 6.5,
                    13.,
                    13.,
                ),
                sym,
                color,
            );
            c.text(
                rect(b.x + if by < 0 { 21. } else { 6. }, b.y, 44., b.h),
                title,
                Medium,
                12.5,
                color,
                Center,
            );
            let button = c.hit(b, title, Action::ShiftDay(by));
            button.enabled = on;
        }
        let entries = rows(&self.at(d)["entries"]);
        let available = r.h - 86.;
        let cap = (available / 36.).floor().clamp(4., 9.) as usize;
        let paged = cap < entries.len();
        let count = if paged { (cap - 1).max(4) } else { cap };
        let page = self.page.min(entries.len().saturating_sub(1) / count);
        c.page = page;
        let height = ((available - if paged { 26. } else { 0. })
            / (count.min(entries.len()).max(4) as f64))
            .clamp(32., 57.);
        let spacing = ((end - x) * 0.242).clamp(98., 108.);
        let a = (x + (end - x) * 0.39).floor();
        let b = a + spacing;
        let title = r.y + 52.;
        for (x, s) in [(x, "服务"), (a, "当日消耗"), (b, "末次剩余")] {
            c.text(rect(x, title, 94., 18.), s, Medium, 12., t.muted, Left)
        }
        c.line(x, title + 23., end - x);
        if entries.is_empty() {
            c.icon(
                rect(r.mid_x() - 14., r.mid_y() - 17., 28., 28.),
                "calendar.badge.clock",
                t.muted,
            );
            c.text(
                rect(x, r.mid_y() + 18., end - x, 20.),
                self.error.as_deref().unwrap_or(if self.loading {
                    "正在读取已有记录"
                } else {
                    "当天没有额度快照"
                }),
                Body,
                13.,
                t.muted,
                Center,
            );
        }
        for (i, row) in entries.iter().skip(page * count).take(count).enumerate() {
            let id = text(&row["provider"]);
            let y = title + 26. + height * i as f64;
            let center = y + height / 2.;
            if i > 0 {
                c.line(x + 28., y, end - x - 28.);
            }
            c.mark(rect(x, center - 12., 24., 24.), id, t.accent);
            let scope = text(&row["accountScope"]);
            let title_y = if scope.is_empty() {
                center
            } else {
                center - 7.
            };
            if !scope.is_empty() {
                c.text(
                    rect(x + 31., center + 1., a - x - 34., 15.),
                    scope,
                    Body,
                    11.,
                    t.muted,
                    Left,
                );
            }
            c.text(
                rect(x + 31., title_y - 9., a - x - 39., 18.),
                caption_name(id),
                Name,
                14.,
                t.ink,
                Left,
            );
            let comp = &row["comparison"];
            let amount = rect(a, y, spacing - 9., height);
            let left = rect(b, y, end - b - 17., height);
            // Aligned readings are a pair. Comparison belongs to the day's
            // detail, never between one number and its common baseline.
            reading(c, amount, row, false);
            reading(c, left, row, true);
            c.icon(
                rect(end - 10., center - 5., 10., 10.),
                "chevron.right",
                t.muted,
            );
            let mut tip = format!(
                "{}　当日消耗 {}　剩余 {}",
                label_name(id),
                text(&row["displayConsumed"]),
                text(&row["displayRemaining"])
            );
            if !scope.is_empty() {
                tip.push_str(&format!("\n{scope}，消耗按日累计，剩余只看最后一次采样"));
            }
            if !text(&comp["caption"]).is_empty() {
                tip.push('\n');
                tip.push_str(text(&comp["caption"]));
            }
            if row["lowerBound"] == true {
                tip.push_str("\n首条记录前的消耗未知，显示已观测下限");
            }
            for item in rows(&row["consumptionLines"]).iter().skip(1) {
                tip.push('\n');
                tip.push_str(text(item));
            }
            if let Some(n) = row["consumptionPercent"]
                .as_f64()
                .filter(|_| row["balanceUnit"].is_string())
            {
                tip.push_str(&format!("\n占当日首次余额的 {}%", number(n, 2)));
            }
            if let Ok(s) = chrono::DateTime::parse_from_rfc3339(text(&row["updatedAt"])) {
                tip.push_str(
                    &s.with_timezone(&Local)
                        .format("\n采样时间 %H:%M")
                        .to_string(),
                );
            }
            let button = c.hit(
                rect(x - 4., y + 1., end - x + 8., height - 2.),
                tip.replace('\n', "，"),
                Action::Details(id.into()),
            );
            button.hint = tip + "\n点按查看这项服务的每日读数";
        }
        if paged {
            let yy = r.max_y() - 32.;
            c.tool(
                rect(end - 100., yy, 24., 24.),
                "上一页",
                "chevron.left",
                Action::Page(-1),
                page > 0,
            );
            c.text(
                rect(end - 76., yy, 52., 24.),
                format!("{} / {}", page + 1, entries.len().div_ceil(count)),
                Digit,
                11.,
                t.muted,
                Center,
            );
            c.tool(
                rect(end - 24., yy, 24., 24.),
                "下一页",
                "chevron.right",
                Action::Page(1),
                (page + 1) * count < entries.len(),
            );
        }
    }
}
fn reading(c: &mut Scene, r: Rect, row: &Value, balance: bool) {
    let t = c.theme;
    let (main, unit, summary) = if balance {
        ("remainingNumber", "remainingUnit", "displayRemaining")
    } else {
        ("consumedNumber", "consumedUnit", "displayConsumed")
    };
    let (n, u) = (text(&row[main]), text(&row[unit]));
    if n.is_empty() || (!balance && row["observedZero"] == true) {
        c.text(r, text(&row[summary]), Body, 13., t.muted, Left);
        return;
    }
    let color = if balance { t.ink } else { t.accent };
    let unit = if u == "最低" { "最低值" } else { u };
    let mut size = 15.;
    let mut len = crate::drawing::measure(t.style, Number, size, n)
        .width
        .ceil();
    let unit_w = if unit.is_empty() {
        0.
    } else {
        crate::drawing::measure(t.style, Body, 12., unit)
            .width
            .ceil()
            + 5.
    };
    if len + unit_w > r.w {
        size = (size * (r.w - unit_w) / len).clamp(11., 15.);
        len = crate::drawing::measure(t.style, Number, size, n)
            .width
            .ceil();
    }
    if len + unit_w > r.w + 1. {
        c.text(r, text(&row[summary]), Digit, 12., color, Left);
        return;
    }
    c.text(rect(r.x, r.y, len + 1., r.h), n, Number, size, color, Left);
    if !unit.is_empty() {
        c.text(
            rect(r.x + len + 4., r.y + 0.5, r.w - len - 4., r.h),
            unit,
            Body,
            12.,
            t.muted,
            Left,
        );
    }
}
impl Ledger {
    fn trend(&self, c: &mut Scene, r: Rect, split: f64) {
        c.card(r);
        let t = c.theme;
        let d = self.day();
        let left = rect(r.x + 17., r.y + 12., split - 35., r.h - 24.);
        let right = rect(r.x + split + 20., left.y, r.w - split - 39., left.h);
        c.fill(rect(r.x + split, r.y + 17., 1., r.h - 34.), t.line, 0.);
        let weeks: Vec<_> = (0..7)
            .rev()
            .map(|off| {
                let day = d - Duration::days(off);
                (
                    day,
                    self.at(day)["local"]["tokens"].as_i64().filter(|v| *v > 0),
                )
            })
            .collect();
        let peak = weeks.iter().filter_map(|v| v.1).max().unwrap_or(1);
        let total = weeks
            .iter()
            .fold(0i64, |acc, v| acc.saturating_add(v.1.unwrap_or(0)));
        c.text(
            rect(left.x, left.y, left.w, 19.),
            format!("{} – {}", short(weeks[0].0), short(d)),
            Strong,
            13.,
            t.ink,
            Left,
        );
        c.text(
            rect(left.x + 198., left.y, left.w - 198., 19.),
            if total > 0 {
                token_text(total)
            } else {
                String::new()
            },
            Number,
            14.,
            t.ink,
            Right,
        );
        c.text(
            rect(left.x + 107., left.y, 88., 19.),
            "本机 Token",
            Medium,
            12.,
            t.muted,
            Left,
        );
        let base = left.max_y() - 21.;
        let step = left.w / 7.;
        let lo = range().0;
        for (i, (day, value)) in weeks.iter().enumerate() {
            let x = left.x + i as f64 * step;
            let selected = *day == d;
            let reading = if let Some(n) = value {
                let height = (*n as f64 / peak as f64 * 38.).max(2.);
                let bw = (step * 0.55).min(34.);
                c.fill(
                    rect(x + (step - bw) * 0.5, base - height, bw, height),
                    if selected {
                        t.accent
                    } else {
                        t.surface.mix(t.accent, 0.56)
                    },
                    3.0_f64.min(height / 2.),
                );
                c.text(
                    rect(x, base - height - 17., step, 16.),
                    token_text(*n),
                    Digit,
                    11.,
                    if selected { t.accent } else { t.muted },
                    Center,
                );
                format!("{} 本机 Token", number(*n as f64, 0))
            } else if self.at(*day)["active"] == true {
                "有额度消耗，缺少本机 Token 记录".into()
            } else {
                "无本机 Token 记录".into()
            };
            c.text(
                rect(x, base + 4., step, 17.),
                short(*day),
                if selected { Number } else { Body },
                11.5,
                if selected { t.accent } else { t.muted },
                Center,
            );
            let tip = format!("{}　{}", date_label(*day), reading);
            let b = c.hit(
                rect(x, left.y + 22., step, left.h - 21.),
                tip,
                Action::ShowDay(day.to_string()),
            );
            b.enabled = *day >= lo;
        }
        let local = &self.at(d)["local"];
        let active: Vec<_> = [("codex", "codexTokens"), ("opencode", "openCodeTokens")]
            .iter()
            .filter_map(|(id, k)| local[*k].as_i64().filter(|n| *n > 0).map(|n| (*id, n)))
            .collect();
        let available = !active.is_empty();
        let title_y = if available {
            right.y + 10.
        } else {
            right.y + 12.
        };
        c.text(
            rect(right.x, title_y, right.w - 76., 24.),
            format!("{} 本机 Token", date_label(d)),
            Strong,
            14.,
            t.ink,
            Left,
        );
        if available || local["hasCost"] == true {
            c.button(
                rect(right.max_x() - 59., title_y - 2., 59., 27.),
                "明细",
                Action::Details(String::new()),
                false,
            );
        }
        if !available {
            let msg = if self.loading {
                "正在核对本机记录"
            } else if let Some(err) = &self.error {
                err.as_str()
            } else if self.at(d)["active"] == true {
                "有额度消耗，本机未找到当天的 Token 记录"
            } else {
                "当天没有本机 Token 记录"
            };
            c.caption(rect(right.x, right.y + 45., right.w, 28.), msg);
        }
        let sw = right.w * 0.5;
        for (i, (id, n)) in active.iter().enumerate() {
            let x = right.x + i as f64 * sw;
            let y = right.y + 48.;
            c.mark(rect(x, y + 4., 20., 20.), id, t.accent);
            let len = if *id == "codex" { 46. } else { 70. };
            c.text(
                rect(x + 26., y, len, 27.),
                caption_name(id),
                Medium,
                13.,
                t.ink,
                Left,
            );
            c.text(
                rect(x + 27. + len, y, sw - len - 29., 27.),
                token_text(*n),
                Number,
                15.,
                t.accent,
                Left,
            );
            c.note(
                rect(x, y, sw, 27.),
                format!("{}　{} Token", caption_name(id), number(*n as f64, 0)),
            );
        }
        if self.loading && available {
            c.caption(
                rect(right.x, right.y + 77., right.w, 18.),
                "已显示上次统计，正在核对本机记录",
            );
        } else if let Some(msg) = self.error.as_deref().filter(|_| available) {
            c.caption(rect(right.x, right.y + 77., right.w, 18.), msg);
        } else if !rows(&local["retainedSources"]).is_empty() && available {
            c.caption(
                rect(right.x, right.y + 77., right.w, 18.),
                "包含此前保存在本机的统计",
            );
        }
    }
    fn local_details(&self, t: Theme, d: NaiveDate) -> Scene {
        let local = &self.at(d)["local"];
        let amount = |key: &str| local[key].as_i64().filter(|n| *n >= 0).unwrap_or(0);
        let total = amount("tokens");
        let input = amount("inputTokens");
        let output = amount("outputTokens");
        let cached = amount("cachedTokens");
        let separate_cache = amount("openCodeTokens") > 0;
        let remainder = total.saturating_sub(input).saturating_sub(output);
        let sources = [
            ("codex", amount("codexTokens")),
            ("opencode", amount("openCodeTokens")),
        ];
        let active = sources.iter().filter(|(_, n)| *n > 0).collect::<Vec<_>>();
        let multiple = active.len() > 1;
        let models = rows(&local["models"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("、");
        let mut lines = vec![];
        if total > 0 {
            lines.push(("输入", input));
            if cached > 0 {
                lines.push((
                    if separate_cache {
                        "缓存读取"
                    } else {
                        "其中缓存"
                    },
                    cached,
                ))
            }
            lines.push(("输出", output));
            if remainder > 0 {
                lines.push(("未分类", remainder))
            }
        }
        let show_cost = local["hasCost"] == true;
        let height = 181.
            + 27. * lines.len() as f64
            + if multiple { 33. } else { 0. }
            + 25. * (u8::from(!models.is_empty()) + u8::from(show_cost)) as f64;
        let mut c = Scene::new(470., height, t);
        let heading = if let [source] = active.as_slice() {
            format!("{} · {} 本机用量", date_label(d), caption_name(source.0))
        } else {
            format!("{} · 本机用量", date_label(d))
        };
        c.text(rect(25., 12., 420., 40.), heading, Title, 19., t.ink, Left);
        c.card(rect(16., 63., 438., height - 81.));
        c.text(
            rect(35., 76., 397., 32.),
            if total > 0 {
                format!("{} Token", number(total as f64, 0))
            } else {
                "无本机 Token 记录".into()
            },
            Number,
            19.,
            t.accent,
            Left,
        );
        let mut y = 110.;
        if multiple {
            for (i, (id, n)) in active.iter().enumerate() {
                let r = rect(36. + 201. * i as f64, y, 196., 26.);
                c.mark(rect(r.x, y + 5., 16., 16.), id, t.accent);
                c.label(
                    rect(r.x + 22., y, 172., 26.),
                    format!("{}   {}", caption_name(id), token_text(*n)),
                );
                c.note(
                    r,
                    format!("{}　{} Token", caption_name(id), number(*n as f64, 0)),
                );
            }
            y += 33.;
        }
        c.line(36., y + 2., 397.);
        y += 8.;
        for (name, value) in lines {
            let muted = matches!(name, "其中缓存" | "缓存读取");
            let ink = if muted { t.muted } else { t.ink };
            let label = rect(if name == "其中缓存" { 50. } else { 36. }, y, 153., 26.);
            c.text(label, name, Body, 13., ink, Left);
            if name == "未分类" {
                c.note(
                    label,
                    "记录总量减去输入和输出。来源没有进一步说明这部分用量。",
                );
            }
            c.text(
                rect(189., y, 244., 26.),
                number(value as f64, 0),
                Digit,
                13.,
                ink,
                Right,
            );
            y += 27.;
        }
        if show_cost {
            c.caption(
                rect(36., y, 396., 23.),
                format!(
                    "OpenCode 估算费用  US$ {}",
                    number(local["costUSD"].as_f64().unwrap_or(0.), 4)
                ),
            );
            y += 25.;
        }
        if !models.is_empty() {
            let r = rect(36., y, 397., 23.);
            c.caption(r, format!("日志中的模型  {models}"));
            c.note(r, models);
            y += 25.;
        }
        let foot = if (!separate_cache && cached > input) || remainder < 0 {
            "来源报告的分项与总量口径不同，以记录总量为准。"
        } else if cached > 0 && separate_cache {
            "缓存读取按各来源单列，不再加进总量。"
        } else if remainder > 0 {
            "未分类是记录总量减去输入和输出后的差额。"
        } else if cached > 0 {
            "缓存已计入输入。仅统计这台 Mac 上有记录的用量。"
        } else {
            "仅统计这台 Mac 上有记录的用量。"
        };
        c.caption(rect(36., y + 4., 398., 24.), foot);
        c
    }
    pub fn details(&self, t: Theme) -> Scene {
        let d = self.day();
        if self.detail.is_empty() {
            return self.local_details(t, d);
        }
        let mut c = Scene::new(470., 390., t);
        c.card(rect(16., 63., 438., 309.));
        let id = &self.detail;
        c.mark(rect(25., 20., 23., 23.), id, t.accent);
        c.text(
            rect(56., 12., 363., 40.),
            format!(
                "{} · {} – {}",
                caption_name(id),
                short(d - Duration::days(6)),
                short(d)
            ),
            Title,
            18.,
            t.ink,
            Left,
        );
        for (i, title) in ["日期", "消耗", "当日最后剩余"].iter().enumerate() {
            c.caption(rect([36., 137., 284.][i], 77., 149., 23.), *title);
        }
        c.line(36., 105., 395.);
        let mut combined = false;
        for i in 0..7 {
            let day = d - Duration::days(i);
            let y = 111. + i as f64 * 32.;
            let row = rows(&self.at(day)["entries"])
                .iter()
                .find(|v| v["provider"] == id.as_str());
            c.text(
                rect(36., y, 95., 27.),
                short(day),
                Digit,
                13.,
                if i == 0 { t.accent } else { t.muted },
                Left,
            );
            if let Some(e) = row {
                let scope = text(&e["accountScope"]);
                if !scope.is_empty() {
                    combined = true;
                    c.text(
                        rect(84., y, 50., 27.),
                        scope.split(' ').next().unwrap_or_default(),
                        Body,
                        11.,
                        t.muted,
                        Left,
                    );
                }
                reading(&mut c, rect(137., y, 141., 27.), e, false);
                reading(&mut c, rect(284., y, 145., 27.), e, true);
                let hint = rows(&e["consumptionLines"])
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" · ");
                c.note(
                    rect(36., y, 395., 27.),
                    if e["lowerBound"] == true {
                        format!("{}，仅含已观测的下限", hint)
                    } else {
                        hint
                    },
                );
            } else {
                c.caption(
                    rect(137., y, 270., 27.),
                    if day < range().0 {
                        "超出本机保留范围"
                    } else {
                        "无记录"
                    },
                );
            }
        }
        let comparison = rows(&self.at(self.day())["entries"])
            .iter()
            .find(|e| e["provider"] == id.as_str())
            .map(|e| text(&e["comparison"]["caption"]))
            .unwrap_or_default();
        if combined {
            c.caption(
                rect(36., 338., 395., 22.),
                "当日合计消耗可超过 100%，剩余只看最后一次采样。",
            );
        } else if !comparison.is_empty() {
            c.text(
                rect(36., 338., 395., 22.),
                format!("{}　{}", date_label(self.day()), comparison),
                Medium,
                12.,
                t.accent,
                Left,
            );
        } else {
            c.caption(
                rect(36., 338., 395., 22.),
                "跨日充值、重置和切换账户都会影响余额。",
            );
        }
        c
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_day_announces_its_relation_and_preserves_navigation() {
        let today = range().1;
        let mut book = Ledger::default();
        let has = |s: &Scene, text: &str| {
            s.paint
                .iter()
                .any(|p| matches!(p,Paint::Text(_,v,..) if v==text))
        };
        for (ago, label) in [(0, "今天"), (1, "昨天"), (2, "前天"), (3, "")] {
            let day = today - Duration::days(ago);
            book.choose(&Action::ShowDay(day.to_string()));
            for (w, h) in [MIN, SIZE, (1160., 812.)] {
                for style in Style::ALL {
                    for dark in [false, true] {
                        let s = book.scene(Theme::new(style, dark), w, h);
                        let target =
                            |a: &Action| s.targets.iter().find(|b| b.action == *a).unwrap();
                        let cell = target(&Action::ShowDay(day.to_string()));
                        assert!(cell.label.contains("已选"));
                        if !label.is_empty() {
                            assert!(cell.label.contains(label), "missing relative day {label}");
                            assert!(has(&s, label));
                        }
                        assert!(has(&s, &date_label(day)));
                        assert!(has(&s, "前一天") && has(&s, "后一天"));
                        assert_eq!(target(&Action::ShiftDay(1)).enabled, ago != 0);
                        assert_eq!(
                            s.targets
                                .iter()
                                .any(|b| b.action == Action::Today && b.enabled),
                            ago != 0
                        );
                        assert_eq!(has(&s, "回到今天"), ago != 0);
                        assert!(s.paint.iter().any(|p|matches!(p,Paint::Frame(r,_,_,width) if *r==cell.rect && *width>=2.5)));
                    }
                }
            }
        }
    }

    #[test]
    fn multiple_accounts_show_both_scopes_in_place_and_in_daily_details() {
        let mut book = Ledger {
            detail: "codex".into(),
            ..Default::default()
        };
        let d = book.day().to_string();
        book.days[&d] = serde_json::json!({"entries":[{"provider":"codex","accountScope":"多账户 · 本周",
          "consumedNumber":"70%","consumedUnit":"","displayConsumed":"70%",
          "remainingNumber":"75%","displayRemaining":"75%"}]});
        for style in Style::ALL {
            for (w, h) in [MIN, SIZE] {
                let t = Theme::new(style, false);
                let s = book.scene(t, w, h);
                assert!(s
                    .paint
                    .iter()
                    .any(|p| matches!(p,Paint::Text(_,s,..) if s=="多账户 · 本周")));
                assert!(s
                    .paint
                    .iter()
                    .any(|p| matches!(p,Paint::Text(_,s,..) if s=="末次剩余")));
                assert!(s
                    .targets
                    .iter()
                    .any(|p| p.hint.contains("多账户") && p.hint.contains("最后")));
                assert!(s
                    .paint
                    .iter()
                    .any(|p| matches!(p,Paint::Text(_,v,..) if v=="70%")));
                let det = book.details(t);
                assert!(det
                    .paint
                    .iter()
                    .any(|p| matches!(p,Paint::Text(_,v,..) if v=="70%")));
                assert!(det.paint.iter().any(
                    |p| matches!(p,Paint::Text(_,s,..) if s.contains("合计") && s.contains("最后"))
                ));
            }
        }
    }
    #[test]
    fn opencode_cache_is_not_a_subset_of_input() {
        let mut book = Ledger::default();
        book.days[range().1.to_string()]["local"] = serde_json::json!({"tokens":25,"openCodeTokens":25,"inputTokens":20,"outputTokens":5,"cachedTokens":120});
        let s = book.details(Theme::new(Style::Forest, false));
        assert!(s
            .paint
            .iter()
            .any(|p| matches!(p,Paint::Text(_,s,..) if s=="缓存读取")));
        assert!(!s.paint.iter().any(
            |p| matches!(p,Paint::Text(_,s,..) if s.contains("其中缓存")||s.contains("口径不同"))
        ));
    }
    #[test]
    fn breakdown_is_compact_and_reconciles_totals_without_counting_cache_twice() {
        let d = range().1;
        let mut book = Ledger::default();
        book.days[d.to_string()]["local"] = serde_json::json!({"tokens":1205,"codexTokens":1205,"inputTokens":900,"outputTokens":300,"cachedTokens":500});
        for style in Style::ALL {
            let t = Theme::new(style, false);
            let s = book.details(t);
            assert!(s.height < 355.);
            let has = |v: &str| {
                s.paint
                    .iter()
                    .any(|p| matches!(p,Paint::Text(_,s,..) if s==v))
            };
            assert!(has("未分类") && has("5") && has("900") && has("300") && has("500"));
            assert!(!has("OpenCode"));
        }
        book.days[d.to_string()]["local"]["tokens"] = serde_json::json!(1195);
        let s = book.details(Theme::new(Style::Forest, false));
        assert!(!s
            .paint
            .iter()
            .any(|p| matches!(p,Paint::Text(_,s,..) if s=="未分类"||s=="-5")));
    }
    #[test]
    fn calendar_draws_one_five_step_key_and_no_date_tooltips() {
        let mut book = Ledger::default();
        let today = book.day();
        for n in 0..=5 {
            let key = (today - Duration::days(n)).to_string();
            book.days[&key] = serde_json::json!({
                "intensity": n, "remainingOnly": n == 0,
                "local":{"tokens":n * 100},
            });
        }
        for (w, h) in [MIN, SIZE] {
            for style in Style::ALL {
                for dark in [false, true] {
                    let t = Theme::new(style, dark);
                    let s = book.scene(t, w, h);
                    let dates: Vec<_> = s
                        .targets
                        .iter()
                        .filter(|b| matches!(b.action, Action::ShowDay(_)))
                        .collect();
                    assert!(dates.len() >= 28 + 7);
                    assert!(s
                        .targets
                        .iter()
                        .filter(|b| matches!(
                            b.action,
                            Action::ShiftMonth(_) | Action::ShiftDay(_) | Action::Today
                        ))
                        .all(|b| b.hint.is_empty()));
                    assert!(dates
                        .iter()
                        .all(|b| b.hint.is_empty() && !b.label.is_empty()));
                    assert!(!s.targets.iter().any(|b| b.label == "消耗分级说明"));
                    assert!(!s.paint.iter().any(|p| matches!(p,
                        Paint::Text(_,v,..) if v == "无比例" || v == "0%")));
                    let legend = s
                        .paint
                        .iter()
                        .filter_map(|p| match p {
                            Paint::Box(r, color, _) if r.w == 16. && r.h == 14. => Some(*color),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(legend, t.heat);
                    for n in 0..=5 {
                        let key = (today - Duration::days(n)).to_string();
                        let Some(cell) = dates.iter().find(|b| b.label.starts_with(&key)) else {
                            continue;
                        };
                        let fill = s
                            .paint
                            .iter()
                            .filter_map(|p| match p {
                                Paint::Box(r, color, _) if cell.rect.encloses(*r) => Some(*color),
                                _ => None,
                            })
                            .collect::<Vec<_>>();
                        if n == 0 {
                            assert!(fill.is_empty());
                        } else {
                            assert_eq!(fill, [t.heat[n as usize - 1]]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn resizing_a_three_page_day_goes_back_from_the_visible_page() {
        let mut book = Ledger {
            page: 2,
            ..Default::default()
        };
        let day = book.day().to_string();
        book.days[&day]["entries"] = serde_json::json!((0..9)
            .map(|i| serde_json::json!({"provider":format!("sample-{i}")}))
            .collect::<Vec<_>>());
        let t = Theme::new(Style::Forest, false);
        let small = book.scene(t, MIN.0, MIN.1);
        assert_eq!(small.page_after(-1), Some(1));
        let large = book.scene(t, SIZE.0, SIZE.1);
        assert!(large
            .paint
            .iter()
            .any(|p| matches!(p,Paint::Text(_,n,..) if n=="2 / 2")));
        assert_eq!(large.page_after(1), None);
        assert_eq!(large.page_after(-1), Some(0));
        book.page = large.page_after(-1).unwrap();
        let first = book.scene(t, SIZE.0, SIZE.1);
        assert_eq!(first.page_after(-1), None);
        assert_eq!(first.page_after(1), Some(1));
    }

    #[test]
    fn month_round_trip_keeps_the_selected_date() {
        let (lo, today) = range();
        for offset in 0..today.day() {
            let original = today - Duration::days(i64::from(offset));
            let mut book = Ledger::default();
            book.choose(&Action::ShowDay(original.to_string()));
            assert!(book.choose(&Action::ShiftMonth(-1)));
            assert_eq!(
                book.day(),
                original
                    .checked_sub_months(chrono::Months::new(1))
                    .unwrap()
                    .max(lo)
            );
            assert!(book.choose(&Action::ShiftMonth(1)));
            assert_eq!(book.day(), original);
        }
    }

    #[test]
    fn navigation_uses_calendar_days() {
        let mut l = Ledger::default();
        let (lo, hi) = range();
        assert_eq!(l.day(), hi);
        l.choose(&Action::ShiftDay(-80));
        assert_eq!(l.day(), lo);
        assert!(!l.choose(&Action::ShowDay("2026-02-30".into())));
        l.choose(&Action::ShiftMonth(1));
        assert!(l.day() > lo);
        l.choose(&Action::Today);
        assert_eq!(l.day(), hi);
    }
}
