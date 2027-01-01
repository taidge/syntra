import assert from 'node:assert/strict';
import { hostLoad } from './calc-host.mjs';

// A recycled PID must not count as CPU consumed by the original compiler.
const calcHost = {
  instance: 'example',
  before: {'1@100': 2, '2@200': 3}, after: {'1@100': 2.25, '2@300': 1},
  samples: [
    {at: 1000, logical: 2, busy: 20, idle: 50, free: 1048576},
    {at: 2000, logical: 2, busy: 520, idle: 1550, free: 2097152},
  ],
};
const exit = {
  instance: 'example',
  sample: {at: 4100, logical: 2, busy: 2620, idle: 3650, free: 1048576},
  compilers: {'1@100': 3, '2@300': 1},
};
const load = () => hostLoad({calcHost, instance:'example'}, new Date(2100).toISOString(), 4000, exit);
assert.deepEqual(load(), {
  lead: {logical:2, intervalMs:1000, busyPercent:25, freeMiB:2, compilerMs:250, unmatched:2,
    compilerActivity:'observed'},
  run: {logical:2, intervalMs:2100, busyPercent:50, freeMiB:1, compilerMs:750, unmatched:0,
    compilerActivity:'observed'},
});
exit.compilers = {'1@100':2.25, '2@400':10};
assert.equal(load().run.compilerActivity, 'unknown');
exit.compilers = {...calcHost.after};
assert.equal(load().run.compilerActivity, 'none observed');
exit.compilers['1@100'] += 0.0001;
assert.equal(load().run.compilerMs, 0);
assert.equal(load().run.compilerActivity, 'observed');
exit.sample.at = 3999;
assert.throws(load, /precedes Playwright completion/);
exit.sample.at = 4100;
calcHost.samples[1].busy = 10;
assert.throws(load, /Invalid Calc host deltas/);
