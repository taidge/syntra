import assert from 'node:assert/strict';
import { cpus, freemem } from 'node:os';
import { setTimeout as delay } from 'node:timers/promises';
import { pathToFileURL } from 'node:url';

function sample() {
  const cores = cpus();
  let idle = 0, busy = 0;
  for (const { times } of cores) {
    idle += times.idle;
    busy += times.user + times.sys + times.nice + times.irq;
  }
  return { at: Date.now(), logical: cores.length, idle, busy, free: freemem() };
}

// Endpoint counters include launch and teardown, with no sampler running
// during Playwright. Never infer an idle machine from two snapshots.
function interval(a, b, before, after) {
  for (const point of [a, b]) {
    assert(['at','logical','idle','busy','free'].every(k => Number.isSafeInteger(point[k]) && point[k] >= 0),
      'Invalid Calc host counter');
  }
  assert(a.logical > 0 && a.logical === b.logical && a.at < b.at,
    'Invalid Calc host interval');
  const busy = b.busy - a.busy, idle = b.idle - a.idle;
  assert(busy >= 0 && idle >= 0 && busy + idle > 0, 'Invalid Calc host deltas');
  for (const snapshot of [before, after]) {
    assert(snapshot && typeof snapshot === 'object' && !Array.isArray(snapshot) &&
      Object.entries(snapshot).every(([id, seconds]) =>
        /^\d+@\d+$/.test(id) && Number.isFinite(seconds) && seconds >= 0), 'Invalid compiler snapshot');
  }
  const keys = new Set([...Object.keys(before), ...Object.keys(after)]);
  let compilerMs = 0, unmatched = 0;
  for (const key of keys) {
    if (!(key in before && key in after)) {
      unmatched++;
      continue;
    }
    assert(before[key] <= after[key], 'Compiler CPU counter decreased');
    compilerMs += (after[key] - before[key]) * 1000;
  }
  return { logical: a.logical, intervalMs: b.at - a.at, busyPercent: 100 * busy / (busy + idle),
    freeMiB: Math.round(b.free / 1048576), compilerMs: Math.round(compilerMs), unmatched,
    compilerActivity: compilerMs > 0 ? 'observed' : unmatched ? 'unknown' : 'none observed' };
}

export function hostLoad({ calcHost: host, instance }, startTime, runEnd, exit, previousExit) {
  assert(host && host.instance === instance && host.samples?.length === 2, 'Missing or mixed Calc host samples');
  assert(exit?.instance === instance && exit.sample, 'Missing or mixed Calc exit sample');
  const [a, b] = host.samples;
  assert(b.at <= Date.parse(startTime), 'Invalid Calc host interval');
  assert(exit.sample.at >= runEnd, 'Calc host sample precedes Playwright completion');
  if (previousExit) {
    assert(a.at > previousExit.sample.at, 'Calc host sample overlaps a previous run');
    // The counters belong to the same machine, including between launches.
    interval(previousExit.sample, a, previousExit.compilers, host.before);
  }
  const lead = interval(a, b, host.before, host.after);
  const run = interval(b, exit.sample, host.after, exit.compilers);
  return {lead, run};
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const before = sample();
  if (process.argv[2] === '--once') {
    console.log(JSON.stringify(before));
  } else {
    await delay(1000);
    console.log(JSON.stringify([before, sample()]));
  }
}
