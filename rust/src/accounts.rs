//! Account editor. The native controls own typed text until an explicit action.
//! No stored credential is passed to the scene, even in a secure text field.
use crate::view::*;
use serde_json::{json, Value};
use std::path::Path;

#[path = "accounts/layout.rs"]
mod layout;
#[cfg(test)]
#[path = "accounts/tests.rs"]
mod tests;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn present(v: &Value) -> bool {
    !text(v).trim().is_empty()
}
/// Accept network and cached errors only as classification input. They can
/// contain an account name, proxy URL or a filesystem path.
fn connection_failure(id: &str, raw: &str) -> Option<&'static str> {
    match id {
        "codex" if raw.contains("无法读取 Codex 登录状态") => Some("请检查登录文件"),
        "codex" if raw.contains("请使用 ChatGPT 账户登录") => Some("请重新登录 Codex"),
        "opencode" if raw.contains("工作区 ID") => Some("请指定工作区 ID"),
        _ if raw.contains("未返回额度") || raw.contains("未返回余额") => {
            Some("未返回额度")
        }
        _ => match aqb_services::safe_failure(id, raw) {
            "暂时无法读取" => None,
            cause => Some(cause),
        },
    }
}
// A cold-start snapshot can contain any state, including a failed first
// connection. Only successful rows with a measurement are previous readings.
pub(crate) enum Connection {
    Live,
    Cached(Option<&'static str>),
    Other(&'static str),
}
pub(crate) fn connection_state(row: &Value) -> Connection {
    match text(&row["status"]) {
        "error" => Connection::Other(
            connection_failure(text(&row["id"]), text(&row["error"])).unwrap_or("连接失败"),
        ),
        "unconfigured" => Connection::Other("待配置"),
        "disabled" => Connection::Other("已停用"),
        "offline" => Connection::Other("网络不可用"),
        "ok" | "warn" if list(&row["metrics"]).is_empty() => Connection::Other("未返回额度"),
        "ok" | "warn" if row["cached"] == true => {
            Connection::Cached(aqb_services::cached_failure(row))
        }
        "ok" | "warn" => Connection::Live,
        _ => Connection::Other(""),
    }
}
fn account(cfg: &Value, id: &str, key: &str) -> Option<Value> {
    let rows = aqb_services::accounts(cfg, id);
    list(&rows).iter().find(|a| a["id"] == key).cloned()
}
// Old configurations may have no display name. The service layer then
// supplies its internal identifier; never use that as a visible alias.
fn alias(row: &Value) -> &str {
    let name = text(&row["label"]).trim();
    if name.is_empty()
        || name == row["id"]
        || name == row["account"]
        || name.starts_with('/')
        || name.starts_with("~/")
        || row["credentials"].as_object().is_some_and(|fields| {
            fields.iter().any(|(key, v)| {
                !matches!(key.as_str(), "mode" | "edition")
                    && v.as_str().is_some_and(|s| s.trim() == name)
            })
        })
    {
        ""
    } else {
        name
    }
}
fn revision(cfg: &Value, id: &str, key: Option<&str>) -> Value {
    let p = &cfg["providers"][id];
    let row = key.and_then(|k| account(cfg, id, k)).unwrap_or_default();
    json!([
        p["selectionRevision"],
        p["quotaRevision"],
        p["activeAccount"],
        row["updatedAt"]
    ])
}
fn choices(id: &str) -> &'static [(&'static str, &'static str)] {
    match id {
        "codex" => &[
            ("local", "本机登录"),
            ("authPath", "登录文件"),
            ("codexHome", "指定目录"),
            ("manual", "令牌"),
        ],
        "opencode" => &[("go", "Go 订阅"), ("zen", "Zen 工作区")],
        "trae" => &[
            ("cn", "国内版"),
            ("sg", "国际版"),
            ("solo", "SOLO 国内"),
            ("solo-sg", "SOLO 国际"),
        ],
        "workbuddy" => &[("token", "访问令牌"), ("cookie", "Cookie")],
        _ => &[],
    }
}
fn source(id: &str, v: &Value) -> &'static str {
    match id {
        "codex" if present(&v["token"]) => "manual",
        "codex" if present(&v["authPath"]) => "authPath",
        "codex" if present(&v["codexHome"]) => "codexHome",
        "codex" => "local",
        "opencode" if v["mode"] == "zen" || (!present(&v["apiKey"]) && present(&v["cookie"])) => {
            "zen"
        }
        "opencode" => "go",
        "trae" => choices(id)
            .iter()
            .find(|(key, _)| v["edition"] == *key)
            .map(|p| p.0)
            .unwrap_or("cn"),
        "workbuddy" if !present(&v["token"]) && present(&v["cookie"]) => "cookie",
        "workbuddy" => "token",
        "doubao" => "cookie",
        _ => "",
    }
}

struct Field {
    key: &'static str,
    label: &'static str,
    placeholder: &'static str,
    required: bool,
}
const fn field(
    key: &'static str,
    label: &'static str,
    placeholder: &'static str,
    required: bool,
) -> Field {
    Field {
        key,
        label,
        placeholder,
        required,
    }
}
fn fields(id: &str, mode: &str) -> &'static [Field] {
    const AUTH: &[Field] = &[field(
        "authPath",
        "登录文件",
        "填写 auth.json 的完整路径",
        true,
    )];
    const HOME: &[Field] = &[field(
        "codexHome",
        "登录目录",
        "填写包含 auth.json 的目录",
        true,
    )];
    const MANUAL: &[Field] = &[
        field("token", "访问令牌", "粘贴访问令牌", true),
        field("accountId", "账户 ID", "选填，指定 ChatGPT 账户", false),
    ];
    const CLAUDE: &[Field] = &[field(
        "token",
        "OAuth 令牌",
        "粘贴 Claude Code 授权令牌",
        true,
    )];
    const KEY: &[Field] = &[field("apiKey", "API Key", "粘贴 API Key", true)];
    const ZEN: &[Field] = &[
        field("cookie", "Cookie", "粘贴 Console Cookie", true),
        field("workspaceId", "工作区 ID", "有多个工作区时必填", false),
    ];
    const TRAE: &[Field] = &[
        field("token", "访问令牌", "粘贴所选版本的访问令牌", true),
        field("userId", "用户 ID", "选填，用于区分账户", false),
        field("deviceId", "设备 ID", "自动签到需要已注册的设备 ID", false),
    ];
    const WB: &[Field] = &[
        field("token", "访问令牌", "粘贴访问令牌", true),
        field("uid", "用户 ID", "选填，用于区分账户", false),
    ];
    const WB_COOKIE: &[Field] = &[
        field("cookie", "Cookie", "粘贴 WorkBuddy Cookie", true),
        field("uid", "用户 ID", "选填，用于区分账户", false),
    ];
    const DB: &[Field] = &[field("cookie", "Cookie", "粘贴豆包登录凭据", true)];
    match (id, mode) {
        ("codex", "authPath") => AUTH,
        ("codex", "codexHome") => HOME,
        ("codex", "manual") => MANUAL,
        ("claude", _) => CLAUDE,
        ("deepseek", _) | ("opencode", "go") => KEY,
        ("opencode", "zen") => ZEN,
        ("trae", _) => TRAE,
        ("workbuddy", "token") => WB,
        ("workbuddy", "cookie") => WB_COOKIE,
        ("doubao", "cookie") => DB,
        _ => &[],
    }
}
fn official(id: &str, mode: &str) -> Option<&'static str> {
    Some(match (id, mode) {
        ("codex", _) => "https://chatgpt.com/",
        ("claude", _) => "https://claude.ai/",
        ("deepseek", _) => "https://platform.deepseek.com/api_keys",
        ("opencode", "zen") => "https://opencode.ai/auth",
        ("opencode", _) => "https://opencode.ai/go",
        ("workbuddy", _) => "https://www.workbuddy.cn/login/",
        ("trae", "sg" | "solo-sg") => "https://www.trae.ai/",
        ("trae", _) => "https://www.trae.cn/",
        ("doubao", _) => "https://www.doubao.com/",
        _ => return None,
    })
}
/// Never derive Debug for effects or drafts: they can contain a pending secret.
pub enum Effect {
    Redraw,
    Close,
    ChooseCodexFile,
    CopyCodexLogin,
    Verify(Value),
    Switch(Box<aqb_services::AccountSwitch>),
    Write(Value),
}
enum Pending {
    Test,
    Verify(Value),
    Switch(Box<aqb_services::AccountSwitch>),
    Write(Option<String>),
}

struct Draft {
    key: Option<String>,
    revision: Value,
    mode: String,
    values: Value,
    activate: bool,
}
impl Draft {
    fn open(id: &str, cfg: &Value, key: Option<&str>) -> Result<Self, &'static str> {
        if !aqb_services::PROVIDERS.contains(&id) {
            return Err("请通过本机文件接入此服务");
        }
        let prior = if let Some(k) = key {
            account(cfg, id, k).ok_or("账户已变更，请重新打开")?
        } else {
            Value::Null
        };
        let mode = if key.is_none() && id == "trae" {
            source(id, &cfg["providers"][id])
        } else {
            source(id, &prior["credentials"])
        };
        Ok(Self {
            key: key.map(str::to_owned),
            revision: revision(cfg, id, key),
            mode: mode.to_owned(),
            values: json!({"label":alias(&prior)}),
            activate: true,
        })
    }
    fn capture(&mut self, id: &str, inputs: &Value) {
        if let Some(label) = inputs.get("label").and_then(Value::as_str) {
            self.values["label"] = json!(label)
        }
        for key in fields(id, &self.mode)
            .iter()
            .map(|f| f.key)
            .chain(["account"])
        {
            // Password fields are cleared when the UI is rebuilt. Plain text
            // file and directory fields can be deliberately cleared by users.
            if let Some(s) = inputs[key]
                .as_str()
                .filter(|s| !s.is_empty() || matches!(key, "authPath" | "codexHome"))
            {
                self.values[key] = json!(s)
            }
        }
    }
    fn select(&mut self, id: &str, mode: &str) {
        if mode == self.mode || !choices(id).iter().any(|(k, _)| *k == mode) {
            return;
        }
        // Never reuse a typed login on a different host or authentication method.
        for f in fields(id, &self.mode) {
            self.values.as_object_mut().unwrap().remove(f.key);
        }
        self.mode = mode.to_owned();
    }
    fn prior(&self, id: &str, cfg: &Value) -> Value {
        if id == "doubao" {
            return json!({"cookie":cfg["providers"][id]["cookie"]});
        }
        let Some(k) = &self.key else {
            return Value::Null;
        };
        let raw = account(cfg, id, k).unwrap_or_default();
        let old = &raw["credentials"];
        if id == "trae" && source(id, old) != self.mode {
            return Value::Null;
        }
        old.clone()
    }
    fn changes(&self, id: &str, cfg: &Value, save: bool) -> Result<(Value, Value), String> {
        if revision(cfg, id, self.key.as_deref()) != self.revision {
            return Err("账户已变更，请取消后重新打开".into());
        }
        let label = text(&self.values["label"]).trim();
        if id != "doubao" && save && label.is_empty() {
            return Err("请填写账户名称".into());
        }
        if label.chars().count() > 48 || label.chars().any(char::is_control) {
            return Err("账户名称请使用 1–48 个可见字符".into());
        }
        let old = self.prior(id, cfg);
        let mut credentials = json!({});
        for field in fields(id, &self.mode) {
            let raw = if present(&self.values[field.key]) {
                text(&self.values[field.key])
            } else {
                text(&old[field.key])
            };
            if field.required && raw.trim().is_empty() {
                return Err(format!("请填写{}", field.label));
            }
            if raw.len() > 16_000 || raw.chars().any(char::is_control) {
                return Err(format!("{}包含无效字符或过长", field.label));
            }
            if !raw.trim().is_empty() {
                credentials[field.key] = json!(raw.trim())
            }
        }
        match id {
            "codex" => credentials["useLocalLogin"] = json!(self.mode != "manual"),
            "opencode" => credentials["mode"] = json!(self.mode),
            "trae" => credentials["edition"] = json!(self.mode),
            _ => {}
        }
        let mut candidate = credentials.clone();
        candidate["enabled"] = json!(true);
        candidate["costEnabled"] = json!(false);
        let verify = json!({"proxy":cfg["proxy"],"proxyHosts":cfg["proxyHosts"],"serviceStatusEnabled":false,
            "providers":{(id):candidate}});
        let op = if id == "doubao" {
            let patch = json!({"providers.doubao.cookie":credentials["cookie"]});
            aqb_services::validate_settings(cfg, &patch)?;
            json!({"op":"patch","provider":id,"changes":patch})
        } else {
            // Existing Zen and Go logins may coexist. Keep the stored inactive
            // credential but never persist or verify a hidden input draft.
            if id == "opencode" {
                for k in ["apiKey", "workspaceId", "cookie"] {
                    if !fields(id, &self.mode).iter().any(|f| f.key == k) && present(&old[k]) {
                        credentials[k] = old[k].clone()
                    }
                }
            }
            let mut action = json!({"op":if self.key.is_some(){"update"}else{"add"},"provider":id,
                "label":label,"credentials":credentials,"makeActive":self.activate});
            if let Some(key) = &self.key {
                action["id"] = json!(key)
            }
            if present(&self.values["account"]) {
                action["account"] = json!(text(&self.values["account"]).trim())
            }
            let preview = aqb_services::account_candidate(cfg, &action)?;
            if save && self.key.is_none() {
                // Reuse the service-generated key so a successful save can
                // reveal even a new, inactive card after concurrent additions.
                let added = list(&preview["providers"][id]["accounts"])
                    .last()
                    .ok_or("无法创建账户")?;
                action["id"] = added["id"].clone();
            }
            action
        };
        Ok((verify, op))
    }
}

enum ListPage {
    Active,
    Saved(String),
    Number(usize),
}
impl ListPage {
    fn index(&self, rows: &[Value], active: &Value) -> usize {
        let find = |key: &str| rows.iter().position(|r| r["id"] == key);
        let current = || find(text(&active["id"])).unwrap_or_default();
        match self {
            Self::Active => current() / layout::PAGE,
            Self::Saved(key) => find(key).unwrap_or_else(current) / layout::PAGE,
            Self::Number(n) => (*n).min(rows.len().saturating_sub(1) / layout::PAGE),
        }
    }
}
pub struct Accounts {
    pub id: String,
    page: ListPage,
    draft: Option<Draft>,
    deleting: Option<(String, Value)>,
    pending: Option<Pending>,
    notice: String,
    problem: bool,
}
impl Default for Accounts {
    fn default() -> Self {
        Self::new("")
    }
}
impl Accounts {
    pub fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            page: ListPage::Active,
            draft: None,
            deleting: None,
            pending: None,
            notice: String::new(),
            problem: false,
        }
    }
    pub(crate) fn is_listing(&self) -> bool {
        self.draft.is_none() && self.deleting.is_none() && self.pending.is_none()
    }
    pub(crate) fn preserve_draft(&mut self, inputs: &Value) {
        if let Some(draft) = self.draft.as_mut() {
            draft.capture(&self.id, inputs);
        }
    }
    /// Picking a file only edits the same field the user could type into.
    /// Verification and saving stay behind their existing explicit actions.
    pub(crate) fn select_codex_file(&mut self, path: &str) {
        let Some(draft) = self.draft.as_mut().filter(|d| d.mode == "authPath") else {
            return;
        };
        if self.id != "codex" || self.pending.is_some() {
            return;
        }
        if !Path::new(path).is_absolute()
            || !path.to_ascii_lowercase().ends_with(".json")
            || path.chars().any(char::is_control)
            || path.len() > 16_000
        {
            self.notice("请选择本机 JSON 登录文件", true);
            return;
        }
        draft.values["authPath"] = json!(path);
        self.notice("", false);
    }
    pub(crate) fn notice(&mut self, message: impl Into<String>, problem: bool) {
        self.notice = message.into();
        self.problem = problem
    }
    fn reset(&mut self) {
        self.draft = None;
        self.deleting = None;
        self.pending = None;
        self.notice.clear();
    }
    fn write(&mut self, op: Value) -> Effect {
        let reveal =
            matches!(text(&op["op"]), "add" | "update").then(|| text(&op["id"]).to_owned());
        self.pending = Some(Pending::Write(reveal));
        self.notice("正在保存…", false);
        Effect::Write(op)
    }
    pub fn handle(&mut self, action: &Action, inputs: &Value, cfg: &Value, _path: &Path) -> Effect {
        match self.apply(action, inputs, cfg) {
            Ok(effect) => effect,
            Err(e) => {
                self.notice(e, true);
                Effect::Redraw
            }
        }
    }
    fn apply(&mut self, action: &Action, inputs: &Value, cfg: &Value) -> Result<Effect, String> {
        if matches!(action, Action::Close) {
            self.reset();
            return Ok(Effect::Close);
        }
        if matches!(action, Action::CancelAccount)
            && !matches!(self.pending, Some(Pending::Write(_)))
        {
            self.reset();
            return Ok(Effect::Redraw);
        }
        if self.pending.is_some() {
            return Ok(Effect::Redraw);
        }
        let id = &self.id;
        self.notice.clear();
        if let Some((key, rev)) = &self.deleting {
            if matches!(action, Action::AccountOp(op) if op=="delete") {
                if *rev != revision(cfg, id, Some(key)) {
                    return Err("账户已变更，请取消后重试".into());
                }
                let op = if id == "doubao" {
                    let patch = json!({"providers.doubao.cookie":""});
                    aqb_services::validate_settings(cfg, &patch)?;
                    json!({"op":"patch","provider":id,"changes":patch})
                } else {
                    let op = json!({"op":"remove","provider":id,"id":key});
                    aqb_services::account_candidate(cfg, &op)?;
                    op
                };
                return Ok(self.write(op));
            }
            return Ok(Effect::Redraw);
        }
        if let Some(form) = self.draft.as_mut() {
            form.capture(id, inputs);
            match action {
                Action::AccountOp(op)
                    if id == "codex" && op == "choose-codex-file" && form.mode == "authPath" =>
                {
                    return Ok(Effect::ChooseCodexFile);
                }
                Action::AccountOp(op)
                    if id == "codex" && op == "copy-codex-login" && form.mode != "manual" =>
                {
                    return Ok(Effect::CopyCodexLogin);
                }
                Action::SaveAccount | Action::TestConn => {
                    let save = matches!(action, Action::SaveAccount);
                    let (candidate, op) = form.changes(id, cfg, save)?;
                    self.pending = Some(if save {
                        Pending::Verify(op)
                    } else {
                        Pending::Test
                    });
                    self.notice("正在验证连接…", false);
                    return Ok(Effect::Verify(candidate));
                }
                Action::AccountOp(op) if op == "activate" => form.activate = !form.activate,
                Action::AccountOp(op) => form.select(id, op),
                Action::Set(k, v) if k == "mode" => form.select(id, text(v)),
                _ => {}
            }
            return Ok(Effect::Redraw);
        }
        match action {
            Action::AccountOp(op) if id == "codex" && op == "copy-codex-login" => {
                return Ok(Effect::CopyCodexLogin);
            }
            Action::Add => self.draft = Some(Draft::open(id, cfg, None)?),
            Action::Edit(key) => self.draft = Some(Draft::open(id, cfg, Some(key))?),
            Action::Remove(key)
                if (id == "doubao" && present(&cfg["providers"][id]["cookie"]))
                    || account(cfg, id, key).is_some() =>
            {
                if id != "doubao" {
                    aqb_services::account_candidate(
                        cfg,
                        &json!({"op":"remove","provider":id,"id":key}),
                    )?;
                }
                self.deleting = Some((key.clone(), revision(cfg, id, Some(key))));
            }
            Action::Activate(key) => {
                let selection = aqb_services::AccountSwitch::prepare(cfg, id, key)?;
                let candidate = selection.query(cfg);
                self.pending = Some(Pending::Switch(Box::new(selection)));
                return Ok(Effect::Verify(candidate));
            }
            Action::AccountOp(op)
                if matches!(id.as_str(), "workbuddy" | "trae") && op == "client" =>
            {
                let mode = if aqb_services::installed_client(id, &cfg["providers"][id]) {
                    "manual"
                } else {
                    "installed"
                };
                let changes = json!({(format!("providers.{id}.clientMode")):mode});
                let next = aqb_services::validate_settings(cfg, &changes)?;
                if mode == "installed"
                    && !aqb_services::installed_client(id, &next["providers"][id])
                {
                    return Err("已保存账户，不能混用本机登录".into());
                }
                return Ok(self.write(json!({"op":"patch","provider":id,"changes":changes})));
            }
            Action::AccountOp(op) if id == "opencode" && op == "cost" => {
                let changes = json!({"providers.opencode.costEnabled":cfg["providers"][id]["costEnabled"]==false});
                aqb_services::validate_settings(cfg, &changes)?;
                return Ok(self.write(json!({"op":"patch","provider":id,"changes":changes})));
            }
            Action::Page(delta) => {
                let stored = aqb_services::accounts(cfg, id);
                let rows = list(&stored);
                let max = rows.len().saturating_sub(1) / layout::PAGE;
                let current = self
                    .page
                    .index(rows, &aqb_services::active_account(cfg, id));
                self.page =
                    ListPage::Number(current.saturating_add_signed(*delta as isize).min(max));
            }
            _ => {}
        }
        Ok(Effect::Redraw)
    }
    pub fn verified(&mut self, ok: bool, message: &str) -> Effect {
        if !matches!(
            self.pending,
            Some(Pending::Test | Pending::Verify(_) | Pending::Switch(_))
        ) {
            return Effect::Redraw;
        }
        let job = self.pending.take();
        if let Some(Pending::Switch(selection)) = job {
            if !ok {
                let reason = connection_failure(&self.id, message).unwrap_or("连接失败");
                self.notice(format!("{reason}，未切换账户"), true);
                return Effect::Redraw;
            }
            self.pending = Some(Pending::Write(Some(selection.key().to_owned())));
            self.notice("正在切换…", false);
            return Effect::Switch(selection);
        }
        let unsaved = self.draft.as_ref().is_some_and(|draft| {
            fields(&self.id, &draft.mode)
                .iter()
                .any(|f| present(&draft.values[f.key]))
        });
        if !ok {
            let reason = connection_failure(&self.id, message);
            let note = if unsaved || matches!(job, Some(Pending::Verify(_))) {
                format!("{}，未保存", reason.unwrap_or("验证失败"))
            } else {
                reason.unwrap_or("验证失败，请检查登录和网络").to_owned()
            };
            self.notice(note, true);
        } else if let Some(Pending::Verify(op)) = job {
            return self.write(op);
        } else {
            self.notice(
                if unsaved {
                    "连接可用，凭据尚未保存"
                } else {
                    "连接可用"
                },
                false,
            )
        }
        Effect::Redraw
    }
    pub fn written(&mut self, ok: bool, _message: &str) {
        let Some(Pending::Write(target)) = self.pending.as_mut() else {
            return;
        };
        let target = target.take();
        self.pending = None;
        if ok {
            if let Some(key) = target {
                self.page = ListPage::Saved(key);
            }
            let deleted = self.deleting.is_some();
            self.reset();
            self.notice(
                if deleted {
                    "已从本机移除"
                } else {
                    "已保存"
                },
                false,
            )
        } else {
            self.notice("保存失败，请重新打开账户管理", true)
        }
    }
}
