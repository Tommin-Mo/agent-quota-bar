'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const adapter = path.resolve(__dirname, '../collector/collector.js');

test('an isolated adapter cannot run a standalone collector or create a config', t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aqb-client-'));
  t.after(() => fs.rmSync(dir, {recursive:true,force:true}));
  const config = path.join(dir, 'config.json');
  const run = (...args) => spawnSync(process.execPath, [adapter, ...args], {
    cwd: dir,
    env: {HOME: dir, AGENT_QUOTA_CONFIG: config, PATH: '/usr/bin:/bin'},
    encoding: 'utf8',
    timeout: 4000,
  });
  assert.equal(run('--only=invalid').status, 2);
  assert.equal(fs.existsSync(config), false);
  const disabled = JSON.stringify({providers: {trae:{enabled:false},workbuddy:{enabled:false}}});
  fs.writeFileSync(config,disabled);
  for (const args of [[],['--only=trae,trae'],['--only=trae,workbuddy','--checkin'],
    ['--only=codex'],['--only=doubao','--checkin'],['--only=trae','--write-config'],
    ['--only=workbuddy','--scheduled'],['--only=workbuddy','--verify-stdin'],
    ['--only=trae','--resume-workbuddy'],['--only=trae','--checkin','--checkin']]) {
    const r=run(...args);
    assert.equal(r.status,2,JSON.stringify(args));
    assert.equal(r.stdout,'');
    assert.equal(fs.readFileSync(config,'utf8'),disabled);
  }
  fs.writeFileSync(config, '{');
  assert.equal(run('--only=trae').status, 2);
});

test('only the Rust scheduler owns scheduling, the browser and unrelated providers are absent',()=>{
  const src = fs.readFileSync(adapter,'utf8');
  for (const removed of ['dist/AgentQuotaBar','AgentQuotaBar.app','readChromeCookiesForHost',
                           'collectCodex','collectClaude','collectOpenCode','collectDeepSeek',
                           'runScheduledDoubao','writeCheckinConfig','--write-config']) {
    assert.ok(!src.includes(removed), removed);
  }
});

test('the adapter accepts only an explicit installed-client selection from the Rust handoff', t => {
  const {request} = require('../collector/collector.js');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aqb-client-'));
  t.after(() => fs.rmSync(dir, {recursive:true,force:true}));
  const selector = path.join(dir,'config.json');
  const providers = {
    trae:{enabled:true,edition:'cn'},
    workbuddy:{enabled:true},
  };
  const save = v => fs.writeFileSync(selector,JSON.stringify(v));
  const input = (...args) => request(args,selector);
  for (const edition of ['cn','sg','solo','solo-sg']) {
    providers.trae.edition = edition;
    save({serviceStatusEnabled:false,providers});
    for (const mode of ['--defer-workbuddy','--resume-workbuddy']) {
      assert.deepEqual(input('--only=workbuddy,trae', mode), {
        ids:['workbuddy','trae'], providers, checkin:false
      });
    }
    assert.deepEqual(input('--only=trae').ids,['trae']);
    for (const id of ['workbuddy','trae']) {
      const actions = input('--only='+id,'--checkin');
      assert.equal(actions.checkin,true);
      assert.deepEqual(actions.ids,[id]);
    }
    for (const args of [['--checkin'],['--only=workbuddy','--only=workbuddy'],
      ['--only=workbuddy,trae','--checkin'],['--only=trae','--defer-workbuddy'],
      ['--only=trae,workbuddy','--defer-workbuddy','--resume-workbuddy'],
      ['--only=trae','--scheduled'],['--only=doubao','--checkin']]) {
      assert.equal(input(...args),undefined);
    }
  }
  save({serviceStatusEnabled:false,providers,providerOrder:[]});
  assert.equal(input('--only=workbuddy'),undefined);
  providers.workbuddy.autoCookie=true;
  save({serviceStatusEnabled:false,providers});
  assert.equal(input('--only=workbuddy'),undefined);
});
