//! Fixed destinations, bounded responses, no redirects or automatic write retries.
use crate::{string, Error, Result};
use reqwest::{
    blocking::Client,
    header::{HeaderMap, HeaderValue},
    Url,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::Read,
    sync::{LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};

const HOSTS: &[&str] = &[
    "api.anthropic.com",
    "chatgpt.com",
    "api.deepseek.com",
    "opencode.ai",
    "api.trae.cn",
    "api.trae.ai",
    "www.workbuddy.cn",
    "www.codebuddy.cn",
    "www.doubao.com",
    "status.openai.com",
    "status.opencode.ai",
    "status.deepseek.com",
];
const MAX_BYTES: usize = 2 * 1024 * 1024;
const INVALID: Error = Error::Invalid("配置中有无效字符，请重新填写");
static BACKOFF: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

#[derive(Clone)]
pub(crate) struct Request {
    pub url: &'static str,
    pub headers: HeaderMap,
    pub body: Option<Value>,
    pub timeout: u64,
}
impl Request {
    pub fn get(url: &'static str) -> Self {
        Self {
            url,
            headers: HeaderMap::new(),
            body: None,
            timeout: 9,
        }
    }
    pub fn post(mut self, data: Value) -> Self {
        self.body = Some(data);
        self
    }
    pub fn timeout(mut self, secs: u64) -> Self {
        self.timeout = secs;
        self
    }
    pub fn header(mut self, name: &'static str, value: &str) -> Result<Self> {
        if value.len() > 16 * 1024 || value.chars().any(char::is_control) {
            return Err(INVALID);
        }
        let mut h = HeaderValue::from_str(value).map_err(|_| INVALID)?;
        h.set_sensitive(true);
        self.headers.insert(name, h);
        Ok(self)
    }
    pub fn bearer(self, token: &str) -> Result<Self> {
        self.header("authorization", &format!("Bearer {token}"))
    }
}
pub(crate) trait Api {
    fn send(&self, req: Request) -> Result<Value>;
}

fn target(url: &str) -> Result<Url> {
    let url = Url::parse(url).map_err(|_| INVALID)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !HOSTS.contains(&url.host_str().unwrap_or(""))
    {
        return Err(INVALID);
    }
    Ok(url)
}

pub(crate) struct Http<'a> {
    config: &'a Value,
    direct: OnceLock<Result<Client>>,
    proxy: OnceLock<Result<Client>>,
}

fn proxy_host(config: &Value, host: &str) -> bool {
    match config["proxyHosts"].as_array() {
        Some(hosts) => hosts.iter().filter_map(Value::as_str).any(|suffix| {
            let suffix = suffix.trim().to_ascii_lowercase();
            !suffix.is_empty()
                && (host == suffix || host.strip_suffix(&suffix).is_some_and(|s| s.ends_with('.')))
        }),
        None => host == "chatgpt.com",
    }
}
impl<'a> Http<'a> {
    pub fn new(config: &'a Value) -> Self {
        Self {
            config,
            direct: OnceLock::new(),
            proxy: OnceLock::new(),
        }
    }

    fn client(&self, host: &str) -> Result<&Client> {
        let mode = string(&self.config["proxy"]);
        let proxy = !matches!(mode, "none" | "off") && proxy_host(self.config, host);
        let client = if proxy { &self.proxy } else { &self.direct };
        client
            .get_or_init(|| {
                let mut builder = Client::builder()
                    .https_only(true)
                    .redirect(reqwest::redirect::Policy::none())
                    .retry(reqwest::retry::never())
                    .connect_timeout(Duration::from_secs(4))
                    .pool_max_idle_per_host(1)
                    .user_agent("AgentQuotaBar/1.0.0")
                    .timeout(Duration::from_secs(12));
                if !proxy {
                    builder = builder.no_proxy();
                } else {
                    let configured = if mode.is_empty() || mode == "auto" {
                        std::env::var("AGENT_QUOTA_PROXY").unwrap_or_default()
                    } else {
                        mode.to_owned()
                    };
                    if !configured.is_empty() {
                        let bad = Error::Invalid("代理地址无效，请检查设置");
                        let url = Url::parse(&configured).map_err(|_| bad)?;
                        if !matches!(
                            url.scheme(),
                            "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
                        ) || !url.has_host()
                        {
                            return Err(bad);
                        }
                        builder = builder.proxy(reqwest::Proxy::https(url).map_err(|_| bad)?);
                    }
                }
                builder
                    .build()
                    .map_err(|_| Error::Invalid("无法初始化网络连接"))
            })
            .as_ref()
            .map_err(|e| *e)
    }
}

fn parse_body(body: impl Read) -> Result<Value> {
    let mut buf = Vec::new();
    body.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|_| Error::Network)?;
    if buf.len() > MAX_BYTES {
        return Err(Error::Invalid("服务响应过大"));
    }
    serde_json::from_slice(&buf).map_err(|_| Error::Invalid("服务响应格式异常，请稍后刷新"))
}

fn retry_seconds(raw: Option<&str>, now: i64) -> u64 {
    raw.and_then(|value| {
        let value = value.trim();
        value.parse::<u64>().ok().or_else(|| {
            let deadline = chrono::DateTime::parse_from_rfc2822(value)
                .ok()?
                .timestamp();
            Some(deadline.saturating_sub(now).max(1) as u64)
        })
    })
    .unwrap_or(60)
    .clamp(1, 3600)
}

impl Api for Http<'_> {
    fn send(&self, req: Request) -> Result<Value> {
        let url = target(req.url)?;
        let host = url.host_str().ok_or(INVALID)?.to_owned();
        if BACKOFF
            .lock()
            .ok()
            .and_then(|m| m.get(&host).copied())
            .is_some_and(|until| until > Instant::now())
        {
            return Err(Error::Http(429));
        }
        let client = self.client(&host)?;
        let builder = if let Some(body) = req.body {
            client
                .post(url)
                .header("content-type", "application/json")
                .body(body.to_string())
        } else {
            client.get(url)
        };
        let response = builder
            .header("accept", "application/json")
            .headers(req.headers)
            .timeout(Duration::from_secs(req.timeout))
            .send()
            .map_err(|e| {
                if e.is_timeout() {
                    Error::Timeout
                } else {
                    Error::Network
                }
            })?;
        let code = response.status().as_u16();
        if code == 429 {
            let secs = retry_seconds(
                response
                    .headers()
                    .get("retry-after")
                    .and_then(|h| h.to_str().ok()),
                chrono::Utc::now().timestamp(),
            );
            if let Ok(mut m) = BACKOFF.lock() {
                m.insert(host, Instant::now() + Duration::from_secs(secs));
            }
        }
        if code != 200 {
            return Err(Error::Http(code));
        }
        parse_body(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn safe_requests() {
        for url in [
            "http://chatgpt.com",
            "https://chatgpt.com.invalid",
            "https://x@chatgpt.com",
            "https://chatgpt.com:80",
            "https://127.0.0.1",
        ] {
            assert!(target(url).is_err());
        }
        for value in ["a\r\nb", "a\0b", "ab\tc"] {
            assert!(Request::get("https://chatgpt.com").bearer(value).is_err());
        }
        assert!(target("https://chatgpt.com").is_ok());
        let cfg = json!({"proxyHosts":["example.com"]});
        assert!(!proxy_host(&cfg, "otherexample.com"));
        assert!(proxy_host(&cfg, "sub.example.com"));
        assert!(parse_body(vec![b' '; MAX_BYTES + 1].as_slice()).is_err());
        assert!(parse_body(b"invalid".as_slice()).is_err());
    }

    #[test]
    fn retry_after_handles_dates_and_bounded_seconds() {
        let now = 1577836800;
        let check = |s| retry_seconds(Some(s), now);
        assert_eq!(check("Wed, 01 Jan 2020 00:02:00 GMT"), 120);
        assert_eq!(check("Tue, 31 Dec 2019 23:59:59 GMT"), 1);
        assert_eq!(check("9000"), 3600);
        assert_eq!(check("0"), 1);
        assert_eq!(check("not a date"), 60);
        assert_eq!(retry_seconds(None, now), 60);
    }
}
