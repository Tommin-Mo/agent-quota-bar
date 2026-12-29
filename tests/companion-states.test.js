const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const os = require('node:os');
const { execFileSync } = require('node:child_process');

const root = path.join(__dirname, '..');
const extension = fs.readFileSync(path.join(root, 'browser-extension/popup.js'), 'utf8');
const swiftbar = path.join(root, 'scripts/agent-quota.swiftbar.js');

test('extension icons match their declared sizes and the widget artwork', () => {
  const dir = path.join(root, 'browser-extension');
  const manifest = JSON.parse(fs.readFileSync(path.join(dir, 'manifest.json'), 'utf8'));
  for (const icons of [manifest.icons, manifest.action.default_icon]) {
    assert.ok(icons[16] && icons[32]);
    for (const [size, file] of Object.entries(icons)) {
      const png = fs.readFileSync(path.join(dir, file));
      assert.equal(png.toString('hex', 0, 8), '89504e470d0a1a0a');
      assert.equal(png.readUInt32BE(16), Number(size), file);
      assert.equal(png.readUInt32BE(20), Number(size), file);
    }
  }
  assert.deepEqual(fs.readFileSync(path.join(dir, manifest.icons[128])),
    fs.readFileSync(path.join(root, 'Resources/AppIcon.png')));
});

test('browser popup distinguishes transport failure, unreadable data, empty and recovery', async () => {
  const list = { appendChild() {} };
  const clock = {};
  const document = {
    getElementById: id => id === 'list' ? list : clock,
    createElement: () => ({ querySelector: () => ({}) }),
  };
  let fetchResult;
  let refresh;
  const context = vm.createContext({
    document,
    fetch: async () => {
      if (!fetchResult) throw new Error('offline');
      return fetchResult;
    },
    setInterval: fn => { refresh = fn; },
  });
  vm.runInContext(extension, context);
  for (let i = 0; i < 25; i++) {
    for (const [response, expected] of [
      [null, '无法连接'],
      [{ ok: false, json: async () => ({ ok: false }) }, '读取失败'],
      [{ ok: true, json: async () => { throw new Error('invalid data'); } }, '读取失败'],
      [{ ok: true, json: async () => ({ providers: [] }) }, '没有启用'],
    ]) {
      fetchResult = response;
      await refresh();
      assert.ok(list.textContent.includes(expected));
    }
    fetchResult = { ok: true, json: async () => ({ sampledAt: '2026-11-18T08:00:00Z', providers: [{ name: 'Fixture' }] }) };
    await refresh();
    assert.ok(clock.textContent.length > 0);
  }
});

test('SwiftBar plugin handles unavailable data, hidden services, empty output and recovery', t => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'quota plugin '));
  t.after(() => fs.rmSync(home, {recursive:true, force:true}));
  const link = path.join(home, 'quota.1m.js');
  fs.symlinkSync(swiftbar, link);
  const config = path.join(home, 'config.json');
  const cache = path.join(home, 'last-snapshot.json');
  const env = {...process.env, HOME:home, AGENT_QUOTA_CONFIG:config};
  const run = (cmd, ...args) => execFileSync(cmd, args, {env, encoding:'utf8', timeout:5000});
  const first = () => run(link).split('\n')[0];
  const settings = v => fs.writeFileSync(config, JSON.stringify(v));
  assert.equal(first(), '额度读取失败');
  settings({});
  fs.writeFileSync(cache, 'bad data');
  assert.equal(first(), '额度读取失败');
  const ids = ['codex','trae','workbuddy','claude','opencode','doubao','deepseek'];
  settings({providers:Object.fromEntries(ids.map(id => [id,{enabled:false}]))});
  assert.equal(first(), '没有启用的服务');
  fs.writeFileSync(cache, JSON.stringify({schema:1, updatedAt:new Date().toISOString(), providers:[
    {id:'codex',name:'Codex',status:'ok',metrics:[{kind:'percent',label:'本周',remainingPercent:82}]},
  ]}));
  settings({hiddenProviders:['codex']});
  assert.equal(first(), '没有启用的服务');
  settings({});
  assert.equal(first(), '额度未触发警戒');
  const rendered = run(link);
  assert.match(rendered, /Codex +本周剩 82%/);
  assert.equal(run(process.execPath, swiftbar), rendered);
  assert.equal(run(path.join(root, 'scripts/quota'), 'swiftbar'), rendered);
  assert.match(rendered, /立即刷新 \| refresh=true/);
  assert.doesNotMatch(rendered, /打开 AgentQuotaBar|bash=|\/Applications\//);
});

test('browser popup dates each cached value without exposing errors or polling per row', async () => {
  const rows = [];
  const clock = {};
  const document = {
    getElementById: id => id === 'list' ? { appendChild: row => rows.push(row) } : clock,
    createElement: () => {
      const fields = {};
      return { querySelector: key => fields[key] ||= {} };
    },
  };
  const now = new Date().toISOString();
  const providers = [
    { name: 'Fresh', sampledAt: now, cached: true, presentation: { primary: '100%' } },
    { name: 'Old', sampledAt: '2000-01-01T12:00:00Z', stale: true, presentation: { primary: '10%' } },
    { name: 'Failed', sampledAt: now, refreshFailed: true, refreshError: 'fixture-private-row', presentation: { primary: '8%' } },
    { name: 'Unknown', sampledAt: null, stale: true, presentation: { primary: '9%' } },
  ];
  let calls = 0;
  vm.runInNewContext(extension, {
    document,
    fetch: async () => {
      calls++;
      return { ok: true, json: async () => ({ providers, updatedAt: '2099-01-01T00:00:00Z' }) };
    },
    setInterval: () => {},
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls, 1);
  assert.equal(rows.length, providers.length);
  const note = i => rows[i].querySelector('.note').textContent || '';
  assert.equal(note(0), '');
  assert.match(note(1), /缓存.*2000/);
  assert.match(note(2), /刷新失败/);
  assert.doesNotMatch(note(2), /fixture-private-row/);
  assert.match(note(3), /时间未知/);
  assert.match(clock.textContent, /最近/);
  assert.doesNotMatch(clock.textContent, /2099/);
});
