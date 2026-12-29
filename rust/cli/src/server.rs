//! Single-request loopback endpoint for the bundled browser extension.
//! One serialized live refresh prevents fan-out. No browser request can change state.
use super::*;
use std::{
    io::Read,
    net::{Ipv4Addr, TcpListener, TcpStream},
    os::unix::fs::MetadataExt,
    time::{Duration, Instant},
};

struct Request<'a> {
    origin: Option<&'a str>,
    method: &'a str,
    path: &'a str,
}
fn extension(s: &str) -> bool {
    let Some((scheme, id)) = s.split_once("://") else {
        return false;
    };
    matches!(
        scheme,
        "chrome-extension" | "moz-extension" | "safari-web-extension"
    ) && (1..=256).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}
fn parse(bytes: &[u8], port: u16) -> std::result::Result<Request<'_>, u16> {
    let mut headers = [httparse::EMPTY_HEADER; 48];
    let mut req = httparse::Request::new(&mut headers);
    let Ok(httparse::Status::Complete(n)) = req.parse(bytes) else {
        return Err(400);
    };
    if n != bytes.len() || req.version != Some(1) {
        return Err(400);
    }
    let method = req.method.ok_or(400u16)?;
    let path = req.path.ok_or(400u16)?;
    let mut host = None;
    let mut origin = None;
    let mut browser_request = false;
    for h in req.headers.iter() {
        let value = std::str::from_utf8(h.value).map_err(|_| 400u16)?;
        match h.name.to_ascii_lowercase().as_str() {
            "host" => {
                if host.replace(value).is_some() {
                    return Err(400);
                }
            }
            "origin" => {
                if origin.replace(value).is_some() {
                    return Err(400);
                }
            }
            "sec-fetch-site" if value != "none" => browser_request = true,
            "referer"
                if !value.split_once("://").is_some_and(|(scheme, rest)| {
                    extension(&format!(
                        "{scheme}://{}",
                        rest.split('/').next().unwrap_or("")
                    ))
                }) =>
            {
                return Err(403)
            }
            "transfer-encoding" | "upgrade" => return Err(400),
            "content-length" if value != "0" => return Err(400),
            _ => {}
        }
    }
    if host != Some(&format!("127.0.0.1:{port}")) && host != Some(&format!("localhost:{port}")) {
        return Err(403);
    }
    if origin.is_some_and(|v| !extension(v)) || (browser_request && origin.is_none()) {
        return Err(403);
    }
    Ok(Request {
        origin,
        method,
        path,
    })
}
fn response(code: u16, origin: Option<&str>, head: bool, body: &str) -> String {
    let reason = match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        431 => "Request Header Fields Too Large",
        _ => "Bad Gateway",
    };
    let headers=origin.map(|o|format!("Access-Control-Allow-Origin: {o}\r\nVary: Origin\r\nAccess-Control-Allow-Methods: GET, HEAD, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\n")).unwrap_or_default();
    let length = if code == 204 {
        String::new()
    } else {
        format!("Content-Length: {}\r\n", body.len())
    };
    let payload = if head || code == 204 { "" } else { body };
    format!("HTTP/1.1 {code} {reason}\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Type: application/json; charset=utf-8\r\nX-Content-Type-Options: nosniff\r\n{length}{headers}\r\n{payload}")
}
fn dispatch(bytes: &[u8], port: u16, snapshot: impl FnOnce() -> Option<String>) -> String {
    let req = match parse(bytes, port) {
        Ok(v) => v,
        Err(code) => {
            return response(
                code,
                None,
                bytes.starts_with(b"HEAD "),
                r#"{"ok":false,"error":"invalid request"}"#,
            )
        }
    };
    let reply = |status, body| response(status, req.origin, req.method == "HEAD", body);
    if !matches!(req.method, "GET" | "HEAD" | "OPTIONS") {
        return reply(405, r#"{"ok":false,"error":"method not allowed"}"#);
    }
    if req.path != "/snapshot" {
        return reply(404, r#"{"ok":false,"error":"not found"}"#);
    }
    if req.method == "OPTIONS" {
        return reply(204, "");
    }
    match snapshot() {
        Some(body) => reply(200, &body),
        None => reply(502, r#"{"ok":false,"error":"snapshot unavailable"}"#),
    }
}

fn serve_one(
    mut socket: TcpStream,
    port: u16,
    snapshot: impl FnOnce() -> Option<String>,
) -> io::Result<()> {
    if !socket.peer_addr()?.ip().is_loopback() {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut buf = [0u8; 16384];
    let mut n = 0;
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Ok(());
        };
        socket.set_read_timeout(Some(remaining))?;
        let count = socket.read(&mut buf[n..])?;
        if count == 0 {
            return Ok(());
        }
        let start = n.saturating_sub(3);
        n += count;
        if buf[start..n].windows(4).any(|s| s == b"\r\n\r\n") {
            break;
        }
        if n == buf.len() {
            return socket.write_all(response(431, None, true, "").as_bytes());
        }
    }
    socket.write_all(dispatch(&buf[..n], port, snapshot).as_bytes())
}

type Version = (u64, u64, i64, i64, i64, i64);
fn version(path: &Path) -> Option<Version> {
    let m = path.symlink_metadata().ok()?;
    m.is_file().then_some((
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    ))
}
#[derive(Default)]
struct LiveCache(Option<(Instant, Version, Option<String>)>);
impl LiveCache {
    fn query(
        &mut self,
        path: &Path,
        live: bool,
        build: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        let before = version(path)?;
        if live {
            if let Some((at, rev, body)) = &self.0 {
                if *rev == before && at.elapsed() < Duration::from_secs(30) {
                    return body.clone();
                }
            }
        }
        let body = build();
        if version(path) != Some(before) {
            // A selection or visibility change invalidates the in-flight reply too.
            self.0 = None;
            return None;
        }
        if live {
            // Cache failures as well as successes to limit provider retries.
            self.0 = Some((Instant::now(), before, body.clone()))
        }
        body
    }
}
pub(super) fn serve(ctx: &Context, args: &Args) -> Result<()> {
    let port = match args.port {
        Some(n) => n,
        None => port(&std::env::var("AGENT_QUOTA_PORT").unwrap_or_else(|_| "17890".into()))?,
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .map_err(|_| failed("bind_failed", "无法监听本机端口，请检查端口占用"))?;
    writeln!(
        io::stdout().lock(),
        "AgentQuotaBar extension endpoint http://127.0.0.1:{port}/snapshot"
    )
    .map_err(|_| failed("output", "无法写入输出"))?;
    let mut cache = LiveCache::default();
    for socket in listener.incoming() {
        let socket = socket.map_err(|_| failed("listen_failed", "本机服务监听失败"))?;
        let _ = serve_one(socket, port, || {
            cache.query(ctx.path, args.live, || {
                ctx.public_snapshot(args).ok().map(|v| v.to_string())
            })
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn origin_host_method_and_path_are_checked_before_loading() {
        let request = |line: &str, headers: &str| format!("{line} HTTP/1.1\r\n{headers}\r\n\r\n");
        let host = "Host: 127.0.0.1:17890";
        for (line, h, code) in [
            ("POST /snapshot", host, 405),
            ("GET /private", host, 404),
            ("GET /snapshot", "Host: example.org", 403),
            (
                "GET /snapshot",
                "Host: localhost:17890\r\nSec-Fetch-Site: same-site",
                403,
            ),
            (
                "GET /snapshot",
                "Host: 127.0.0.1:17890\r\nOrigin: https://example.org",
                403,
            ),
            (
                "GET /snapshot",
                "Host: 127.0.0.1:17890\r\nOrigin: chrome-extension://x/other",
                403,
            ),
            (
                "GET /snapshot",
                "Host: 127.0.0.1:17890\r\nHost: localhost:17890",
                400,
            ),
            (
                "GET /snapshot",
                "Host: 127.0.0.1:17890\r\nSec-Fetch-Site: cross-site",
                403,
            ),
            (
                "GET /snapshot",
                "Host: 127.0.0.1:17890\r\nContent-Length: 9",
                400,
            ),
            (
                "GET /snapshot",
                "Host: 127.0.0.1:17890\r\nOrigin: null",
                403,
            ),
        ] {
            let response = dispatch(request(line, h).as_bytes(), 17890, || panic!());
            assert!(response.starts_with(&format!("HTTP/1.1 {code}")));
            assert!(!response.contains("Access-Control-Allow-Origin"))
        }
        let h = format!("{host}\r\nOrigin: chrome-extension://abcdef");
        let reply = dispatch(
            request("OPTIONS /snapshot", &h).as_bytes(),
            17890,
            || panic!(),
        );
        assert!(reply.starts_with("HTTP/1.1 204"));
        assert!(reply.contains("Access-Control-Allow-Origin: chrome-extension://abcdef\r\n"));
        let reply = dispatch(request("HEAD /snapshot", &h).as_bytes(), 17890, || {
            Some("{}".into())
        });
        assert!(reply.ends_with("\r\n\r\n"));
        assert!(reply.contains("Content-Length: 2\r\n"));
        let reply = dispatch(request("GET /snapshot", host).as_bytes(), 17890, || None);
        assert!(reply.starts_with("HTTP/1.1 502"))
    }
    #[test]
    fn loopback_round_trip() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            serve_one(socket, addr.port(), || {
                Some(r#"{"providers":[]}"#.to_owned())
            })
            .unwrap()
        });
        let mut client = TcpStream::connect(addr).unwrap();
        write!(client,"GET /snapshot HTTP/1.1\r\nHost: localhost:{}\r\nOrigin: moz-extension://example\r\n\r\n",addr.port()).unwrap();
        let mut data = String::new();
        client.read_to_string(&mut data).unwrap();
        worker.join().unwrap();
        assert!(data.starts_with("HTTP/1.1 200"));
        assert!(data.ends_with(r#"{"providers":[]}"#));
    }

    #[test]
    fn live_cache_scopes_success_and_failure_to_unmodified_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let write = |s: &str| std::fs::write(&path, s).unwrap();
        write("{}");
        let mut cache = LiveCache::default();
        let reply = || Some("ok".into());
        assert_eq!(cache.query(&path, true, reply), reply());
        assert_eq!(cache.query(&path, true, || panic!()), reply());
        write("{ }");
        assert!(cache.query(&path, true, || None).is_none());
        assert!(cache.query(&path, true, || panic!()).is_none());
        cache.0.as_mut().unwrap().0 -= Duration::from_secs(31);
        assert_eq!(cache.query(&path, true, reply), reply());
        assert_eq!(
            cache.query(&path, false, || Some("disk".into())),
            Some("disk".into())
        );
        write("{  }");
        assert!(cache
            .query(&path, true, || {
                write("{   }");
                reply()
            })
            .is_none());
        assert!(cache.0.is_none());
        std::fs::remove_file(&path).unwrap();
        assert!(cache.query(&path, true, || panic!()).is_none());
    }
}
