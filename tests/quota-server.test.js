'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const http = require('node:http');
const fs = require('node:fs');
const os = require('node:os');
const net = require('node:net');
const { once } = require('node:events');
const { spawn } = require('node:child_process');

function request(port, headers, method = 'GET', url = '/snapshot') {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port, path: url, method, headers }, (res) => {
      let body = '';
      res.on('data', (chunk) => { body += chunk; });
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body }));
    });
    req.on('error', reject);
    req.end();
  });
}

async function server(t, command, args) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'quota-server-'));
  const config = path.join(home, 'config.json');
  fs.writeFileSync(config, '{}');
  const probe = net.createServer().listen(0, '127.0.0.1');
  await once(probe, 'listening');
  const { port } = probe.address();
  await new Promise(resolve => probe.close(resolve));
  const child = spawn(command, args, {
    env: { ...process.env, HOME:home, AGENT_QUOTA_CONFIG:config, AGENT_QUOTA_PORT: String(port) },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  t.after(async () => {
    if (child.exitCode === null && child.signalCode === null) {
      const stopped = once(child, 'exit');
      child.kill();
      await stopped;
    }
    fs.rmSync(home, {recursive:true,force:true});
  });
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('server timeout')), 5000);
    child.once('error', err => { clearTimeout(timer); reject(err); });
    child.once('exit', () => { clearTimeout(timer); reject(new Error('server stopped')); });
    let startup = '';
    child.stdout.on('data', (data) => {
      startup += data;
      if (startup.includes('extension endpoint')) { clearTimeout(timer); resolve(); }
    });
  });
  return { port, home, config };
}

const entry = path.join(__dirname, '..', 'scripts', 'quota-server.js');
test('quota server only grants CORS to extension origins and rejects bad host/method', async (t) => {
  const { port } = await server(t, process.execPath, [entry]);
  const evil = await request(port, { Origin: 'https://evil.example', Host: `127.0.0.1:${port}` }, 'GET', '/nope');
  assert.equal(evil.headers['access-control-allow-origin'], undefined);
  assert.equal(evil.status,403);
  const ext = await request(port, { Origin: 'chrome-extension://abcdef', Host: `127.0.0.1:${port}` }, 'GET', '/nope');
  assert.equal(ext.headers['access-control-allow-origin'], 'chrome-extension://abcdef');
  const badHost = await request(port, { Host: 'evil.example' }, 'GET', '/nope');
  assert.equal(badHost.status, 403);
  const post = await request(port, { Host: `127.0.0.1:${port}` }, 'POST', '/nope');
  assert.equal(post.status, 405);
});

test('direct server entry serves cached public data and respects a privacy change immediately', async t => {
  const {port, home, config} = await server(t, entry, []);
  const headers = {Host:`localhost:${port}`, Origin:'moz-extension://test'};
  assert.equal((await request(port,headers)).status,502);
  fs.writeFileSync(path.join(home,'last-snapshot.json'), JSON.stringify({
    updatedAt:new Date().toISOString(),providers:[
      {id:'codex', name:'Codex', status:'ok', account:'private-fixture', metrics:[{kind:'percent',label:'本周',remainingPercent:74}]},
    ],
  }));
  const response = await request(port,headers);
  assert.equal(response.status,200);
  assert.equal(JSON.parse(response.body).providers[0].id,'codex');
  assert.doesNotMatch(response.body,/private-fixture/);
  assert.equal((await request(port,headers,'HEAD')).body,'');
  fs.writeFileSync(config,JSON.stringify({hiddenProviders:['codex']}));
  assert.deepEqual(JSON.parse((await request(port,headers)).body).providers,[]);
});
