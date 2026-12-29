'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { execFileSync } = require('node:child_process');
const { readChromeCookiesForHost, parseServiceStatus } = require('../collector/collector.js');

function makeChromeCookie(value, password = 'test-password') {
  const key = crypto.pbkdf2Sync(password, 'saltysalt', 1003, 16, 'sha1');
  const iv = Buffer.alloc(16, 0x20);
  const cipher = crypto.createCipheriv('aes-128-cbc', key, iv);
  const body = Buffer.concat([cipher.update(value, 'utf8'), cipher.final()]);
  return Buffer.concat([Buffer.from('v10'), body]);
}

test('Chrome v10 cookie decryption and host filtering', t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aqb-cookie-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const db = path.join(dir, 'Cookies');
  const blob = makeChromeCookie('abc123');
  execFileSync('/usr/bin/sqlite3', [db], {
    input: `CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB, path TEXT, expires_utc INTEGER);
      INSERT INTO cookies VALUES ('.opencode.ai', '__Host-console_session', '', x'${blob.toString('hex')}', '/', 0);
      INSERT INTO cookies VALUES ('.evil.example', 'secret', '', x'${blob.toString('hex')}', '/', 0);`,
  });
  const result = readChromeCookiesForHost('opencode.ai', { databasePath: db, password: 'test-password' });
  assert.match(result.header, /__Host-console_session=abc123/);
  assert.doesNotMatch(result.header, /secret/);
  const wrong = readChromeCookiesForHost('opencode.ai', { databasePath: db, password: 'wrong' });
  assert.equal(wrong.header, '');
});

test('status parsers map statuspage/opencode/flashduty', () => {
  assert.deepEqual(parseServiceStatus('codex', { status: { indicator: 'minor', description: 'Degraded' } }).serviceStatus, 'degraded');
  assert.deepEqual(parseServiceStatus('opencode', { status: 'operational' }).serviceStatus, 'ok');
  assert.deepEqual(parseServiceStatus('deepseek', { overall: { status: 'partial_outage' } }).serviceStatus, 'outage');
});

test('Doubao distinguishes unavailable data from an observed zero', () => {
  const { doubaoNumber } = require('../collector/collector.js');
  for (const value of [undefined, null, '', ' ', [], {}, true, '1,2', '0x8', Infinity]) {
    assert.equal(doubaoNumber(value), undefined);
  }
  assert.equal(doubaoNumber(0), 0);
  assert.equal(doubaoNumber('5,432'), 5432);
});

test('OpenCode totals exclude future events and accept both cache layouts once', t => {
  const { openCodeCostSummary } = require('../collector/collector.js');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aqb-cost-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const db = path.join(dir, 'usage.db');
  const now = Date.now();
  execFileSync('/usr/bin/sqlite3', [db], { input: `
    CREATE TABLE session_message(type TEXT, time_created INTEGER, data TEXT);
    INSERT INTO session_message VALUES
      ('assistant', ${now}, '{"cost":2,"tokens":{"cacheRead":80,"cacheWrite":20}}'),
      ('assistant', ${now}, '{"cost":1,"tokens":{"cache":{"read":4},"cacheRead":4}}'),
      ('assistant', ${now + 86400000}, '{"cost":6}');` });
  const r = openCodeCostSummary({ databasePath: db });
  assert.deepEqual([r.today, r.last7Days, r.tokens.today.cacheRead, r.tokens.today.cacheWrite], [3, 3, 84, 20]);
});

test('malformed currency is contained in the provider result', () => {
  const { deepseekResult } = require('../collector/collector.js');
  assert.equal(deepseekResult({ balance_infos: [{ currency: 9, total_balance: '23' }] }).status, 'error');
});

test('credit readout retains fractional points without padding integers', () => {
  const { creditMetric } = require('../collector/collector.js');
  const fractional = creditMetric('积分', 3600 - 1171.98, '', '');
  assert.equal(fractional.value, 2428.02);
  assert.equal(fractional.headlineValue, '2428.02');
  assert.equal(creditMetric('积分', 3503, '', '').headlineValue, '3503');
});

test('scheduled check-in avoids Node for completed, disabled or early runs and delegates malformed values', { skip: process.platform !== 'darwin' }, () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'quota-schedule-'));
  try {
    const config = path.join(home, 'config.json');
    const script = path.join(__dirname, '../Resources/checkin-background.sh');
    fs.writeFileSync(path.join(home, 'node'), '#!/bin/sh\necho invoked\n', { mode: 0o700 });
    const run = (checkin) => {
      fs.writeFileSync(config, JSON.stringify({ checkin }));
      return execFileSync('/bin/zsh', [script], {
        env: { HOME: home, PATH: home + ':/usr/bin:/bin', AGENT_QUOTA_CONFIG: config },
        encoding: 'utf8'
      }).trim();
    };
    const now = new Date();
    const today = [now.getFullYear(), now.getMonth() + 1, now.getDate()].map(v => String(v).padStart(2, '0')).join('-');
    assert.equal(run({ auto: false }), '');
    assert.equal(run({ lastDate: today }), '');
    if (now.getHours() < 23) assert.equal(run({ hour: 23 }), '');
    assert.equal(run({ hour: 0 }), 'invoked');
    assert.equal(run({ auto: 'false', hour: 'bad' }), 'invoked');
  } finally {
    fs.rmSync(home, { recursive: true, force: true });
  }
});

test('sampler allocator stays local without removing an independent caller setting', () => {
  const script = `
    require('./collector/collector.js');
    process.stdout.write(JSON.stringify([process.env.MallocSpaceEfficient, process.env.AQB_SAMPLER_ALLOCATOR]));
  `;
  for (const marker of ['1', undefined]) {
    const env = { ...process.env, MallocSpaceEfficient: '1' };
    if (marker) env.AQB_SAMPLER_ALLOCATOR = marker;
    else delete env.AQB_SAMPLER_ALLOCATOR;
    const output = execFileSync(process.execPath, ['-e', script], { cwd: path.join(__dirname, '..'), env });
    assert.deepEqual(JSON.parse(output), [marker ? null : '1', null]);
  }
});

test('helper runs before other adapters without reordering output or repeating a collector', () => {
  const { collectInOrder } = require('../collector/collector.js');
  for (const ids of [[], ['local'], ['workbuddy'], ['a','workbuddy','b','local']]) {
    const calls = [];
    const results = collectInOrder(ids.map(id => [id, () => calls.push(id)]), (id, run) => {
      run();
      return { id };
    });
    assert.deepEqual(results.map(r => r.id), ids);
    assert.deepEqual(calls, ids.includes('workbuddy') ? ['workbuddy', ...ids.filter(x => x !== 'workbuddy')] : ids);
  }
});

test('collector preserves disabled rows and filters before scheduling the helper', (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aqb-disabled-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const ids = ['claude', 'codex', 'deepseek', 'opencode', 'trae', 'workbuddy', 'doubao'];
  const config = path.join(root, 'config.json');
  fs.writeFileSync(config, JSON.stringify({
    providers: Object.fromEntries(ids.map(id => [id, { enabled: false, selectionRevision: id }])),
  }));
  const run = (...args) => {
    const output = execFileSync(process.execPath, [path.resolve(__dirname, '../collector/collector.js'), ...args], {
      env: { HOME: root, AGENT_QUOTA_CONFIG: config, AQB_SAMPLER_ALLOCATOR: '1' },
    });
    const snapshot = JSON.parse(output);
    assert.equal(snapshot.schema, 1);
    for (const item of snapshot.providers) {
      assert.equal(item.status, 'disabled');
      assert.equal(item.selectionRevision, item.id);
    }
    return snapshot.providers.map(item => item.id);
  };
  assert.deepEqual(run(), ids);
  assert.deepEqual(run('--defer-workbuddy'), ids);
  assert.deepEqual(run('--defer-workbuddy', '--only=codex'), ['codex']);
  assert.deepEqual(run('--only=workbuddy,doubao,codex', '--skip-doubao'), ['codex', 'workbuddy']);
  assert.deepEqual(run('--only=codex,codex,invalid'), ['codex']);
  assert.deepEqual(run('--only=invalid'), []);
});

test('only app sampling can request a single WorkBuddy handoff', () => {
  const { workBuddyStage } = require('../collector/collector.js');
  assert.equal(workBuddyStage([]), 'direct');
  assert.equal(workBuddyStage(['--defer-workbuddy']), 'defer');
  assert.equal(workBuddyStage(['--resume-workbuddy']), 'resume');
  assert.equal(workBuddyStage(['--defer-workbuddy', '--resume-workbuddy']), 'resume');
  for (const other of ['--verify-stdin', '--checkin']) {
    for (const flag of ['--defer-workbuddy', '--resume-workbuddy']) {
      assert.equal(workBuddyStage([other, flag]), 'direct');
    }
  }
});
