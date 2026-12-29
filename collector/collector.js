#!/usr/bin/env node
// Private, short-lived adapter for installed Trae / WorkBuddy clients only.
// Configuration, network quotas for manual accounts and scheduling live in Rust.
'use strict';

// libmalloc has read the policy at launch. Only opt the short-lived
// Electron helper back in, leaving unrelated subprocesses unchanged.
const compactSampler = process.env.AQB_SAMPLER_ALLOCATOR === '1';
if (compactSampler) {
  delete process.env.MallocSpaceEfficient;
  delete process.env.AQB_SAMPLER_ALLOCATOR;
}

const fs = require('fs');
const os = require('os');
const path = require('path');
const { execFileSync, spawnSync } = require('child_process');
const crypto = require('crypto');
const { readTraeAuth } = require('./trae-crypto');

const HOME = os.homedir();
const CONFIG = { proxyHosts: [] };

const CURL_BIN = '/usr/bin/curl';
// -q 必须是 curl 的第一个参数（忽略用户的 .curlrc）。
// 配置全部走 stdin（-K -），Authorization / Cookie / API Key 因此不会出现在 argv 里。
const CURL_ARGS = Object.freeze(['-q', '-K', '-']);
// 代理挂掉后回退直连只对幂等请求开放；非幂等请求（POST）只有在“连接阶段就失败、
// 请求肯定没发出”的 curl 退出码下才允许换路重发，避免重复扣额/重复签到。
// 5/6/7 = 代理解析失败、主机解析失败、连接失败。
const IDEMPOTENT_METHODS = new Set(['GET', 'HEAD', 'OPTIONS']);
const SAFE_RETRY_EXIT_CODES = new Set([5, 6, 7]);
const HEADER_NAME_RE = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
// 这些环境变量会改写 curl 的配置/信任链，不传给子进程，统一使用系统信任库。
const CURL_ENV_DROP = ['CURL_HOME', 'CURL_CA_BUNDLE', 'CURL_CA_PATH', 'SSL_CERT_FILE', 'SSL_CERT_DIR'];
const CURL_ESCAPES = { '\\': '\\\\', '"': '\\"', '\t': '\\t', '\r': '\\r', '\n': '\\n', '\v': '\\v' };

let _proxy;
function systemProxy() {
  if (_proxy !== undefined) return _proxy;
  const configured = String(CONFIG.proxy || 'auto').trim() || 'auto';
  if (configured === 'off' || configured === 'none') return (_proxy = null);
  if (configured !== 'auto') return (_proxy = configured);
  if (process.env.AGENT_QUOTA_PROXY) return (_proxy = process.env.AGENT_QUOTA_PROXY);
  try {
    const out = execFileSync('scutil', ['--proxy'], { encoding: 'utf8' });
    const host = /HTTPSProxy\s*:\s*(\S+)/.exec(out)?.[1];
    const port = /HTTPSPort\s*:\s*(\d+)/.exec(out)?.[1];
    _proxy = host && port ? `http://${host}:${port}` : null;
  } catch {
    _proxy = null;
  }
  return _proxy;
}

function proxyFor(url) {
  const hosts = CONFIG.proxyHosts || [];
  try {
    const host = new URL(url).hostname;
    if (hosts.some((h) => host === h || host.endsWith('.' + h))) return systemProxy();
  } catch {}
  return null;
}

/** 拒绝 CR/LF 等控制字符，防止请求头被拆成多条或注入 curl 配置。 */
function assertHeader(name, value) {
  if (!HEADER_NAME_RE.test(name)) throw new Error('请求头名称不合法，已拒绝发送');
  if (
    value.includes('\r') ||
    value.includes('\n') ||
    value.includes('\0') ||
    /[\x01-\x08\x0b\x0c\x0e-\x1f\x7f]/.test(value)
  ) {
    throw new Error(`请求头 ${name} 含非法控制字符，已拒绝发送`);
  }
}

/** curl config 的双引号值：转义后写进 stdin，避免值里的引号/换行改写配置语法。 */
function curlConfigValue(value) {
  const text = String(value).replace(/[\\"\t\r\n\v]/g, (ch) => CURL_ESCAPES[ch]);
  return `"${text}"`;
}

function curlEnv() {
  const env = { ...process.env };
  for (const key of CURL_ENV_DROP) delete env[key];
  return env;
}

/** 生成单次 curl 调用的 stdin 配置（URL / 请求头 / body / 代理都在这里，不进 argv）。 */
function buildCurlConfig({
  url,
  method = 'GET',
  headers = {},
  body = null,
  proxy = null,
  forceDirect = false,
  timeout = 25,
}) {
  const target = new URL(url);
  if (target.protocol !== 'https:' && target.protocol !== 'http:') {
    throw new Error(`不支持的协议：${target.protocol}`);
  }
  const lines = [
    'silent',
    'show-error',
    'compressed',
    'globoff',
    `max-time = ${curlConfigValue(timeout)}`,
    `write-out = ${curlConfigValue('\n__AQB_STATUS__%{http_code}')}`,
    `url = ${curlConfigValue(url)}`,
  ];
  if (String(method).toUpperCase() !== 'GET') lines.push(`request = ${curlConfigValue(method)}`);
  if (proxy) lines.push(`proxy = ${curlConfigValue(proxy)}`);
  else if (forceDirect) lines.push(`noproxy = ${curlConfigValue('*')}`);
  for (const [name, value] of Object.entries(headers)) {
    if (value === undefined || value === null || value === '') continue;
    const text = String(value);
    assertHeader(name, text);
    lines.push(`header = ${curlConfigValue(`${name}: ${text}`)}`);
  }
  // data-raw：不当 @file 处理，body 内容原样发送。
  if (body !== null && body !== undefined) lines.push(`data-raw = ${curlConfigValue(body)}`);
  return lines.join('\n') + '\n';
}

/** 模糊失败（超时/连接被重置）时，非幂等请求不允许换代理/直连重发。 */
function canRetryAfterCurlFailure(method, exitCode) {
  const verb = String(method || 'GET').toUpperCase();
  if (IDEMPOTENT_METHODS.has(verb)) return true;
  return typeof exitCode === 'number' && SAFE_RETRY_EXIT_CODES.has(exitCode);
}

/** 用系统 curl 发请求：自动支持系统代理、TLS、gzip，避免 Node 代理配置的坑。 */
function http(url, opts = {}) {
  const { method = 'GET', headers = {}, body = null, timeout = 25 } = opts;
  const proxy = proxyFor(url);
  // 代理优先；代理挂掉/端口没开时再直连，避免换网络后一直超时。
  const candidates = proxy && !opts.singleAttempt ? [proxy, null] : [proxy];
  const host = new URL(url).hostname;

  let firstError = null;
  let lastError = null;
  for (let i = 0; i < candidates.length; i += 1) {
    const candidate = candidates[i];
    const config = buildCurlConfig({
      url,
      method,
      headers,
      body,
      proxy: candidate,
      forceDirect: candidate === null && Boolean(proxy),
      timeout,
    });

    let out;
    try {
      out = execFileSync(CURL_BIN, CURL_ARGS, {
        input: config,
        encoding: 'utf8',
        maxBuffer: 16 * 1024 * 1024,
        timeout: (timeout + 5) * 1000,
        env: curlEnv(),
        // stderr 显式走 pipe：curl 的错误行只进错误对象，不直接混进 App 日志。
        stdio: ['pipe', 'pipe', 'pipe'],
      });
    } catch (e) {
      const exitCode = typeof e.status === 'number' ? e.status : null;
      const msg = String(e.stderr || e.message || e).trim().split('\n')[0];
      const error = `网络请求失败（${host}）：${msg}`;
      if (!firstError) firstError = error;
      lastError = error;
      if (i + 1 < candidates.length && !canRetryAfterCurlFailure(method, exitCode)) {
        throw new Error(error);
      }
      continue;
    }
    const match = out.match(/__AQB_STATUS__(\d+)\s*$/);
    const status = match ? Number(match[1]) : 0;
    const text = match ? out.slice(0, match.index) : out;
    let json = null;
    try {
      json = JSON.parse(text);
    } catch {}
    return { status, text, json };
  }
  throw new Error(firstError || lastError || '网络请求失败');
}

function num(v) {
  return numStrict(v);
}

/** 比 num 更严格：null / undefined / 空串 / 布尔 / 对象都算“没有值”，不折算成 0。 */
function numStrict(value) {
  if (typeof value === 'number') return Number.isFinite(value) ? value : undefined;
  if (typeof value !== 'string') return undefined;
  const text = value.trim();
  if (!text) return undefined;
  const n = Number(text);
  return Number.isFinite(n) ? n : undefined;
}

function round(n, digits = 2) {
  const f = 10 ** digits;
  return Math.round(n * f) / f;
}

function fmtMoney(n, currency) {
  const symbol = currency === 'USD' ? '$' : currency === 'CNY' ? '¥' : '';
  return `${symbol}${round(n, 2).toFixed(2)}`;
}

function fmtReset(ts) {
  if (!ts) return '';
  const diff = Math.max(0, ts - Date.now());
  const totalMinutes = Math.floor(diff / 60000);
  if (totalMinutes < 1) return '即将重置';
  const days = Math.floor(totalMinutes / 1440);
  const hours = Math.floor((totalMinutes % 1440) / 60);
  const mins = totalMinutes % 60;
  if (days > 0) {
    if (hours === 0) return `${days} 天后重置`;
    return `${days} 天 ${hours} 小时后重置`;
  }
  if (hours > 0) {
    if (mins === 0) return `${hours} 小时后重置`;
    return `${hours} 小时 ${mins} 分钟后重置`;
  }
  return `${mins} 分钟后重置`;
}

function fmtDate(ts) {
  if (!ts) return '';
  const d = new Date(ts);
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  return `${d.getFullYear()}-${mm}-${dd}`;
}

function percentText(value) {
  if (value > 0 && value < 0.5) return '<1';
  if (value >= 99.5 && value < 100) return '>99';
  return String(Math.round(value));
}

function percentMetric(label, usedPercent, resetAt, extraDetail, windowSeconds) {
  const used = Math.min(100, Math.max(0, Number(usedPercent) || 0));
  const detailParts = [];
  if (extraDetail) detailParts.push(extraDetail);
  // 100% 未用量时上游会返回一个占位 reset_at；不要显示假倒计时。
  if (resetAt && used > 0) detailParts.push(fmtReset(resetAt));
  return {
    label,
    kind: 'percent',
    usedPercent: used,
    remainingPercent: Math.max(0, 100 - used),
    resetAt: resetAt || null,
    windowSeconds: windowSeconds || null,
    detail: detailParts.join(' · '),
  };
}

function creditMetric(label, value, currency, detail) {
  return {
    label,
    kind: 'credit',
    value: round(value, 2),
    currency: currency || '',
    headlineValue: currency ? fmtMoney(value, currency) : String(round(value, 2)),
    detail: detail || '',
  };
}

function textMetric(label, value, detail) {
  return { label, kind: 'text', value: String(value), headlineValue: String(value), detail: detail || '' };
}

function provider(id, name, status, metrics, extra = {}) {
  return { id, name, status, metrics, ...extra };
}

function unconfigured(id, name, message) {
  return provider(id, name, 'unconfigured', [], { detail: message, error: message });
}

function failed(id, name, message) {
  return provider(id, name, 'error', [], { detail: message, error: message });
}

function collectTrae(cfg) {
  let auth;
  try {
    auth = readTraeAuth(cfg.edition || 'cn');
  } catch (e) {
    return unconfigured('trae', 'Trae', e.message);
  }

  let res;
  try {
    res = http(`${auth.host}/trae/api/v2/pay/ide_user_ent_usage`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Cloud-IDE-JWT ${auth.token}`,
      },
      body: JSON.stringify({ require_usage: true, req_source: 1 }),
    });
  } catch (e) {
    return failed('trae', 'Trae', e.message);
  }
  if (res.status === 401 || res.status === 403) {
    return failed('trae', 'Trae', '登录态已过期，请打开 Trae 重新登录后刷新');
  }
  if (res.status !== 200 || !res.json) {
    return failed('trae', 'Trae', `额度接口返回 HTTP ${res.status}`);
  }

  let checkinCredits = null;
  let extraCredits = null;
  try {
    const creditRes = http(`${auth.host}/trae/api/v2/ug/checkin_credits/status`, {
      headers: { Authorization: `Cloud-IDE-JWT ${auth.token}` },
    });
    if (creditRes.status === 200 && creditRes.json) {
      checkinCredits = num(creditRes.json.credits);
      extraCredits = num(creditRes.json.extra_credits);
    }
  } catch {}

  const packs = Array.isArray(res.json.user_entitlement_pack_list)
    ? res.json.user_entitlement_pack_list
    : [];
  if (!packs.length) return failed('trae', 'Trae', '额度接口没有返回套餐');

  const summary = res.json.usage_summary || {};
  const totalCredits = num(summary.total_amount);
  const consumedCredits = num(summary.consumed_amount);
  const remainingCredits = totalCredits != null && consumedCredits != null
    ? Math.max(0, totalCredits - consumedCredits)
    : null;

  const metrics = [];
  const badges = [];
  let soonestExpiry = null;
  let hasQuota = false;

  for (const pack of packs) {
    const base = pack.entitlement_base_info || {};
    const quota = base.quota || {};
    const usage = pack.usage || {};
    const endTime = num(base.end_time) ? num(base.end_time) * 1000 : null;
    if (endTime && (!soonestExpiry || endTime < soonestExpiry)) soonestExpiry = endTime;

    const pairs = [
      ['快速请求', 'premium_model_fast_request_limit', 'premium_model_fast_request_usage'],
      ['慢速请求', 'premium_model_slow_request_limit', 'premium_model_slow_request_usage'],
      ['基础用量', 'basic_usage_limit', 'basic_usage_amount'],
    ];
    for (const [label, limitKey, usedKey] of pairs) {
      const limit = num(quota[limitKey]) ?? 0;
      const used = num(usage[usedKey]);
      if (limit > 0 && used !== undefined) {
        hasQuota = true;
        metrics.push(
          percentMetric(label, (used / limit) * 100, null, `剩余 ${Math.max(0, limit - used)} / ${limit} 次`)
        );
      }
    }
  }

  if (remainingCredits != null && totalCredits > 0) {
    metrics.push(creditMetric(
      '积分',
      round(remainingCredits, 2),
      '',
      `已用 ${round(consumedCredits, 2)} / ${round(totalCredits, 2)}`
    ));
  }

  const planName = packs.map((p) => p.display_desc).filter(Boolean).join(' / ');
  if (!hasQuota) {
    if (remainingCredits != null && totalCredits > 0) {
      return provider('trae', 'Trae', 'ok', metrics, {
        account: auth.userId,
        headline: String(round(remainingCredits, 2)),
        detail: '积分余额',
        consumed: consumedCredits,
      });
    }
    if (checkinCredits != null) {
      const note = (extraCredits ? `签到积分 · 额外 +${extraCredits}` : '签到积分')
        + (soonestExpiry ? ` · ${fmtDate(soonestExpiry)} 到期` : '');
      metrics.push(creditMetric('积分', checkinCredits, '', note));
      return provider('trae', 'Trae', 'ok', metrics, {
        account: auth.userId,
        headline: String(checkinCredits),
        detail: '积分余额',
      });
    }
    metrics.push(textMetric('积分', '未返回积分', soonestExpiry ? `免费版 · ${fmtDate(soonestExpiry)} 到期` : '免费版'));
    badges.push('');
    return provider('trae', 'Trae', 'warn', metrics, {
      account: auth.userId,
      headline: planName || '免费',
      detail: '免费版' + (soonestExpiry ? ` · ${fmtDate(soonestExpiry)} 到期` : ''),
    });
  }

  const percent = metrics.find((m) => m.kind === 'percent');
  return provider('trae', 'Trae', 'ok', metrics, {
    account: auth.userId,
    headline: percent ? `${percentText(percent.remainingPercent)}%` : '',
    detail: planName || 'Trae 套餐额度',
    consumed: consumedCredits,
  });
}

// ---------------------------------------------------------------- WorkBuddy


function discoverWorkBuddyToken() {
  let files = [];
  try {
    files = fs
      .readdirSync(WB_AUTH_DIR)
      .filter((f) => f.endsWith('.info'))
      .map((f) => ({ f, mtime: fs.statSync(path.join(WB_AUTH_DIR, f)).mtimeMs }))
      .sort((a, b) => b.mtime - a.mtime);
  } catch {
    return null;
  }
  for (const { f } of files) {
    let raw;
    try {
      raw = JSON.parse(fs.readFileSync(path.join(WB_AUTH_DIR, f), 'utf8'));
    } catch {
      continue;
    }
    const candidates = [
      raw?.auth?.accessToken,
      raw?.account?.accessToken,
      ...(Array.isArray(raw?.accounts) ? raw.accounts.map((a) => a?.accessToken) : []),
    ];
    const token = candidates.find((t) => typeof t === 'string' && t.length > 20);
    if (!token) continue;
    return {
      token,
      uid: String(raw?.account?.uid || raw?.uid || ''),
      name: String(raw?.account?.nickname || ''),
      file: f,
    };
  }
  return null;
}


// ---------------------------------------------------------------- WorkBuddy 本机密钥

const WB_AUTH_DIR = path.join(
  HOME,
  'Library',
  'Application Support',
  'CodeBuddyExtension',
  'Data',
  'Public',
  'auth'
);
const WB_ELECTRON_CANDIDATES = [
  '/Applications/WorkBuddy.app/Contents/MacOS/Electron',
  path.join(process.env.HOME || '', 'Applications/WorkBuddy.app/Contents/MacOS/Electron'),
];

function encodeU32(value) {
  const buffer = Buffer.allocUnsafe(4);
  buffer.writeUInt32BE(value);
  return buffer;
}

function lengthPrefixed(value) {
  const buffer = Buffer.from(value, 'utf8');
  return Buffer.concat([encodeU32(buffer.length), buffer]);
}

function workbuddyAad(keyId, suite, framing) {
  const framingName = framing === 'file' ? 'WBEF1' : 'WBEV1';
  const framingByte = framing === 'file' ? 1 : 2;
  return Buffer.concat([
    Buffer.from('WB-AAD\0', 'ascii'),
    Buffer.from([1]),
    lengthPrefixed(framingName),
    lengthPrefixed('sym-v1'),
    encodeU32(suite),
    lengthPrefixed(keyId),
    Buffer.from([framingByte]),
    Buffer.from([0]),
    Buffer.from([0]),
  ]);
}

function openWorkbuddyEnvelope(envelope, key, framing) {
  const parsed = JSON.parse(Buffer.from(envelope, 'base64').toString('utf8'));
  const keyId = crypto.createHash('sha256').update(key).digest('hex').slice(0, 16);
  if (parsed.keyId !== keyId) throw new Error('key id mismatch');
  const decipher = crypto.createDecipheriv(
    'aes-256-gcm',
    key,
    Buffer.from(parsed.nonce, 'base64'),
    { authTagLength: 16 }
  );
  decipher.setAAD(workbuddyAad(parsed.keyId, parsed.suite, framing));
  decipher.setAuthTag(Buffer.from(parsed.authTag, 'base64'));
  return Buffer.concat([
    decipher.update(Buffer.from(parsed.ciphertext, 'base64')),
    decipher.final(),
  ]);
}

function workBuddyStage(args) {
  if (args.includes('--checkin')) return 'direct';
  if (args.includes('--resume-workbuddy')) return 'resume';
  return args.includes('--defer-workbuddy') ? 'defer' : 'direct';
}

function probeWorkBuddyKey() {
  const helper = path.join(__dirname, 'workbuddy-key');
  if (!fs.existsSync(helper)) return null;
  const electron = WB_ELECTRON_CANDIDATES.find((candidate) => fs.existsSync(candidate));
  if (!electron) return null;
  // The app can run the small helper between Node lifetimes. Only yield here,
  // after the original eligibility checks and before any provider request.
  const stage = workBuddyStage(process.argv);
  if (stage === 'defer') process.exit(75);
  const env = { ...process.env, ELECTRON_RUN_AS_NODE: '1' };
  if (compactSampler) env.MallocSpaceEfficient = '1';
  let result;
  try {
    result = stage === 'resume' ? { stdout: fs.readFileSync(0, 'utf8') } : spawnSync(electron, [helper], {
      timeout: 15000,
      encoding: 'utf8',
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
  } catch {
    return null;
  }
  const output = String(result.stdout || '');
  const match = output.match(/AQBKEY:(\{[\s\S]*\})/);
  if (!match) return null;
  try {
    const payload = JSON.parse(match[1]);
    const raw = Buffer.from(payload.atRestSecretKey || '', 'base64');
    if (raw.length !== 32) return null;
    return payload.atRestSecretKey;
  } catch (e) {
    return null;
  }
}

function latestWorkBuddySnapshot() {
  try {
    const files = fs
      .readdirSync(WB_AUTH_DIR)
      .filter((f) => f.endsWith('.info'))
      .map((f) => ({ f, mtime: fs.statSync(path.join(WB_AUTH_DIR, f)).mtimeMs }))
      .sort((a, b) => b.mtime - a.mtime);
    for (const { f } of files) {
      try {
        const raw = JSON.parse(fs.readFileSync(path.join(WB_AUTH_DIR, f), 'utf8'));
        if (raw?.auth?.accessToken?.envelope && raw?.account?.uid) return raw;
      } catch {}
    }
  } catch {}
  return null;
}

function workBuddyAutoCredential() {
  const snapshot = latestWorkBuddySnapshot();
  if (!snapshot) return null;
  const tryDecrypt = (secret) => {
    if (!secret) return null;
    try {
      const key = crypto.createHash('sha256').update(secret, 'utf8').digest();
      const token = openWorkbuddyEnvelope(snapshot.auth.accessToken.envelope, key, 'field')
        .toString('utf8')
        .trim();
      if (!token || token.length < 40) return null;
      return { token, uid: String(snapshot.account.uid || '') };
    } catch (e) {
      return null;
    }
  };
  return tryDecrypt(probeWorkBuddyKey());
}

function collectWorkBuddy() {
  let token = '';
  let uid = '';
  let source = 'auto';
  if (!token) {
    const auto = workBuddyAutoCredential();
    if (auto) {
      token = auto.token;
      uid = auto.uid;
      source = 'auto';
    }
  }
  if (!token) {
    const found = discoverWorkBuddyToken();
    if (found) {
      token = found.token;
      uid = uid || found.uid;
      source = found.file;
    }
  }
  if (!token) return unconfigured('workbuddy', 'WorkBuddy', '请先登录本机客户端');
  const headers = {
    'X-User-Id': uid,
    'X-Client-Platform': 'web',
    Accept: 'application/json, text/plain, */*',
    'Content-Type': 'application/json',
    Origin: 'https://www.workbuddy.cn',
    Referer: 'https://www.workbuddy.cn/profile/plans-usage',
  };
  if (token) headers.Authorization = `Bearer ${token}`;

  const res = http('https://www.workbuddy.cn/billing/meter/get-user-resource-summary', {
    method: 'POST',
    headers,
    body: '{}',
  });
  const code = res.json?.code;
  if (res.status === 401 || res.status === 403 || code === 10085) {
    const hint = '请在 WorkBuddy 客户端重新登录';
    return failed('workbuddy', 'WorkBuddy', hint);
  }
  if (res.status !== 200 || !res.json) {
    return failed('workbuddy', 'WorkBuddy', `积分接口返回 HTTP ${res.status}`);
  }

  const packages =
    res.json?.data?.Packages ||
    res.json?.data?.data?.Packages ||
    res.json?.data?.packages ||
    res.json?.data?.data?.packages ||
    [];
  if (!Array.isArray(packages) || !packages.length) {
    const msg = res.json?.msg || res.json?.message || '积分接口没有返回套餐明细';
    return failed('workbuddy', 'WorkBuddy', msg);
  }

  return workBuddyQuota(packages, uid, source);
}

// Match the native WorkBuddy reader. The first non-null field wins, even
// when malformed. A rounded fallback must not replace a bad precise value.
function packageValue(pkg, keys) {
  for (const key of keys) if (pkg?.[key] != null) return pkg[key];
}

function packageNumber(value) {
  if (typeof value === 'string' && !/^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i.test(value.trim())) return;
  const n = num(value);
  if (Math.abs(n) <= Number.MAX_SAFE_INTEGER) return n;
}

function packageExpiry(value) {
  const n = packageNumber(value);
  if (n !== undefined) return n > 0 ? Math.trunc(n < 1e12 ? n * 1000 : n) : null;
  if (typeof value !== 'string' || !/^\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)$/i.test(value)) return null;
  const ms = Date.parse(value);
  return Number.isFinite(ms) ? ms : null;
}

function workBuddyQuota(packages, uid, source) {
  const totalKeys = ['CycleCapacitySizePrecise', 'CycleCapacitySize', 'CycleTotalCapacity', 'CapacitySizePrecise', 'CapacitySize'];
  const remainKeys = ['CycleCapacityRemainPrecise', 'CycleCapacityRemain', 'CycleRemainCapacity', 'CapacityRemainPrecise', 'CapacityRemain'];
  let total = 0;
  let remaining = 0;
  let current = false;
  let soonest = null;
  const nowMs = Date.now();
  for (const p of packages) {
    const ts = packageExpiry(packageValue(p, ['ExpireTime', 'expireTime', 'ExpiredTime']));
    if (ts !== null && ts <= nowMs) continue;
    current = true;
    const t = packageNumber(packageValue(p, totalKeys));
    const r = packageNumber(packageValue(p, remainKeys));
    if (r === undefined || r < 0 || remaining + r > Number.MAX_SAFE_INTEGER) {
      return failed('workbuddy', 'WorkBuddy', '套餐未返回有效剩余积分');
    }
    if (total !== undefined) {
      total = t !== undefined && t >= r && total + t <= Number.MAX_SAFE_INTEGER ? total + t : undefined;
    }
    remaining += r;
    if (r > 0 && ts && (!soonest || ts < soonest)) soonest = ts;
  }
  // A fully expired package list is not a zero consumption baseline.
  if (!current) total = undefined;

  const metrics = [
    creditMetric('剩余积分', Math.floor(remaining), '', `${total === undefined ? "" : "共 " + round(total, 0)}${soonest ? ` · 最近到期 ${fmtDate(soonest)}` : ''}`),
  ];
  return provider('workbuddy', 'WorkBuddy', remaining > 0 ? 'ok' : 'warn', metrics, {
    account: uid,
    headline: `${Math.floor(remaining)}`,
    detail: 'WorkBuddy 积分',
    balance: remaining,
    packageExpiresAt: soonest ?? undefined,
    consumed: total === undefined ? undefined : total - remaining,
  });
}

// Ask the parent only after an explicit eligible status. These are anonymous
// pipes, not a second command or an extra network call. EOF always cancels.
function requestPermit() {
  try {
    if (!fs.fstatSync(0).isFIFO() || !fs.fstatSync(1).isFIFO()) return false;
    if (fs.writeSync(1, '?') !== 1) return false;
    const permit = Buffer.alloc(1);
    return fs.readSync(0, permit, 0, 1, null) === 1 && permit[0] === 0x59; // Y
  } catch { return false; }
}

function checkinTrae(cfg) {
  let auth;
  try {
    auth = readTraeAuth(cfg.edition || 'cn');
  } catch (e) {
    return { provider: 'trae', status: 'failed', message: e.message || '未找到 Trae 登录态' };
  }
  // x-device-id 必须是客户端真实注册过的设备号；自己 hash 的号会稳定返回 9074。
  const deviceId = auth.deviceId;
  if (!deviceId) {
    return {
      provider: 'trae',
      status: 'failed',
      message: '未找到 Trae 设备号，请先打开 Trae 登录一次',
    };
  }
  const headers = {
    'Content-Type': 'application/json',
    Authorization: `Cloud-IDE-JWT ${auth.token}`,
    'X-User-Region': 'CN',
    'User-Agent': 'Trae/2.1.0',
    'x-device-id': deviceId,
    'x-device-type': 'Windows',
    'x-os-version': '10.0.19045',
    'x-app-version': '2.1.0',
  };
  const request = (endpoint, body) => http(`${auth.host}${endpoint}`, {
    method: 'POST',
    headers,
    body: JSON.stringify(body || {}),
  });

  let status;
  try {
    status = request('/trae/api/v2/ug/checkin_credits/status', { req_source: 1 });
  } catch (e) {
    return { provider: 'trae', status: 'failed', message: e.message };
  }
  if (status?.status === 401 || status?.status === 403) {
    return { provider: 'trae', status: 'failed', message: '登录态已失效，请打开 Trae 重新登录' };
  }
  const unclear = { provider: 'trae', status: 'failed', message: '未能确认签到状态，未发起领取' };
  if (status?.status !== 200 || !status.json || typeof status.json !== 'object' ||
      Array.isArray(status.json) || (Object.hasOwn(status.json, 'code') && status.json.code !== 0)) {
    return unclear;
  }
  const flags = ['checked_in', 'did_checked_in'].filter(key => Object.hasOwn(status.json, key));
  if (flags.some(key => status.json[key] === true)) {
    return {
      provider: 'trae',
      status: 'already',
      message: '今日已签到',
    };
  }
  if (status.json.enable === false) {
    return { provider: 'trae', status: 'inactive', message: '当前未开放签到' };
  }
  if (!flags.length || flags.some(key => status.json[key] !== false) ||
      (Object.hasOwn(status.json, 'enable') && status.json.enable !== true)) {
    return unclear;
  }

  if (!requestPermit()) return { provider: 'trae', status: 'failed', message: '未获领取许可' };
  let claim;
  try {
    claim = request('/trae/api/v2/ug/checkin_credits/claim', { req_source: 1 });
  } catch (e) {
    return { provider: 'trae', status: 'failed', message: e.message };
  }
  if (claim?.status !== 200 || !Number.isInteger(claim.json?.code)) {
    return { provider: 'trae', status: 'failed', message: '未确认到账，请在官方客户端核对' };
  }
  const code = claim.json.code;
  if (code === 9095) {
    return { provider: 'trae', status: 'already', message: '今日已签到' };
  }
  if (code !== 0) {
    const hint = code === 9074
      ? '设备号未注册（9074），请先打开 Trae 登录一次后重试'
      : `领取失败 code=${code ?? claim.status}`;
    return { provider: 'trae', status: 'failed', message: hint };
  }
  const points = num(claim.json?.data?.points);
  return {
    provider: 'trae',
    status: 'ok',
    message: '签到成功',
    points: points ?? null,
  };
}

function checkinWorkBuddy() {
  let token = '';
  try {
    const auto = workBuddyAutoCredential();
    if (auto) token = auto.token;
  } catch {}
  if (!token) {
    return { provider: 'workbuddy', status: 'failed', message: '未找到 WorkBuddy 登录态' };
  }
  const headers = {
    'Content-Type': 'application/json',
    Authorization: `Bearer ${token}`,
    'User-Agent': 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15',
    Origin: 'https://www.codebuddy.cn',
    Referer: 'https://www.codebuddy.cn/',
  };
  const request = (endpoint, body) => http(`https://www.codebuddy.cn/v2/billing/meter/${endpoint}`, {
    method: 'POST',
    headers,
    body: JSON.stringify(body || {}),
  });

  let status;
  try {
    status = request('checkin-activity-status', {});
  } catch (e) {
    return { provider: 'workbuddy', status: 'failed', message: e.message };
  }
  if (status?.status === 401 || status?.status === 403) {
    return { provider: 'workbuddy', status: 'failed', message: '登录态已失效，请打开 WorkBuddy 重新登录' };
  }
  const unclear = { provider: 'workbuddy', status: 'failed', message: '未能确认签到状态，未发起领取' };
  const data = status?.json?.data;
  if (status?.status !== 200 || !data || typeof data !== 'object' || Array.isArray(data) ||
      (Object.hasOwn(status.json, 'code') && status.json.code !== 0)) {
    return unclear;
  }
  if (data.today_checked_in === true) {
    return {
      provider: 'workbuddy',
      status: 'already',
      message: '今日已签到',
      points: num(data.today_credit) ?? null,
      streak: num(data.streak_days) ?? null,
    };
  }
  if (data.active === false) {
    return { provider: 'workbuddy', status: 'inactive', message: '当前未开放签到活动' };
  }
  if (data.today_checked_in !== false || (Object.hasOwn(data, 'active') && data.active !== true)) {
    return unclear;
  }

  if (!requestPermit()) return { provider: 'workbuddy', status: 'failed', message: '未获领取许可' };
  let claim;
  try {
    claim = request('daily-checkin', {});
  } catch (e) {
    return { provider: 'workbuddy', status: 'failed', message: e.message };
  }
  if (claim?.status !== 200 || !Number.isInteger(claim.json?.code)) {
    return { provider: 'workbuddy', status: 'failed', message: '未确认到账，请在官方客户端核对' };
  }
  const code = claim.json.code;
  if (code === 10001) {
    return { provider: 'workbuddy', status: 'already', message: '今日已签到' };
  }
  if (code !== 0) {
    return {
      provider: 'workbuddy',
      status: 'failed',
      message: `领取失败 code=${code ?? claim.status}`,
    };
  }
  const claimed = claim.json?.data || {};
  return {
    provider: 'workbuddy',
    status: 'ok',
    message: '签到成功',
    points: num(claimed.today_credit) ?? null,
    streak: num(claimed.streak_days) ?? null,
  };
}

function collectInOrder(adapters, collect) {
  const first = adapters.findIndex(([id]) => id === 'workbuddy');
  const results = new Array(adapters.length);
  if (first >= 0) results[first] = collect(...adapters[first]);
  adapters.forEach(([id, fn], index) => {
    if (index !== first) results[index] = collect(id, fn);
  });
  return results;
}


function request(args, selector) {
  const only = args.find(arg => arg.startsWith('--only='));
  if (!only || args.length > 2 || !selector) return;
  const ids = only.slice(7).split(',');
  if (!ids.every(id => id === 'trae' || id === 'workbuddy') || new Set(ids).size !== ids.length) return;
  const flags = args.filter(arg => arg !== only);
  if (flags.length !== args.length - 1) return;
  const mode = flags[0];
  if (mode === '--checkin') {
    if (ids.length !== 1) return;
  } else if (mode !== undefined && (!ids.includes('workbuddy') ||
      !['--defer-workbuddy','--resume-workbuddy'].includes(mode))) return;
  // Accept only the disposable selector emitted by providers/src/client.rs.
  // No application preferences or login data are passed across this boundary.
  try {
    const info = fs.lstatSync(selector);
    if (!info.isFile() || info.size > 4096 || path.basename(selector) !== 'config.json' ||
        !path.basename(path.dirname(selector)).startsWith('aqb-client-')) return;
    const value = JSON.parse(fs.readFileSync(selector,'utf8'));
    const p = value.providers;
    if (value.serviceStatusEnabled !== false || Object.keys(value).length !== 2 ||
        Object.keys(p).length !== 2 || p.trae.enabled !== true || p.workbuddy.enabled !== true ||
        Object.keys(p.trae).length !== 2 || Object.keys(p.workbuddy).length !== 1 ||
        !['cn','solo','sg','solo-sg'].includes(p.trae.edition)) return;
    return {ids, providers: p, checkin: mode === '--checkin'};
  } catch { return; }
}

function main() {
  const input = request(process.argv.slice(2), process.env.AGENT_QUOTA_CONFIG);
  if (!input) { process.exitCode = 2; return; }
  const {ids, providers, checkin} = input;
  const sampledAt = new Date().toISOString();
  let output;
  if (checkin) {
    const id = ids[0];
    const run = id === 'trae' ? checkinTrae : checkinWorkBuddy;
    let row;
    try { row = run(providers[id]); }
    catch { row = {provider:id, status:'failed'}; }
    output = { results: [row] };
  } else {
    const handlers = {trae: collectTrae, workbuddy: collectWorkBuddy};
    const rows = collectInOrder(ids.map(id => [id, handlers[id]]), (id, run) => {
      try { return {...run(providers[id]), sampledAt}; }
      catch { return {id, status:'error', metrics:[], sampledAt}; }
    });
    output = { providers: rows };
  }
  process.stdout.write(JSON.stringify({schema: 1, updatedAt: new Date().toISOString(), ...output}) + '\n');
}

if (require.main === module) main();
module.exports = { creditMetric, workBuddyQuota, collectInOrder, workBuddyStage, request };
