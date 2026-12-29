'use strict';

// Only callers explicitly invoking Node reach here. Direct execution goes
// through /bin/sh and exec, including plugins launched through a symlink.
module.exports = function forward(command) {
  const script = require('node:path').join(__dirname, 'quota');
  const args = [script, command, ...process.argv.slice(2)];
  if (typeof process.execve === 'function') {
    process.execve('/bin/bash', ['/bin/bash', ...args], process.env);
    return;
  }
  // Legacy Node versions do not expose execve. Forward stop requests too.
  const child = require('node:child_process').spawn('/bin/bash', args, { stdio: 'inherit' });
  for (const signal of ['SIGHUP', 'SIGINT', 'SIGTERM']) {
    process.on(signal, () => child.kill(signal));
  }
  child.once('error', () => { process.exitCode = 1; });
  child.once('exit', (code, signal) => { process.exitCode = code ?? (signal ? 1 : 0); });
};
