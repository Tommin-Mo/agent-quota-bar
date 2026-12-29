'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const { execFileSync } = require('node:child_process');

test('credit readout retains fractional points without padding integers', () => {
  const { creditMetric } = require('../collector/collector.js');
  const fractional = creditMetric('积分', 3600 - 1171.98, '', '');
  assert.equal(fractional.value, 2428.02);
  assert.equal(fractional.headlineValue, '2428.02');
  assert.equal(creditMetric('积分', 3503, '', '').headlineValue, '3503');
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

test('only app sampling can request a single WorkBuddy handoff', () => {
  const { workBuddyStage } = require('../collector/collector.js');
  assert.equal(workBuddyStage([]), 'direct');
  assert.equal(workBuddyStage(['--defer-workbuddy']), 'defer');
  assert.equal(workBuddyStage(['--resume-workbuddy']), 'resume');
  assert.equal(workBuddyStage(['--defer-workbuddy', '--resume-workbuddy']), 'resume');
  for (const other of ['--checkin']) {
    for (const flag of ['--defer-workbuddy', '--resume-workbuddy']) {
      assert.equal(workBuddyStage([other, flag]), 'direct');
    }
  }
});

const { workBuddyQuota } = require('../collector/collector');
test('WorkBuddy partial packages, expiration and real zero', () => {
  const good = { CycleCapacitySize: 1000, CycleCapacityRemain: 0 };
  const bad = { CycleCapacitySize: 1000 };
  for (const list of [[bad], [good, bad]]) {
    const result = workBuddyQuota(list, '', 'auto');
    assert.equal(result.metrics.length, 0);
    assert.equal(result.consumed, undefined);
  }
  const zero = workBuddyQuota([good, { ...bad, ExpireTime: 1 }], '', 'auto');
  assert.equal(zero.metrics[0].value, 0);
  assert.equal(zero.consumed, 1000);
  assert.equal(workBuddyQuota([{ CycleCapacityRemain: 12 }], '', 'auto').consumed, undefined);
});

test('WorkBuddy sends precise balances, keeping the integer display separate', () => {
  const expiry = Date.now() + 60_000;
  const result = workBuddyQuota([
    { CycleCapacityRemainPrecise: '12.95', CycleCapacityRemain: 12, ExpireTime: expiry },
    { CapacityRemain: 0, ExpireTime: expiry - 10_000 },
    { CapacityRemain: 0.01, ExpireTime: -1 },
  ], '');
  assert.equal(result.packageExpiresAt, expiry);
  assert.equal(result.metrics[0].value, 12);
  assert.equal(result.headline, '12');
  assert.ok(Math.abs(result.balance - 12.96) < 1e-9);
  assert.equal(result.consumed, undefined);
});

test('WorkBuddy does not create a consumption baseline from expired packages', () => {
  for (const expiry of [1, '1609459200', '1609459200000', '2021-01-01T08:00:00+08:00']) {
    const expired = { CycleCapacitySize: 500, CycleCapacityRemain: 120, ExpireTime: expiry };
    const row = workBuddyQuota([expired], '');
    assert.equal(row.consumed, undefined);
    assert.equal(row.balance, 0);
    const mixed = workBuddyQuota([expired, { CycleCapacitySize: 100, CycleCapacityRemain: 88.75 }], '');
    assert.equal(mixed.balance, 88.75);
    assert.equal(mixed.consumed, 11.25);
  }
});

test('WorkBuddy rejects non-decimal, unsafe or missing remaining values', () => {
  for (const value of [true, '', '0x10', 'NaN', Infinity, '1e999', -0.1, 2 ** 53]) {
    const row = workBuddyQuota([{ CycleCapacityRemainPrecise: value, CycleCapacityRemain: 9 }], '');
    assert.equal(row.status, 'error');
    assert.equal(row.balance, undefined);
  }
  const huge = { CycleCapacityRemain: Number.MAX_SAFE_INTEGER };
  assert.equal(workBuddyQuota([huge, huge], '').status, 'error');
});
