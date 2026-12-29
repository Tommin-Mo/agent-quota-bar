'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const { execFileSync } = require('node:child_process');
const { doubaoDue, doubaoDaily } = require('../collector/collector.js');

const now = Date.parse('2026-12-30T01:00:00Z');
const options = { enabled: true, start: '2026-12-30' };
const settings = { checkin: { hour: 9, doubao: options }, providers: { doubao: { cookie: 'example' } } };
function row(signed, state = signed ? 3 : 1) {
  return { task_kind: 'daily_signin', task_status: state, daily_checkin: { checked_in_today: signed } };
}
function reply(...tasks) { return { status: 200, json: { code: 0, data: { tasks } } }; }
function simulate(replies, allowed = true) {
  const calls = [];
  const result = doubaoDaily((route) => {
    calls.push(route);
    const next = replies.shift();
    if (next instanceof Error) throw next;
    return next;
  }, () => allowed, () => {});
  return { calls, result };
}

test('Doubao is explicit, independent of other check-ins and starts on the next Beijing day', () => {
  assert.equal(doubaoDue(settings, now), '2026-12-30');
  assert.equal(doubaoDue(settings, now - 1), null);
  assert.equal(doubaoDue({ ...settings, providers: { doubao: { cookie: 'other', quotaRevision: 'changed' } } }, now), null);
  assert.equal(doubaoDue(settings, now - 86400000), null);
  assert.equal(doubaoDue({ ...settings, checkin: { ...settings.checkin, auto: false, lastDate: '2026-12-30' } }, now), '2026-12-30');
  for (const opts of [undefined, {}, { ...options, enabled: 'true' }, { ...options, start: 'bad' },
    { ...options, date: '2026-12-30' }, { ...options, date: '2026-12-31' }]) {
    assert.equal(doubaoDue({ ...settings, checkin: { hour: 9, doubao: opts } }, now), null);
  }
  for (const hour of [-1, 24, 5.1, '9']) assert.equal(doubaoDue({ ...settings, checkin: { hour, doubao: options } }, now), null);
  for (const doubao of [{ enabled: false, cookie: 'example' }, {}, { cookie: ' ' }, { cookie: 'a\nb' }]) {
    assert.equal(doubaoDue({ ...settings, providers: { doubao } }, now), null);
  }
});

test('no action on missing, contradictory, ambiguous or signed state', () => {
  for (const input of [null, reply(), reply(row(false), row(false)), reply(row('false')), reply(row(false, 3)),
    reply(row(false, 99)), { status: 302 }, { status: 200, json: { code: 1 } }, new Error('no network')]) {
    assert.deepEqual(simulate([input]).calls, ['detail']);
  }
  assert.deepEqual(simulate([reply(row(true))]), { calls: ['detail'], result: 'already' });
  assert.deepEqual(simulate([reply(row(false))], false).calls, ['detail']);
});

test('one write only and independent confirmation, including ambiguous replies', () => {
  const before = reply(row(false)), after = reply(row(true));
  assert.deepEqual(simulate([before, reply(), after]), { calls: ['detail', 'claim', 'detail'], result: 'confirmed' });
  assert.equal(simulate([before, { status: 200, json: { code: 12 } }, before]).result, 'rejected');
  for (const response of [new Error('timeout'), reply(), { status: 504 }, { status: 200 }]) {
    const check = simulate([before, response, reply(row(false))]);
    assert.equal(check.result, 'unconfirmed');
    assert.deepEqual(check.calls, ['detail', 'claim', 'detail']);
  }
});

test('installed scheduler skips Node before the start date or after a reservation, independently of Trae', {skip:process.platform !== 'darwin'}, () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'aqb-scheduled-'));
  try {
    const file = path.join(home, 'config.json');
    const script = path.join(__dirname, '../Resources/checkin-background.sh');
    fs.writeFileSync(path.join(home,'node'), '#!/bin/sh\necho invoked\n', {mode:0o700});
    function run(opts) {
      fs.writeFileSync(file, JSON.stringify({checkin: {auto:false, hour:0, doubao:opts}}));
      return execFileSync('/bin/zsh', [script], {env: {HOME:home,PATH:home+':/usr/bin:/bin',AGENT_QUOTA_CONFIG:file}, encoding:'utf8'}).trim();
    }
    assert.equal(run({enabled:true, start:'2000-01-01'}), 'invoked');
    assert.equal(run({enabled:true, start:'2999-01-01'}), '');
    assert.equal(run({enabled:true, start:'2000-01-01',date:'2999-01-01'}), '');
  } finally { fs.rmSync(home,{recursive:true,force:true}); }
});

test('scheduled collector reserves once across processes, keeps the other services intact and uses no client spoofing',
  { skip: process.platform !== 'darwin' }, async () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'aqb-doubao-'));
    const file = path.join(root, 'config.json');
    const mock = path.join(root, 'mock.js');
    const collector = path.join(__dirname, '../collector/collector.js');
    try {
      const original = { auto: false, hour: 0, lastDate: '2000-01-01', results: { trae: 'ok' } };
      const data = { ...settings, checkin: { ...original, doubao: { enabled: true, start: '2000-01-01' } } };
      fs.writeFileSync(file, JSON.stringify(data));
      fs.writeFileSync(mock, `
        const fs = require('node:fs');
        require('node:child_process').execFileSync = (bin, args, opts) => {
          const input = opts.input;
          if (bin !== '/usr/bin/curl' || !input.includes('url = "https://www.doubao.com/alice/ug/campaign/') ||
              !input.includes('User-Agent: AgentQuotaBar/') || input.includes('device_id') || input.includes('Mozilla/') ||
              args.join(' ').includes('example')) throw Error('unexpected request');
          const claim = input.includes('landing/checkin');
          const signed = fs.existsSync('claimed');
          fs.appendFileSync('actions', claim ? 'W' : 'R');
          if (claim) fs.writeFileSync('claimed', '');
          const json = {code:0,data:{tasks:[{task_kind:'daily_signin',task_status:signed?3:1,daily_checkin:{checked_in_today:signed}}]}};
          return JSON.stringify(json)+'\\n__AQB_STATUS__200';
        };
      `);
      const execute = require('node:util').promisify(require('node:child_process').execFile);
      const run = () => execute(process.execPath, ['--require', mock, collector, '--checkin', '--scheduled', '--write-config'],
        { cwd:root, env:{...process.env, AGENT_QUOTA_CONFIG:file} });
      const runs = await Promise.all([run(),run()]);
      await run();
      assert.equal(fs.readFileSync(path.join(root, 'actions'), 'utf8'), 'RWR');
      const saved = JSON.parse(fs.readFileSync(file));
      const { doubao, ...rest } = saved.checkin;
      assert.equal(doubao.state, 'confirmed');
      assert.deepEqual(rest, original);
      assert.equal(fs.statSync(file).mode & 0o777, 0o600);
      assert.ok(runs.every(r => !(r.stdout + r.stderr).includes('example')));
    } finally { fs.rmSync(root, {recursive:true, force:true}); }
  });
