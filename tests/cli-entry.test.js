'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const root = path.resolve(__dirname, '..');
const quota = path.join(root, 'scripts/quota');

function fixture(t) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'aqb cli '));
  t.after(() => fs.rmSync(home, { recursive:true, force:true }));
  const env = {
    ...process.env, HOME:home,
    AQB_OUTPUT_DIR:process.env.AQB_OUTPUT_DIR || path.join(root,'dist/rust'),
    AGENT_QUOTA_CONFIG:path.join(home,'config.json'),
  };
  const run = (command, ...args) => spawnSync(command, args, {env, cwd:home, encoding:'utf8', timeout:8000});
  return {home, env, run};
}

test('CLI forwards arguments, output, config location and Rust exit codes without a live account', t => {
  const {home, env, run} = fixture(t);
  const stamp = new Date().toISOString();
  fs.writeFileSync(env.AGENT_QUOTA_CONFIG, JSON.stringify({
    serviceStatusEnabled:false,
    providers:{codex:{enabled:false,token:'fixture-private-row'}},
  }));
  fs.mkdirSync(path.join(home,'agents'));
  fs.writeFileSync(path.join(home,'agents/demo.json'),JSON.stringify({
    schema:1,name:'Demo',updatedAt:stamp,metrics:[{type:'percent',label:'本周',remaining:83}],
  }));
  const data = run(quota,'snapshot','--pretty','--only=demo');
  assert.equal(data.status,0,data.stderr);
  assert.deepEqual(JSON.parse(data.stdout).providers.map(p => [p.id,p.metrics[0].remainingPercent]),[['demo',83]]);
  for (const file of ['config.json','~/config.json']) {
    env.AGENT_QUOTA_CONFIG = file;
    const accounts = run(quota,'accounts','--only=codex');
    assert.equal(accounts.status,0,accounts.stderr);
    assert.equal(JSON.parse(accounts.stdout).providers[0].id,'codex');
    assert.doesNotMatch(accounts.stdout,/fixture-private-row/);
  }
  const bad = run(quota,'history','--limit=0');
  assert.equal(bad.status,2);
  assert.equal(JSON.parse(bad.stdout).error.code,'bad_option');
  env.AGENT_QUOTA_CONFIG = 'missing.json';
  assert.equal(run(quota,'accounts').status,1);
});

test('explicit output directory cannot fall back to another app or run an unsigned executable', t => {
  const {home, env, run} = fixture(t);
  env.AQB_OUTPUT_DIR = home;
  const contents = path.join(home,'AgentQuotaBar.app/Contents');
  fs.mkdirSync(path.join(contents,'MacOS'),{recursive:true});
  fs.copyFileSync(path.join(root,'rust/Resources/Info.plist'),path.join(contents,'Info.plist'));
  fs.writeFileSync(path.join(contents,'MacOS/AgentQuotaBar'),'#!/bin/sh\ntouch started\n',{mode:0o700});
  assert.equal(run(quota,'help').status,1);
  const plugin = run(path.join(root,'scripts/agent-quota.swiftbar.js'));
  assert.equal(plugin.stdout.split('\n')[0],'额度读取失败');
  assert.equal(fs.existsSync(path.join(home,'started')),false);
});

test('installer dispatch and failed build are exercised only through inert local stand-ins', t => {
  const {home, env, run} = fixture(t);
  const tools = path.join(home,'rust/scripts');
  fs.mkdirSync(tools,{recursive:true});
  fs.mkdirSync(path.join(home,'scripts'));
  const wrapper = path.join(home,'scripts/install.sh');
  fs.copyFileSync(path.join(root,'scripts/install.sh'),wrapper);
  for (const name of ['build_app.sh','install.sh']) {
    fs.writeFileSync(path.join(tools,name),`#!/bin/bash
echo "${name} $*"
if [ "${name}" = build_app.sh ] && [ -n "$FAIL_BUILD" ]; then exit 9; fi
`,{mode:0o700});
  }
  assert.equal(run(wrapper).stdout,'build_app.sh \ninstall.sh --install --quit --launch\n');
  assert.equal(run(wrapper,'--from-dist').stdout,'install.sh --install --quit --launch\n');
  assert.equal(run(wrapper,'--dry-run').stdout,'install.sh --dry-run\n');
  assert.equal(run(wrapper,'--legacy').status,2);
  env.FAIL_BUILD = 'yes';
  const failed = run(wrapper);
  assert.equal(failed.status,9);
  assert.equal(failed.stdout,'build_app.sh \n');
});
