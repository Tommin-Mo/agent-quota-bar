const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

// Run only a relocated copy. Neither launchd nor an installed application is consulted.
function fixture(t) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'aqb-remove-'));
  t.after(() => fs.rmSync(home, {recursive:true, force:true}));
  const target = path.join(home, 'AgentQuotaBar.app');
  const exe = target + '/Contents/MacOS/AgentQuotaBar';
  const support = path.join(home, '.config/agent-quota');
  const agents = path.join(home, 'Library/LaunchAgents');
  const program = path.join(home, 'uninstall.sh');
  const label = 'com.agentquota.checkin';
  const plist = n => path.join(agents, n + '.plist');
  const log = path.join(home, 'calls');
  const write = (file, s = '') => {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, s, { mode: 0o700 });
  };
  const script = fs.readFileSync(path.join(__dirname, '../scripts/uninstall.sh'), 'utf8')
    .replaceAll('/Applications/AgentQuotaBar.app', target)
    .replace(/\/(?:usr\/)?bin\/(launchctl|pkill|pgrep|codesign)\b/g, home + '/$1');
  assert.ok(script.includes('TARGET="' + target + '"'));
  assert.doesNotMatch(script, /\/(?:usr\/)?bin\/(?:launchctl|pkill|pgrep|codesign)\b/);
  write(program, script);
  write(exe);
  write(target + '/Contents/Info.plist', JSON.stringify({
    CFBundleName: 'AgentQuotaBar', CFBundleIdentifier: 'com.tommin.agentquotabar',
    CFBundleExecutable: 'AgentQuotaBar', CFBundlePackageType: 'APPL',
    AQBRuntime:'rust', AQBBuildFlavor:'production'
  }));
  write(support + '/config.json', '{"providers":{}}');
  write(support + '/history.json', '{"entries":[]}');
  const task = (name, arg) => write(plist(name), JSON.stringify({
    Label:name, ProgramArguments:[exe,arg], StartCalendarInterval:{ Minute:0 }
  }));
  task(label,'--checkin-background');
  task('com.agentquota.usage','--usage-sample');
  write(path.join(home, 'codesign'), '#!/bin/bash\nexit "${SIGN_STATUS:-0}"');
  write(path.join(home, 'pgrep'), '#!/bin/bash\nexit "${RUN_STATUS:-1}"');
  write(path.join(home, 'pkill'), '#!/bin/bash\necho pkill >> "$HOME/calls"; exit 1');
  write(path.join(home, 'sleep'), '#!/bin/bash\nexit 0');
  write(path.join(home, 'launchctl'), `#!/bin/bash
case "$1" in
  print)
    if [[ "$2" = */com.agentquota.checkin && -f "$HOME/loaded" ]]; then
        cat "$HOME/loaded"; exit 0
    fi
    echo "Could not find service" >&2
    exit "\${PRINT_STATUS:-113}" ;;
  bootout)
    echo bootout >> "$HOME/calls"
    if [[ -n "$BOOT_FAIL" ]]; then exit 2; fi
    if [[ -z "$STILL_LOADED" ]]; then rm -f "$HOME/loaded"; fi ;;
  *) exit 3 ;;
esac`);
  const load = (source = plist(label), arg = '--checkin-background') => write(path.join(home,'loaded'),
    'gui/' + process.getuid() + '/' + label + ' = {\n\tpath = ' + source + '\n\tstate = not running\n\tprogram = ' + exe +
    '\n\targuments = {\n\t\t' + exe + '\n\t\t' + arg + '\n\t}\n}\n');
  const run = (args, opts = {}) => spawnSync('/bin/bash', [program, ...args], {
    env: { HOME: home, PATH: home + ':/usr/bin:/bin', ...opts }, encoding:'utf8', timeout:10000
  });
  const untouched = () => {
    for (const file of [exe, support + '/history.json', plist(label), plist('com.agentquota.usage')]) {
      assert.ok(fs.existsSync(file), path.basename(file));
    }
    assert.equal(fs.existsSync(log), false);
  };
  return { home, target, exe, support, label, task, load, run, untouched, log, plist };
}

test('an unrelated second plist prevents any unload or removal', t => {
  const e = fixture(t);
  e.load();
  e.task('com.agentquota.usage', '--other');
  assert.equal(e.run(['--all']).status, 1);
  e.untouched();
});

test('unverified app, running worker or unknown launchd state blocks all changes', t => {
  const e = fixture(t);
  for (const opts of [{SIGN_STATUS:'1'}, {RUN_STATUS:'0'}, {RUN_STATUS:'2'}, {PRINT_STATUS:'5'}]) {
    assert.equal(e.run(['--all'], opts).status, 1);
    e.untouched();
  }
});

test('same name with different loaded path or arguments is refused', t => {
  const e = fixture(t);
  e.load('/another/task.plist');
  assert.equal(e.run([]).status, 1);
  e.untouched();
  e.load(undefined, '--other');
  assert.equal(e.run([]).status, 1);
  e.untouched();
});

test('refuse an indirect data directory or a symlink to the expected plist', t => {
  const e = fixture(t);
  fs.renameSync(e.support, e.support + '-other');
  fs.symlinkSync(e.support + '-other', e.support);
  assert.equal(e.run(['--purge']).status, 1);
  e.untouched();
  const name = e.plist(e.label);
  fs.renameSync(name, name + '-other');
  fs.symlinkSync(name + '-other', name);
  assert.equal(e.run([]).status, 1);
  e.untouched();
});

test('dry-run is inert, failed unload keeps files, normal removal leaves data intact', t => {
  const e = fixture(t);
  e.load();
  const preview = e.run(['--all','--dry-run']);
  assert.equal(preview.status, 0, preview.stderr);
  e.untouched();
  for (const env of [{BOOT_FAIL:'yes'}, {STILL_LOADED:'yes'}]) {
    assert.equal(e.run(['--all'], env).status, 1);
    assert.ok(fs.existsSync(e.plist(e.label)) && fs.existsSync(e.exe));
  }
  const result = e.run(['--app']);
  assert.equal(result.status, 0, result.stderr);
  assert.ok(fs.existsSync(e.support + '/history.json'));
  assert.ok(!fs.existsSync(e.target) && !fs.existsSync(e.plist(e.label)));
});

test('an app with a different identity and a malformed job never qualify', t => {
  const e = fixture(t);
  const file = path.join(e.target,'Contents/Info.plist');
  const original = fs.readFileSync(file);
  const info = JSON.parse(original);
  fs.writeFileSync(file, JSON.stringify({...info, AQBRuntime:'different'}));
  assert.equal(e.run(['--all']).status, 1);
  e.untouched();
  fs.writeFileSync(file, original);
  const job = JSON.parse(fs.readFileSync(e.plist(e.label)));
  job.ProgramArguments = { ...job.ProgramArguments };
  fs.writeFileSync(e.plist(e.label), JSON.stringify(job));
  assert.equal(e.run(['--app']).status, 1);
  e.untouched();
});

test('purge needs evidence of app data and never removes the app unless requested', t => {
  const e = fixture(t);
  const file = path.join(e.support, 'history.json');
  fs.unlinkSync(file);
  assert.equal(e.run(['--purge']).status, 1);
  assert.ok(fs.existsSync(e.plist(e.label)));
  fs.writeFileSync(file, '{"entries":[]}');
  const result = e.run(['--purge']);
  assert.equal(result.status, 0, result.stderr);
  assert.ok(fs.existsSync(e.exe));
  assert.ok(!fs.existsSync(e.support));
});

test('only the bundled scheduling shim qualifies for a prior check-in plist', t => {
  const e = fixture(t);
  const save = script => fs.writeFileSync(e.plist(e.label), JSON.stringify({
    Label:e.label, ProgramArguments:['/bin/zsh',script], StartCalendarInterval:{ Minute:0 }
  }));
  save('/tmp/unrelated.sh');
  assert.equal(e.run([]).status, 1);
  e.untouched();
  save(e.target + '/Contents/Resources/checkin-background.sh');
  const result = e.run([]);
  assert.equal(result.status, 0, result.stderr);
  assert.ok(!fs.existsSync(e.plist(e.label)) && fs.existsSync(e.exe));
  assert.ok(fs.existsSync(e.support + '/history.json'));
});


test('data purge clears only the published widget balance and keeps independent files', t => {
  const e=fixture(t);
  const folder=path.join(e.home,'Library/Application Support/AgentQuotaBar');
  const widget=path.join(folder,'widget-values.json');
  const privateFile=path.join(folder,'keep.json');
  fs.mkdirSync(folder,{recursive:true});
  fs.writeFileSync(widget,JSON.stringify({providers:[]}));
  fs.writeFileSync(privateFile,'{}');
  assert.equal(e.run(['--purge','--dry-run']).status,0);
  assert.ok(fs.existsSync(widget));
  assert.equal(e.run(['--purge']).status,0);
  assert.ok(!fs.existsSync(widget) && fs.existsSync(privateFile));
  assert.ok(!fs.existsSync(e.support) && fs.existsSync(e.exe));
});

test('a redirected or unrelated widget file prevents any part of a purge', t => {
  const e=fixture(t);
  const folder=path.join(e.home,'Library/Application Support/AgentQuotaBar');
  const widget=path.join(folder,'widget-values.json');
  fs.mkdirSync(folder,{recursive:true});
  fs.symlinkSync(e.support+'/history.json',widget);
  assert.equal(e.run(['--all']).status,1);
  e.untouched();
  fs.unlinkSync(widget);
  fs.writeFileSync(widget,'{}');
  assert.equal(e.run(['--all']).status,1);
  e.untouched();
});
