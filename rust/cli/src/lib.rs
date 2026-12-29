//! Read-only command line and extension bridge. The only persistent CLI write
//! is an explicitly requested daily cost record, separate from app history.
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use std::{
    io::{self, Write},
    path::Path,
};

mod reports;
mod server;
mod swiftbar;
#[cfg(test)]
mod tests;

const HELP: &str = "AgentQuotaBar --cli <命令> [选项]

snapshot     实时查询额度
cost         今日消费与 OpenCode 本机成本
usage        今日采样状态
history      App 历史与命令行按日记录
accounts     账户和已填写字段，不输出凭据
server       只在本机提供浏览器扩展快照
swiftbar     为 SwiftBar / xbar 生成菜单文本

--pretty         缩进 JSON 输出
--only=id,id     只查指定服务
--live           cost、history --record、server、swiftbar 按需查询网络
--record         将当天成本写入独立的 history 目录
--allow-stale    显式允许记录过期用量
--limit=N        最多读取 N 份命令行历史，默认 30
--port=N         server 监听端口，默认 17890";

#[derive(Debug)]
struct Failure {
    status: i32,
    code: &'static str,
    message: &'static str,
}
type Result<T> = std::result::Result<T, Failure>;
fn failed(code: &'static str, message: &'static str) -> Failure {
    Failure {
        status: 1,
        code,
        message,
    }
}
fn bad(message: &'static str) -> Failure {
    Failure {
        status: 2,
        code: "bad_option",
        message,
    }
}
fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

struct Args<'a> {
    cmd: &'a str,
    only: Vec<String>,
    pretty: bool,
    live: bool,
    record: bool,
    allow_stale: bool,
    limit: usize,
    port: Option<u16>,
}
fn port(v: &str) -> Result<u16> {
    v.parse::<u16>()
        .ok()
        .filter(|p| *p > 0 && v.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| bad("端口必须为 1–65535 的整数"))
}
impl<'a> Args<'a> {
    fn parse(args: &'a [String], dir: &Path) -> Result<Self> {
        let mut out = Self {
            cmd: "",
            only: vec![],
            pretty: false,
            live: false,
            record: false,
            allow_stale: false,
            limit: 30,
            port: None,
        };
        let mut limit_set = false;
        let mut help = false;
        for arg in args {
            match arg.as_str() {
                "-h" | "--help" => help = true,
                "--live" => out.live = true,
                "--pretty" => out.pretty = true,
                "--record" => out.record = true,
                "--allow-stale" => out.allow_stale = true,
                "--server" | "--swiftbar" if out.cmd.is_empty() => out.cmd = &arg[2..],
                flag if flag.starts_with("--only=") && out.only.is_empty() => {
                    let ids = aqb_providers::feed_ids(dir);
                    for id in flag[7..].split(',').map(str::trim) {
                        if !aqb_services::PROVIDERS.contains(&id) && !ids.iter().any(|i| i == id) {
                            return Err(bad("请提供有效的服务 ID"));
                        }
                        if !out.only.iter().any(|i| i == id) {
                            out.only.push(id.to_owned())
                        }
                    }
                }
                flag if flag.starts_with("--limit=") && !limit_set => {
                    let raw = &flag[8..];
                    out.limit = raw
                        .parse()
                        .ok()
                        .filter(|n| {
                            (1..=3650).contains(n) && raw.bytes().all(|b| b.is_ascii_digit())
                        })
                        .ok_or_else(|| bad("历史数量必须为 1–3650 的整数"))?;
                    limit_set = true;
                }
                flag if flag.starts_with("--port=") && out.port.is_none() => {
                    out.port = Some(port(&flag[7..])?)
                }
                cmd if !cmd.starts_with('-') && out.cmd.is_empty() => out.cmd = cmd,
                _ => return Err(bad("存在未知或重复参数，请查看 help")),
            }
        }
        if help || out.cmd.is_empty() {
            out.cmd = "help"
        }
        if !matches!(
            out.cmd,
            "help" | "snapshot" | "cost" | "usage" | "history" | "accounts" | "server" | "swiftbar"
        ) {
            return Err(bad("未知命令，请查看 help"));
        }
        if (out.record && out.cmd != "history")
            || (out.allow_stale && !out.record)
            || (out.live
                && !matches!(out.cmd, "cost" | "swiftbar" | "server" | "snapshot")
                && !out.record)
            || (out.port.is_some() && out.cmd != "server")
            || (limit_set && out.cmd != "history")
        {
            return Err(bad("参数与命令不匹配，请查看 help"));
        }
        Ok(out)
    }
    fn includes(&self, id: &str) -> bool {
        self.only.is_empty() || self.only.iter().any(|k| k == id)
    }
}

// The extension receives only standard built-in metric names. Model and
// workspace names from a service response stay in the local app.
fn public_summary(row: &Value, cfg: &Value) -> Value {
    let id = string(&row["id"]);
    if !aqb_services::PROVIDERS.contains(&id) {
        return aqb_providers::presentation(row, cfg);
    }
    let mut metrics = Vec::new();
    for m in list(&row["metrics"]) {
        let label = string(&m["label"]);
        let label = match label {
            "5 小时" | "每日" | "本周" | "本月" | "周期" | "额度" | "本周 Opus" | "本周 Sonnet"
            | "本周 Fable" | "快速请求" | "慢速请求" | "基础用量" | "积分" | "剩余积分"
            | "可用额度" | "Zen 余额" | "余额" => label,
            _ if m["kind"] == "credit" => "余额",
            _ => match label.rsplit(" · ").next() {
                Some("5 小时" | "每日" | "本周" | "本月") => "额外周期",
                _ => "额度",
            },
        };
        metrics.push(json!({"kind":m["kind"],"label":label,"remainingPercent":m["remainingPercent"],"value":m["value"],"currency":m["currency"]}));
    }
    aqb_providers::presentation(
        &json!({"id":id,"status":row["status"],"metrics":metrics}),
        cfg,
    )
}

struct Context<'a> {
    path: &'a Path,
    dir: &'a Path,
    home: &'a Path,
}
impl Context<'_> {
    fn config(&self) -> Result<Value> {
        aqb_services::read_config(self.path)
            .map_err(|_| failed("config_missing", "配置不可读，请先在 App 中完成设置"))
    }
    fn collect(&self, cfg: &Value, only: &[String]) -> Result<Value> {
        let mut cfg = aqb_services::effective_config(cfg);
        cfg["cacheServiceStatus"] = json!(false);
        // Only the native capture worker can supply a transient client observation.
        if let Some(provider) = cfg
            .pointer_mut("/providers/doubao")
            .and_then(Value::as_object_mut)
        {
            provider.remove("clientBalance");
        }
        aqb_providers::collect_in(&cfg, self.home, self.dir, only)
            .map_err(|_| failed("collector_failed", "无法读取额度"))
    }
    fn cache(&self, cfg: &Value) -> Result<Value> {
        aqb_services::load_cache(self.dir, cfg)
            .map_err(|_| failed("snapshot_invalid", "额度快照不可读，请在 App 中刷新"))
    }
    fn snapshot(&self, args: &Args) -> Result<Value> {
        self.collect(&self.config()?, &args.only)
    }
    fn public_snapshot(&self, args: &Args) -> Result<Value> {
        let mut cfg = self.config()?;
        // Do not even request a hidden account for an extension or a menu.
        let visible = aqb_services::PROVIDERS
            .into_iter()
            .map(String::from)
            .chain(aqb_providers::feed_ids(self.dir))
            .filter(|id| {
                args.includes(id)
                    && !list(&cfg["hiddenProviders"]).iter().any(|v| v == id)
                    && cfg["providers"][id]
                        .get("enabled")
                        .is_none_or(|v| v == true)
            })
            .collect::<Vec<_>>();
        let snap = if visible.is_empty() {
            // An empty filter has wildcard semantics in the collector.
            json!({"schema":1,"providers":[]})
        } else if args.live {
            // Also suppress default-on local cost scanning when OpenCode has
            // no explicit config block yet. Public summaries never use cost.
            cfg = aqb_services::effective_config(&cfg);
            cfg["serviceStatusEnabled"] = json!(false);
            if let Some(p) = cfg
                .pointer_mut("/providers/opencode")
                .and_then(Value::as_object_mut)
            {
                p.insert("costEnabled".into(), json!(false));
            }
            self.collect(&cfg, &visible)?
        } else {
            self.cache(&cfg)?
        };
        if !snap["providers"].is_array() {
            return Err(failed("snapshot_missing", "暂无缓存，请先在 App 中刷新"));
        }
        let current = Utc::now();
        let today = current.with_timezone(&chrono::Local).date_naive();
        let timestamp = |v: &Value| {
            chrono::DateTime::parse_from_rfc3339(string(v))
                .ok()
                .filter(|t| *t <= current)
        };
        let interval = cfg["refreshSeconds"]
            .as_i64()
            .unwrap_or(300)
            .clamp(30, 86400);
        let mut rows = vec![];
        for r in list(&snap["providers"]) {
            let id = string(&r["id"]);
            if !visible.iter().any(|s| s == id) {
                continue;
            }
            let status = match string(&r["status"]) {
                s @ ("ok" | "warn" | "error" | "unconfigured") => s,
                _ => continue,
            };
            let pres = public_summary(r, &cfg);
            if pres["visible"] != true {
                continue;
            }
            let name = if aqb_services::PROVIDERS.contains(&id) {
                reports::name(id)
            } else {
                string(&r["name"])
            };
            // load_cache marks every disk read as cached. Only a failed or
            // overdue observation deserves a warning in the companion UIs.
            let observed = timestamp(&r["sampledAt"]);
            let failed = aqb_services::cached_failure(r).is_some();
            let seconds = match id {
                "deepseek" => interval.min(60),
                _ if !aqb_services::PROVIDERS.contains(&id) => 900,
                _ => interval,
            };
            let stale = matches!(status, "ok" | "warn")
                && (failed
                    || snap["isOffline"] == true
                    || observed.is_none_or(|at| {
                        current.timestamp() - at.timestamp() > seconds
                            || at.with_timezone(&chrono::Local).date_naive() != today
                    }));
            rows.push(
                json!({"id":id,"name":name,"status":status,"presentation":pres,
                "sampledAt":observed.map(|t| t.to_rfc3339_opts(SecondsFormat::AutoSi, true)),
                "cached":r["cached"] == true,"stale":stale,"refreshFailed":failed}),
            );
        }
        let stamp =
            |v: &Value| timestamp(v).map(|t| t.to_rfc3339_opts(SecondsFormat::AutoSi, true));
        Ok(
            json!({"schema":1,"updatedAt":stamp(&snap["updatedAt"]),"sampledAt":stamp(&snap["sampledAt"]),"providers":rows}),
        )
    }
    fn json(&self, args: &Args) -> Result<Value> {
        match args.cmd {
            "snapshot" => self.snapshot(args),
            "cost" => self.cost(args),
            "usage" => self.usage(args),
            "history" if args.record => self.record(args),
            "history" => self.history(args),
            "accounts" => self.accounts(args),
            _ => Err(bad("未知命令，请查看 help")),
        }
    }
}
fn execute(argv: &[String], path: &Path, home: &Path) -> Result<String> {
    let dir = path
        .parent()
        .filter(|s| !s.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let args = Args::parse(argv, dir)?;
    let ctx = Context { path, dir, home };
    match args.cmd {
        "help" => Ok(HELP.to_owned()),
        "server" => server::serve(&ctx, &args).map(|_| String::new()),
        "swiftbar" => Ok(swiftbar::render(ctx.public_snapshot(&args).ok())),
        _ => {
            let output = ctx.json(&args)?;
            if args.pretty {
                serde_json::to_string_pretty(&output).map_err(|_| failed("json", "无法输出 JSON"))
            } else {
                Ok(output.to_string())
            }
        }
    }
}
/// Arguments exclude both argv[0] and the dispatcher's --cli switch.
pub fn run(args: &[String], config_path: &Path, home: &Path) -> i32 {
    let (output, status) = match execute(args, config_path, home) {
        Ok(out) => (out, 0),
        Err(e) => (
            json!({"schema":1,"ok":false,"error":{"code":e.code,"message":e.message}}).to_string(),
            e.status,
        ),
    };
    if !output.is_empty() && writeln!(io::stdout().lock(), "{output}").is_err() {
        return 1;
    }
    status
}
