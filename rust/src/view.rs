//! A point-based layout shared by window drawing, native hit targets and regression tests.
//! The tree holds no config, credentials, AppKit objects or timers.
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum Pane {
    Quota,
    History,
    Settings,
    Accounts,
    Details,
    About,
}
impl Pane {
    pub fn title(self) -> &'static str {
        match self {
            Self::Quota => "额度概览",
            Self::History => "用量历史",
            Self::Settings => "Agent 额度设置",
            Self::Accounts => "账户管理",
            Self::Details => "用量明细",
            Self::About => "运行诊断",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect {
        x,
        y,
        w: w.max(0.),
        h: h.max(0.),
    }
}
impl Rect {
    pub fn encloses(self, r: Rect) -> bool {
        self.x <= r.x && self.y <= r.y && self.max_x() >= r.max_x() && self.max_y() >= r.max_y()
    }
    pub fn max_x(self) -> f64 {
        self.x + self.w
    }
    pub fn max_y(self) -> f64 {
        self.y + self.h
    }
    pub fn mid_x(self) -> f64 {
        self.x + self.w / 2.
    }
    pub fn mid_y(self) -> f64 {
        self.y + self.h / 2.
    }
    pub fn inset(self, dx: f64, dy: f64) -> Self {
        rect(self.x + dx, self.y + dy, self.w - 2. * dx, self.h - 2. * dy)
    }
    pub fn with_x(self, x: f64) -> Self {
        rect(x, self.y, self.max_x() - x, self.h)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(pub u32);
impl Color {
    pub fn mix(self, other: Self, t: f64) -> Self {
        let channel = |s: u32| {
            let a = (self.0 >> s) & 255;
            let b = (other.0 >> s) & 255;
            ((a as f64) * (1. - t) + (b as f64) * t).round() as u32
        };
        Self(channel(16) << 16 | channel(8) << 8 | channel(0))
    }
    pub fn hex(s: &str) -> Option<Self> {
        let s = s.trim().strip_prefix('#').unwrap_or(s.trim());
        (s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .then(|| u32::from_str_radix(s, 16).ok())
            .flatten()
            .map(Self)
    }
    pub fn contrast(self) -> Self {
        let f = |v: u32| {
            let x = (v & 255) as f64 / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        if f(self.0 >> 16) * 0.2126 + f(self.0 >> 8) * 0.7152 + f(self.0) * 0.0722 > 0.21 {
            Self(0x101c1b)
        } else {
            Self(0xffffff)
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum Style {
    #[default]
    Forest,
    Ink,
    Glass,
    Clay,
}
impl Style {
    pub const ALL: [Self; 4] = [Self::Forest, Self::Ink, Self::Glass, Self::Clay];
    pub fn key(self) -> &'static str {
        match self {
            Self::Forest => "original",
            Self::Ink => "ink",
            Self::Glass => "glass",
            Self::Clay => "claude",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Forest => "墨绿",
            Self::Ink => "水墨账簿",
            Self::Glass => "靛蓝双环",
            Self::Clay => "赤陶",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub style: Style,
    pub dark: bool,
    pub paper: Color,
    pub surface: Color,
    pub ink: Color,
    pub muted: Color,
    pub line: Color,
    pub accent: Color,
    pub wash: Color,
    pub healthy: Color,
    pub amber: Color,
    pub red: Color,
    pub heat: [Color; 5],
    pub radius: f64,
    pub warning: f64,
    pub danger: f64,
}
impl Theme {
    pub fn from_config(cfg: &Value, system_dark: bool) -> Self {
        let style = Style::ALL
            .into_iter()
            .find(|s| cfg["designTheme"] == s.key())
            .unwrap_or_default();
        let dark = match cfg["appearance"].as_str() {
            Some("dark") => true,
            Some("light") => false,
            _ => system_dark,
        };
        let mut target = Self::new(style, dark);
        let settings = &cfg["style"];
        target.warning = settings["warningPercent"]
            .as_f64()
            .unwrap_or(45.)
            .clamp(2., 99.);
        target.danger = settings["dangerPercent"]
            .as_f64()
            .unwrap_or(20.)
            .clamp(1., target.warning - 1.);
        for (key, slot) in [
            ("healthyColor", &mut target.healthy),
            ("warningColor", &mut target.amber),
            ("dangerColor", &mut target.red),
        ] {
            let Some(color) = settings[key].as_str().and_then(Color::hex) else {
                continue;
            };
            if settings["customColors"][key] == true
                || !matches!(
                    color.0,
                    0x14b8a6 | 0x0b6b5e | 0x2dd4bf | 0xf59e0b | 0xdc2626
                )
            {
                *slot = color;
            }
        }
        target
    }
    pub fn new(style: Style, dark: bool) -> Self {
        let colors = match (style, dark) {
            (Style::Forest, false) => [
                0xf8fbfa, 0xffffff, 0x152f2c, 0x516a65, 0xdde9e5, 0x086b5d, 0xdff1ed, 0xa74a08,
                0xb82f37, 0xf0f0e9, 0xcce7e2, 0x87bdb4,
            ],
            (Style::Forest, true) => [
                0x0e2420, 0x192f2a, 0xeff8ef, 0xafc6b9, 0x304c43, 0x9ad9b1, 0x274c42, 0xf5b544,
                0xff8787, 0x28332f, 0x244a43, 0x347562,
            ],
            (Style::Ink, false) => [
                0xf8f7f0, 0xfffef7, 0x1d3632, 0x50655b, 0xd6ded4, 0x20634f, 0xe6ede1, 0xa34c0d,
                0xa2372f, 0xeeeee7, 0xcdded0, 0x87b7a6,
            ],
            (Style::Ink, true) => [
                0x13232a, 0x21363f, 0xf1ebd9, 0xb1c7c5, 0x38535a, 0xaad5cb, 0x2c4d50, 0xf6be76,
                0xff8f7b, 0x303d42, 0x325351, 0x497772,
            ],
            (Style::Glass, false) => [
                0xf4f6fa, 0xffffff, 0x1a2240, 0x566078, 0xdfe3ef, 0x454fc2, 0xe8edff, 0x995300,
                0xba2548, 0xecf0f5, 0xd1e6fc, 0x9fc3ec,
            ],
            (Style::Glass, true) => [
                0x18191d, 0x24252a, 0xf5f5f7, 0xb7bac4, 0x38393f, 0xadaeff, 0x303953, 0xf7bd69,
                0xff8da0, 0x2c343f, 0x304867, 0x446183,
            ],
            (Style::Clay, false) => [
                0xf9f8f4, 0xfffefa, 0x27231e, 0x70675f, 0xe2ddd4, 0x9b4932, 0xf6e6dc, 0x8e5d12,
                0x9d2935, 0xefede5, 0xf5d9c8, 0xe9ae90,
            ],
            (Style::Clay, true) => [
                0x201e1b, 0x302c27, 0xfaf6ec, 0xc5bbae, 0x423e38, 0xe9a185, 0x4b332b, 0xebc278,
                0xf09091, 0x302f2b, 0x563e32, 0x785741,
            ],
        };
        let [paper, surface, ink, muted, line, accent, wash, amber, red, idle, light, medium] =
            colors.map(Color);
        let radius = match style {
            Style::Forest => 10.,
            Style::Ink => 6.,
            Style::Glass => 13.,
            Style::Clay => 9.,
        };
        Self {
            style,
            dark,
            paper,
            surface,
            ink,
            muted,
            line,
            accent,
            wash,
            healthy: accent,
            amber,
            red,
            heat: [surface, idle, light, medium, accent],
            radius,
            warning: 45.,
            danger: 20.,
        }
    }
    pub fn percent(self, left: f64) -> Color {
        if left <= self.danger {
            self.red
        } else if left <= self.warning {
            self.amber
        } else {
            self.healthy
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Face {
    Body,
    Medium,
    Strong,
    Number,
    Digit,
    Title,
    Name,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    Box(Rect, Color, f64),
    Frame(Rect, Color, f64, f64),
    Text(Rect, String, Face, f64, Color, Align),
    AppIcon(Rect),
    Icon(Rect, String, Color),
    Mark(Rect, String, Color),
    Ring(Rect, Color, f64, f64),
    Path(Vec<(f64, f64)>, Color, f64),
    Hatch(Rect, Color),
    Polygon(Vec<(f64, f64)>, Color),
    Glass(Rect, f64, Color),
}
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Show(Pane),
    Close,
    Escape,
    Quit,
    Refresh(Option<String>),
    Appearance,
    Checkin,
    Info,
    Details(String),
    ShowDay(String),
    ShiftDay(i32),
    ShiftMonth(i32),
    Today,
    Page(i32),
    Expand(String),
    Settings(usize),
    Toggle(String),
    Set(String, Value),
    Patch(Value),
    Choice(String, Vec<(String, Value)>),
    Color(String),
    LoginItem,
    Notify,
    TestNotification,
    Open(String),
    Reveal(String),
    Account(String),
    Add,
    Edit(String),
    Activate(String),
    Remove(String),
    SaveAccount,
    CancelAccount,
    TestConn,
    Diagnostics,
    Reorder(String, i32),
    AccountOp(String),
    ImportAgent,
    CopyAgentTemplate,
    None,
}
impl Action {
    pub fn set(key: &str, v: impl Into<Value>) -> Self {
        Self::Set(key.to_owned(), v.into())
    }
    pub fn single(name: &str) -> Self {
        Self::Refresh(Some(name.into()))
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Native {
    Button,
    Toggle(bool),
    Move,
    Edit {
        key: String,
        text: String,
        placeholder: String,
        secret: bool,
        numeric: bool,
    },
    Slider {
        key: String,
        value: f64,
        min: f64,
        max: f64,
        step: f64,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub rect: Rect,
    pub label: String,
    pub hint: String,
    pub action: Action,
    pub kind: Native,
    pub enabled: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub width: f64,
    pub height: f64,
    pub theme: Theme,
    pub page: usize,
    pub paint: Vec<Paint>,
    pub targets: Vec<Target>,
    pub notes: Vec<(Rect, String)>,
}
impl Scene {
    pub fn new(width: f64, height: f64, theme: Theme) -> Self {
        Self {
            width,
            height,
            theme,
            page: 0,
            paint: vec![],
            targets: vec![],
            notes: vec![],
        }
    }
    pub fn page_after(&self, delta: i32) -> Option<usize> {
        self.targets
            .iter()
            .any(|t| t.enabled && t.action == Action::Page(delta))
            .then(|| self.page.saturating_add_signed(delta as isize))
    }
    pub fn fill(&mut self, r: Rect, c: Color, rad: f64) {
        self.paint.push(Paint::Box(r, c, rad));
    }
    pub fn outline(&mut self, r: Rect, c: Color, rad: f64, stroke: f64) {
        self.paint.push(Paint::Frame(r, c, rad, stroke));
    }
    pub fn text(
        &mut self,
        r: Rect,
        s: impl Into<String>,
        face: Face,
        size: f64,
        color: Color,
        align: Align,
    ) {
        self.paint
            .push(Paint::Text(r, s.into(), face, size, color, align));
    }
    pub fn icon(&mut self, r: Rect, s: &str, color: Color) {
        self.paint.push(Paint::Icon(r, s.into(), color));
    }
    pub fn mark(&mut self, r: Rect, id: &str, color: Color) {
        self.paint.push(Paint::Mark(r, id.into(), color));
    }
    pub fn line(&mut self, x: f64, y: f64, w: f64) {
        self.fill(rect(x, y, w, 0.7), self.theme.line, 0.)
    }
    pub fn card(&mut self, r: Rect) {
        let t = self.theme;
        self.fill(r, t.surface, t.radius);
        self.outline(r, t.line, t.radius, 0.75)
    }
    pub fn hit(&mut self, r: Rect, label: impl Into<String>, action: Action) -> &mut Target {
        self.targets.push(Target {
            rect: r,
            label: label.into(),
            hint: String::new(),
            action,
            kind: Native::Button,
            enabled: true,
        });
        self.targets.last_mut().unwrap()
    }
    /// The painted switch follows the native motion layer; the caller owns the hit area.
    pub fn toggle(&mut self, hit: Rect, label: &str, on: bool, action: Action) {
        let t = self.theme;
        let track = rect(hit.mid_x() - 19., hit.mid_y() - 11., 38., 22.);
        let thumb = rect(track.x + if on { 18. } else { 2. }, track.y + 2., 18., 18.);
        let (fill, edge, knob) = if on {
            (t.accent, t.accent, t.accent.contrast())
        } else {
            (
                t.line.mix(t.muted, 0.18),
                t.muted,
                if t.dark { t.ink } else { t.surface },
            )
        };
        self.fill(track, fill, 11.);
        self.outline(track, edge, 11., 1.);
        self.fill(thumb, knob, 9.);
        if !on {
            self.outline(thumb, edge, 9., 1.);
        }
        self.hit(hit, label, action).kind = Native::Toggle(on);
    }
    pub fn button(&mut self, r: Rect, text: &str, action: Action, primary: bool) {
        let t = self.theme;
        self.fill(r, if primary { t.accent } else { t.wash }, 7.);
        self.text(
            r.inset(4., 0.),
            text,
            Face::Medium,
            13.,
            if primary {
                t.accent.contrast()
            } else {
                t.accent
            },
            Align::Center,
        );
        self.hit(r, text, action);
    }
    pub fn tool(&mut self, r: Rect, name: &str, symbol: &str, action: Action, enabled: bool) {
        let t = self.theme;
        self.icon(
            rect(r.mid_x() - 8., r.mid_y() - 8., 16., 16.),
            symbol,
            if enabled {
                t.accent
            } else {
                t.muted.mix(t.surface, 0.6)
            },
        );
        let b = self.hit(r, name, action);
        b.enabled = enabled;
        b.hint = name.into();
    }
    pub fn note(&mut self, r: Rect, s: impl Into<String>) {
        self.notes.push((r, s.into()))
    }
    pub fn label(&mut self, r: Rect, s: impl Into<String>) {
        self.text(r, s, Face::Body, 13., self.theme.ink, Align::Left)
    }
    pub fn caption(&mut self, r: Rect, s: impl Into<String>) {
        self.text(r, s, Face::Body, 12., self.theme.muted, Align::Left)
    }
    pub fn label_right(&mut self, r: Rect, s: impl Into<String>) {
        self.text(r, s, Face::Body, 13., self.theme.muted, Align::Right)
    }
}
pub fn number(n: f64, precision: usize) -> String {
    if !n.is_finite() {
        return "—".into();
    }
    let v = format!("{:.*}", precision, n.abs());
    let (left, right) = v.split_once('.').unwrap_or((&v, ""));
    let mut fmt = if n < 0. && n.abs() >= 0.5 * 10_f64.powi(-(precision as i32)) {
        "−".to_owned()
    } else {
        String::new()
    };
    for (i, c) in left.chars().enumerate() {
        if i > 0 && (left.len() - i) % 3 == 0 {
            fmt.push(',')
        }
        fmt.push(c);
    }
    let frac = right.trim_end_matches('0');
    if !frac.is_empty() {
        fmt.push('.');
        fmt.push_str(frac)
    }
    fmt
}
/// Service identifiers stay unchanged in snapshots and history. Only map
/// documented tier names in the service whose vocabulary they belong to.
pub fn plan_label<'a>(service: &str, raw: &'a str) -> &'a str {
    let plan = raw.trim();
    if plan.eq_ignore_ascii_case("unknown") {
        return "";
    }
    match (service, plan.to_ascii_lowercase().as_str()) {
        ("codex", "prolite") => "Pro 100",
        ("codex", "pro") => "Pro 200",
        ("codex", "promax") => "Pro 500",
        ("codex", "team" | "self_serve_business_usage_based") => "Business",
        ("codex", "self_serve_business_prolite") => "Business Premium",
        ("codex", "business" | "ent26" | "enterprise" | "enterprise_cbp_usage_based") => {
            "Enterprise"
        }
        ("codex", "enterprise_cbp_automation") => "Enterprise (Automation)",
        ("codex", "edu") => "Edu",
        ("codex", "edu_plus") => "Edu Plus",
        ("codex", "edu_pro") => "Edu Pro",
        (_, "pro") => "Pro",
        (_, "plus") => "Plus",
        (_, "free") => "免费",
        (_, "go") => "Go",
        _ => plan,
    }
}
pub fn caption_name(id: &str) -> &str {
    match id {
        "codex" => "Codex",
        "deepseek" => "DeepSeek",
        "claude" => "Claude",
        "workbuddy" => "WorkBuddy",
        "opencode" => "OpenCode",
        "trae" => "Trae",
        "doubao" => "豆包",
        _ => id,
    }
}
pub fn options(key: &str, choices: &[(&str, &str)]) -> Action {
    Action::Choice(
        key.into(),
        choices
            .iter()
            .map(|(s, v)| (s.to_string(), json!(v)))
            .collect(),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn service_specific_plan_names() {
        for (raw, label) in [
            ("prolite", "Pro 100"),
            ("pro", "Pro 200"),
            ("promax", "Pro 500"),
            ("team", "Business"),
            ("UNKNOWN", ""),
            ("Research", "Research"),
        ] {
            assert_eq!(plan_label("codex", raw), label);
        }
        assert_eq!(plan_label("claude", "pro"), "Pro");
        assert_eq!(plan_label("trae", "prolite"), "prolite");
    }
    #[test]
    fn numbers() {
        assert_eq!(number(3389., 2), "3,389");
        assert_eq!(number(21.05000000002, 2), "21.05");
        assert_eq!(number(-0., 2), "0");
        assert_eq!(number(f64::NAN, 2), "—");
    }
    #[test]
    fn invalid_colors() {
        for s in ["#abc", "#12gg35", "+11223", "--", "＃ffffff"] {
            assert!(Color::hex(s).is_none())
        }
    }
}
