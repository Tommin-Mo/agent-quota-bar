'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

// Exercise the two response handlers without loading the client adapter,
// its login helpers or its transport. The only request function is a stub.
const source = fs.readFileSync(path.join(__dirname, '../collector/collector.js'), 'utf8');
function handler(name) {
  const start = source.indexOf('function checkin' + name + '(');
  const end = source.indexOf('\n}', start);
  const body = source.indexOf('  let status;', start);
  assert.ok(start >= 0 && body > start && body < end);
  const run = vm.runInNewContext('(request, num, requestPermit) => {\n' + source.slice(body, end) + '\n}');
  return (responses, expected, count, permit = () => true) => {
    let calls = 0;
    const result = run(() => {
      const reply = responses[calls++];
      if (reply instanceof Error) throw reply;
      return reply;
    }, v => typeof v === 'number' ? v : undefined, () => permit(calls));
    assert.equal(calls, count, JSON.stringify(responses));
    assert.equal(result.status, expected, JSON.stringify(responses));
    return result;
  };
}

const ok = json => ({ status: 200, json });
for (const name of ['Trae', 'WorkBuddy']) {
  const check = handler(name);
  const trae = name === 'Trae';
  const ready = trae ? { checked_in: false, enable: true } : { data: { today_checked_in: false, active: true } };
  const signed = trae ? { did_checked_in: true, credits: 7 } : { data: { today_checked_in: true, today_credit: 7 } };
  const closed = trae ? { enable: false } : { data: { active: false } };
  const receipt = ok({ code: 0, data: trae ? { points: 8 } : { today_credit: 8, streak_days: 3 } });

  test(name + ' blocks writes after transport errors or ambiguous status', () => {
    for (const status of [201, 302, 401, 403, 429, 503]) {
      check([{ status, json: ready }, receipt], 'failed', 1);
    }
    for (const malformed of [null, [], {}, 'false', { ...ready, code: -1 }, { ...ready, code: '0' },
      { ...signed, code: 1 }, { ...closed, code: null }]) {
      check([ok(malformed), receipt], 'failed', 1);
    }
    check([new Error('offline')], 'failed', 1);
  });

  test(name + ' requires explicit boolean eligibility', () => {
    for (const bad of [null, 'false', 0, {}, []]) {
      const flag = trae ? { checked_in: bad } : { data: { today_checked_in: bad } };
      const active = trae ? { checked_in: false, enable: bad } : { data: { today_checked_in: false, active: bad } };
      check([ok(flag), receipt], 'failed', 1);
      check([ok(active), receipt], 'failed', 1);
    }
    if (trae) {
      check([ok({ checked_in: false, did_checked_in: null }), receipt], 'failed', 1);
      check([ok({ checked_in: false, did_checked_in: true })], 'already', 1);
      check([ok({ did_checked_in: false }), receipt], 'ok', 2);
    } else {
      check([ok({ data: { today_checked_in: false } }), receipt], 'ok', 2);
    }
  });

  test(name + ' preserves prior receipts, inactive state and one successful write', () => {
    assert.equal(check([ok(signed)], 'already', 1).points ?? null, trae ? null : 7);
    check([ok(closed)], 'inactive', 1);
    const result = check([ok({ ...ready, code: 0 }), receipt], 'ok', 2);
    assert.equal(result.points, 8);
    if (!trae) assert.equal(result.streak, 3);
    check([ok(ready), ok({ code: trae ? 9095 : 10001 })], 'already', 2);
  });

  test(name + ' never infers a reward or streak from the balance or preview', () => {
    const before = trae ? { ...ready, credits: 2600 }
      : { data: { ...ready.data, daily_credit: 30, streak_days: 4 } };
    for (const data of [undefined, null, {}, { points: false, today_credit: {}, streak_days: '' }]) {
      const result = check([ok(before), ok({ code: 0, data })], 'ok', 2);
      assert.equal(result.points ?? null, null);
      assert.equal(result.streak ?? null, null);
    }
    const zero = check([ok(before), ok({ code: 0, data: { points: 0, today_credit: 0, streak_days: 0 } })], 'ok', 2);
    assert.equal(zero.points, 0);
    if (!trae) assert.equal(zero.streak, 0);
  });

  test(name + ' asks once between status and claim, never after a read failure', () => {
    const order = [];
    const deny = calls => { order.push(calls); return false; };
    check([new Error('offline')], 'failed', 1, deny);
    check([ok(signed)], 'already', 1, deny);
    check([ok(closed)], 'inactive', 1, deny);
    assert.deepEqual(order, []);
    check([ok(ready), receipt], 'failed', 1, deny);
    check([ok(ready), receipt], 'ok', 2, calls => { order.push(calls); return true; });
    assert.deepEqual(order, [1, 1]);
  });

  test(name + ' never reports success on an invalid write response or retries it', () => {
    for (const reply of [new Error('timeout'), { ...receipt, status: 503 }, ok(null), ok({}), ok({ code: '0' })]) {
      check([ok(ready), reply, receipt], 'failed', 2);
    }
  });
}

test('the signed adapter needs a literal one-byte Y through an anonymous pipe', () => {
  const { spawnSync } = require('node:child_process');
  const start = source.indexOf('function requestPermit()');
  const end = source.indexOf('\n}', start);
  assert.ok(start > 0 && end > start);
  const script = "const fs = require('node:fs');\n" + source.slice(start, end + 2)
    + "\nfs.writeSync(1, String(requestPermit()))";
  for (const answer of ['Y', 'N', 'y', '']) {
    const out = spawnSync('/bin/bash', ['-o', 'pipefail', '-c',
      'printf %s "$1" | "$2" -e "$3" | /bin/cat', 'test', answer, process.execPath, script],
    { encoding: 'utf8', timeout: 4000 });
    assert.equal(out.status, 0);
    assert.equal(out.stdout, answer === 'Y' ? '?true' : '?false');
  }
});
