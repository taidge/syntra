import assert from 'node:assert/strict';
import { appendFileSync, readFileSync, writeFileSync } from 'node:fs';
import { annotations, calcSources, checkFirstSheet, digest, filterInput } from './calc-evidence.mjs';
import { join } from 'node:path';
import { hostLoad } from './calc-host.mjs';

const root = process.argv[2], count = Number(process.argv[3]);
assert.ok(Number.isInteger(count) && count >= 2);
const verify = process.argv[4] === '--verify';
assert.ok(verify || process.argv.length === 4);
const inputs = {};
const instances = new Set();
const requestIds = new Set();
const localPhases = ['reserve', 'copy', 'queue', 'prepare', 'write', 'resume', 'finish'];
let origin;
let previousExit;
const browserVersions = new Map();
const workloads = {
  save: {file: 'review.ui.spec.ts', title: 'Calc CSV keeps the selected sheet while a save is pending',
    attachment: 'calc-ui-timing', metrics: ['loadMs', 'switchMs', 'saveMs', 'downloadMs']},
  filter: {file: 'calc.ui.spec.ts', title: 'Calc separates manual hiding from filter history and new filters @ui',
    attachment: 'calc-filter-timing', metrics: ['clearMs', 'undoMs', 'redoMs']},
};
function* tests(suite) {
  for (const child of suite.suites ?? []) yield* tests(child);
  for (const spec of suite.specs ?? []) {
    for (const test of spec.tests) yield {spec, test};
  }
}

function samples(scenario, workers) {
  const {attachment, metrics} = workloads[scenario];
  const file = scenario + '-workers-' + workers + '.json';
  const raw = readFileSync(join(root, file));
  inputs[file] = digest(raw);
  const report = JSON.parse(raw);
  assert.equal(report.config.metadata.traceCompilers, false, 'Compiler tracing distorts interaction timings');
  const {instance, benchmark:machine} = report.config.metadata;
  assert.match(instance, /^e2e-instance-[0-9a-f]{32}$/);
  assert.ok(!instances.has(instance), 'Expected a fresh server per timing experiment');
  instances.add(instance);
  assert.match(machine.batch, /^calc-ui-[a-f0-9]{32}$/);
  for (const key of ['server','bootstrap','glue','wasm']) assert.match(machine[key], /^[A-F0-9]{64}$/);
  assert.ok(machine.cpu && machine.os);
  if (process.env.GITHUB_RUN_ID) {
    assert.equal(machine.runId, process.env.GITHUB_RUN_ID);
    assert.equal(machine.commit, process.env.GITHUB_SHA);
  }
  assert.deepEqual(machine.calcSources, calcSources, 'Calc test sources differ from the checkout');
  origin ??= machine;
  assert.deepEqual(machine, origin, 'Mixed timing runs or binaries');
  assert.equal(report.config.workers, workers);
  assert.equal(report.config.metadata.actualWorkers, workers);
  assert.equal(report.stats.expected, count * 2);
  assert.equal(report.stats.skipped + report.stats.unexpected + report.stats.flaky, 0);
  assert.equal(report.errors.length, 0);
  const runStart = Date.parse(report.stats.startTime);
  const runEnd = runStart + report.stats.duration;
  assert(Number.isFinite(runEnd) && runEnd > runStart, 'Invalid Playwright run interval');
  const hostFile = file.replace('.json', '.host.json');
  const bytes = readFileSync(join(root, hostFile));
  const exit = JSON.parse(bytes);
  evidence.hostInputs[hostFile] = digest(bytes);
  evidence.hosts[file] = hostLoad(report.config.metadata, report.stats.startTime, runEnd, exit, previousExit);
  previousExit = exit;
  const projects = ['firefox-smoke', 'ui-tests'];
  for (const name of projects) {
    const configs = report.config.projects.filter(p => p.name === name);
    assert(configs.length === 1 && configs[0].id === name &&
      configs[0].repeatEach === count && configs[0].retries === 0, 'Wrong benchmark project configuration');
  }
  const workerIds = new Set();
  const rows = Array.from(tests(report), ({spec, test}) => {
    assert.equal(spec.file, workloads[scenario].file, 'Wrong benchmark file');
    assert.equal(spec.title, workloads[scenario].title, 'Wrong benchmark case');
    assert(projects.includes(test.projectName) && test.projectId === test.projectName,
      'Wrong benchmark project identity');
    assert(test.expectedStatus === 'passed' && test.status === 'expected', 'Unexpected benchmark outcome');
    assert.equal(test.results.length, 1);
    const [result] = test.results;
    assert.equal(result.status, 'passed');
    assert.equal(result.retry, 0);
    assert.deepEqual(result.errors, [], 'Benchmark errors');
    assert(Number.isSafeInteger(result.workerIndex) && result.workerIndex >= 0 &&
      !workerIds.has(result.workerIndex), 'Invalid or reused benchmark worker');
    workerIds.add(result.workerIndex);
    assert.ok(Number.isInteger(result.parallelIndex) && result.parallelIndex >= 0 && result.parallelIndex < workers);
    const matches = result.attachments.filter(a => a.name === attachment);
    assert.equal(matches.length, 1, attachment);
    const [timing] = matches;
    const row = JSON.parse(Buffer.from(timing.body, 'base64').toString());
    assert(workers === 1 ? row.round === null :
      Number.isSafeInteger(row.round) && row.round >= 0 && row.round < count, 'Invalid benchmark round');
    assert.ok(Number.isFinite(row.timeOrigin) && row.timeOrigin > 0, 'Missing clock origin');
    assert.deepEqual(Object.keys(row.actions), metrics, 'Missing or out-of-order actions');
    let previous = 0;
    for (const key of metrics) {
      const interval = row.actions[key];
      assert.ok(Array.isArray(interval) && interval.length === 2 && interval.every(Number.isFinite),
        'Invalid action interval');
      const [start, end] = interval;
      assert.ok(start >= previous && end > start, 'Overlapping or reversed actions');
      previous = end;
      row[key] = end - start;
    }
    const first = row.actions[metrics[0]][0];
    const utc = row.utcSamples;
    const quantum = machine.os.startsWith('win32 ') ? 1 : 1000;
    assert(Array.isArray(utc) && utc.length === 2 && utc.every(p => p &&
      Number.isSafeInteger(p.utcUs) && p.utcUs > 0 && p.utcUs % quantum === 0 &&
      Number.isFinite(p.utcStart) && Number.isFinite(p.utcEnd) &&
      p.utcStart >= 0 && p.utcStart <= p.utcEnd) &&
      utc[0].utcEnd <= first && utc[1].utcStart >= previous && utc[0].utcUs < utc[1].utcUs,
      'Invalid Calc UTC anchors');
    // Subtract epoch-sized integers before converting fractions to milliseconds.
    // Use the envelope, not the intersection: either sample can be descheduled
    // or have a different offset. Action durations stay entirely monotonic.
    const base = Math.trunc(row.timeOrigin);
    const offset = (p, extra) => (p.utcUs - base * 1000 + extra) / 1000 - (row.timeOrigin - base);
    row.utcOffsetMs = [Math.min(...utc.map(p => offset(p, 0) - p.utcEnd)),
      Math.max(...utc.map(p => offset(p, quantum) - p.utcStart))];
    const {start, end} = innerWindow(row, first, previous);
    row.start = start;
    row.end = end;
    if (scenario === 'filter') {
      const startup = result.attachments.filter(a => a.name === 'calc-startup');
      assert.equal(startup.length, 1, 'Expected a filter startup record');
      const initial = JSON.parse(Buffer.from(startup[0].body, 'base64').toString());
      assert(initial.ready && initial.profile === row.profile &&
        initial.browser === row.browser, 'Startup does not match the filter sample');
      checkFirstSheet(result, test.projectName, report.config.metadata, initial);
    } else {
      assert.deepEqual(annotations(result, 'office-input'), []);
      const traces = result.attachments.filter(a => a.name === 'calc-save-trace');
      assert.equal(traces.length, 1, 'Missing or duplicate PUT trace');
      const trace = JSON.parse(Buffer.from(traces[0].body, 'base64').toString());
      assert.match(row.requestId, /^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/);
      assert.equal(trace.request_id, row.requestId, 'Wrong PUT trace');
      assert(!requestIds.has(row.requestId), 'Reused PUT trace');
      requestIds.add(row.requestId);
      assert(trace.transaction_stage === 'document_metadata' && trace.transaction_finished === 'true',
        'Expected a finished document transaction');
      const {elapsed_us, checkout_wait_us, writer_wait_us, sql_run_us, document_write_us,
        transaction_elapsed_us, transaction_begin_wait_us} = trace;
      assert([elapsed_us, checkout_wait_us, writer_wait_us, sql_run_us, document_write_us,
        transaction_elapsed_us, transaction_begin_wait_us].every(us => Number.isSafeInteger(us) && us >= 0)
        && transaction_begin_wait_us <= transaction_elapsed_us && transaction_elapsed_us <= elapsed_us
        && writer_wait_us <= checkout_wait_us && checkout_wait_us <= elapsed_us && sql_run_us <= elapsed_us
        && elapsed_us > 0 && document_write_us <= elapsed_us, 'Invalid PUT stage duration');
      const stages = localPhases.map(name => trace['local_' + name + '_us']);
      assert.equal(trace.local_writes, 1, 'Expected one local PUT write');
      assert(stages.every(us => Number.isSafeInteger(us) && us >= 0)
        && stages.reduce((sum, us) => sum + us, 0) <= document_write_us,
        'Invalid local PUT timing');
      const waits = [trace.reserve_wait_us, trace.finish_wait_us, trace.commit_wait_us];
      assert(waits.every(us => Number.isSafeInteger(us) && us >= 0)
        && waits.reduce((sum, us) => sum + us, 0) <= writer_wait_us
        && trace.reserve_wait_us <= trace.local_reserve_us
        && trace.finish_wait_us <= trace.local_finish_us, 'Invalid PUT writer queue attribution');
      row.trace = trace;
    }
    assert.equal(row.profile, 'release');
    assert.equal(row.project, test.projectName);
    assert.ok(row.browser && Number.isFinite(row.start) && Number.isFinite(row.end) && row.start > 0 && row.end > row.start);
    // Playwright excludes worker fixture setup from result.duration, while
    // result.startTime can precede it. Bound elapsed time and wall time separately.
    const testStart = Date.parse(result.startTime);
    assert(Number.isFinite(result.duration) && result.duration > 0 &&
      testStart >= runStart - 1 && testStart + result.duration <= runEnd + 2, 'Test outside the run');
    // The clocks differ by a bounded offset. Containment must cover the
    // entire possible interval, whereas concurrency uses its inner part.
    const [lo, hi] = row.utcOffsetMs;
    assert(row.timeOrigin + (first + lo) >= testStart - 1 &&
      row.timeOrigin + (previous + hi) <= runEnd + 2, 'Sample outside the run');
    assert(previous - first <= result.duration + 2, 'Interval exceeds test duration');
    return { ...row, scenario, slot: result.parallelIndex, overlapMs: 0 };
  });
  assert.equal(rows.length, count * 2);
  for (let slot = 0; slot < workers; slot++) {
    const sequence = rows.filter(row => row.slot === slot).sort((a,b) => a.start - b.start);
    let last = -Infinity;
    for (const [index, row] of sequence.entries()) {
      const width = row.utcOffsetMs[1] - row.utcOffsetMs[0];
      assert(row.start - width >= last, 'Uncertain ordering on one worker');
      last = row.end + width;
      if (workers === 2) assert.equal(row.round, index, 'Out-of-order benchmark round');
    }
  }
  return rows;
}

// Only credit overlap present even for the latest start and earliest end.
function innerWindow({timeOrigin, utcOffsetMs:[lo, hi]}, start, end) {
  return {start:timeOrigin + (start + hi), end:timeOrigin + (end + lo)};
}

// Keep each intersection once, with both sample identities and its time window.
function intervals(rows) {
  const windows = [];
  const id = row => `${row.scenario}/${row.project}#${row.repeat}` + (row.action ? '/' + row.action : '');
  const ordered = rows.filter(r => r.end > r.start).toSorted((a, b) => a.start - b.start);
  for (const [i, left] of ordered.entries()) {
    for (let j = i + 1; j < ordered.length && ordered[j].start < left.end; j++) {
      const right = ordered[j];
      assert.notEqual(left.slot, right.slot, 'Overlapping samples on the same worker');
      assert.notEqual(left.project, right.project, 'Same browser on both workers');
      if (left.action === right.action && left.action !== 'downloadMs') {
        assert.equal(left.round, right.round, 'Overlapping rounds at the same barrier');
      }
      const start = right.start, end = Math.min(left.end, right.end);
      const durationMs = end - start;
      left.overlapMs += durationMs;
      right.overlapMs += durationMs;
      windows.push({ left: id(left), right: id(right), start, end, durationMs,
        crossBrowser: left.project !== right.project });
    }
  }
  return windows;
}

// KWAIT_REASON numbers from the Windows CSwitch event schema. Keep
// unlabelled values as numbers rather than guessing their meaning.
function waitReasons(mask) {
  const names = {0:'Executive', 4:'DelayExecution', 6:'UserRequest', 15:'WrQueue',
    30:'WrQuantumEnd', 31:'WrDispatchInt', 32:'WrPreempted', 33:'WrYieldExecution'};
  const bits = BigInt('0x' + mask);
  const reasons = [];
  for (let i = 0; i < 64; i++) {
    if (bits & (1n << BigInt(i))) reasons.push(names[i] ?? i);
  }
  return reasons;
}

// Compare durations on each clock first. The page may quantize timestamps
// to milliseconds. Each page round trip brackets one driver clock reading.
function saveDelivery(row) {
  const {resource, network, clocks, actions, driver:worker} = row;
  const [start, end] = actions.saveMs;
  assert(Number.isSafeInteger(worker?.pid) && worker.pid > 0, 'Missing PUT driver process');
  const {sent, continued, received} = worker;
  for (const p of [sent, continued, received]) {
    assert(p && [p.at, p.end, p.idle].every(Number.isFinite) &&
      p.at <= p.end && p.idle >= 0, 'Invalid PUT driver sample');
  }
  const sentAt = sent.end, continuedAt = continued.at, responseAt = received.at;
  assert(start <= sent.at && sentAt <= responseAt && received.end <= end &&
    sentAt <= continuedAt && continued.end <= actions.downloadMs[1], 'Invalid PUT route timing');
  assert(row.trace.elapsed_us <= 1000 * (responseAt - start + 1), 'PUT trace exceeds browser interval');
  // The continuation can resolve after the response. Only use samples
  // inside the route-to-headers window for attribution.
  const points = [sent, ...[continued, received].sort((a,b) => a.at - b.at)];
  // The middle sample brackets a single read. Adjacent differences can
  // each look possible while consuming the same sampling time twice.
  assert(points[2].idle - sent.idle <= points[2].end - sent.at + 0.001,
    'Inconsistent PUT driver poll time');
  const windows = origin.os.startsWith('win32 ');
  const counter = windows ? 'cycles' : 'cpuUs';
  if (windows) {
    assert(Number.isSafeInteger(sent.tid) && sent.tid > 0 &&
      points.every(p => p.tid === sent.tid), 'Inconsistent PUT driver thread');
  }
  assert(points.every(p => Number.isSafeInteger(p[counter]) && p[counter] >= 0 &&
    !((windows ? 'cpuUs' : 'cycles') in p)), 'Invalid PUT thread counter');
  assert(points.every(p => windows
    ? Number.isInteger(p.switches) && p.switches >= 0 && p.switches <= 0xffffffff
    : !('switches' in p)), 'Invalid PUT context switch count');
  assert(points.every(p => windows
    ? typeof p.waitMask === 'string' && /^[0-9a-f]{16}$/.test(p.waitMask)
    : !('waitMask' in p)), 'Invalid PUT wait reason mask');
  for (const point of points) {
    const {utcStart, utcEnd, utcUs} = point;
    assert(windows ? Number.isSafeInteger(utcUs) && utcUs > 0 &&
      Number.isFinite(utcStart) && Number.isFinite(utcEnd) &&
      point.at <= utcStart && utcStart <= utcEnd && utcEnd <= point.end &&
      utcUs / 1000 >= row.start - 1 && utcUs / 1000 <= row.end + 2
      : !['utcStart', 'utcEnd', 'utcUs'].some(k => k in point), 'Invalid PUT UTC sample');
  }
  const waits = [];
  const intervals = [];
  for (let i = 1; i < points.length; i++) {
    const a = points[i-1], b = points[i];
    assert(b[counter] >= a[counter], 'Reversed PUT thread counter');
    if (windows) {
      assert(b.utcUs >= a.utcUs, 'Reversed PUT UTC samples');
      assert(b.switches >= a.switches, 'Reversed PUT context switch count');
      // The first read clears earlier reasons. A late acknowledgement
      // is still checked but must not contribute to the save.
      const reasons = waitReasons(b.waitMask);
      assert(reasons.length <= b.switches - a.switches, 'Too many PUT wait reasons');
      if (a !== received) waits.push({from:a === sent ? 'route' : 'ack',
        to:b === received ? 'headers' : 'ack', reasons});
    }
    const idle = b.idle - a.idle;
    assert(a.end <= b.at && idle >= 0 && idle <= b.end - a.at + 0.001,
      'Inconsistent PUT driver poll time');
    if (a !== received) intervals.push({from:a.at, to:b.end, idle});
  }
  for (const t of [resource, network]) {
    assert(t && Number.isFinite(t.requestStart) && Number.isFinite(t.responseStart) &&
      t.requestStart >= 0 && t.responseStart >= t.requestStart, 'Invalid PUT network timestamps');
  }
  const requestMs = network.responseStart - network.requestStart;
  const handlerMs = row.trace.elapsed_us / 1000;
  assert(handlerMs <= requestMs + 1 && requestMs <= responseAt - sentAt + 1, 'PUT network interval outside save');
  assert(Math.abs(requestMs - (resource.responseStart - resource.requestStart)) <= 2 &&
    Number.isFinite(resource.responseEnd) && resource.responseEnd >= resource.responseStart,
    'PUT resource timing mismatch');
  assert(Array.isArray(clocks) && clocks.length === 4, 'Missing PUT clock samples');
  let driver = actions.downloadMs[1], previous = resource.responseEnd;
  let low = -Infinity, high = Infinity;
  for (const sample of clocks) {
    assert(Array.isArray(sample) && sample.length === 3 && sample.every(Number.isFinite), 'Invalid PUT clock sample');
    const [before, now, after] = sample;
    assert(before >= previous && after >= before && now >= driver, 'Unordered PUT clock samples');
    previous = after;
    driver = now;
    low = Math.max(low, now - after);
    high = Math.min(high, now - before);
  }
  // Allow one millisecond of rounding between two page readings. A
  // response cannot reach the driver before the browser receives it.
  const lower = Math.max(low + resource.requestStart - 1, sentAt);
  const upper = Math.min(high + resource.requestStart + 1, responseAt - requestMs);
  assert(lower <= upper, 'PUT clock bounds do not intersect');
  // Each sample pair bounds a period in which the driver spent a
  // known number of milliseconds polling. At most the time outside
  // the inner window could have been spent polling elsewhere.
  function pollBounds(innerStart, innerEnd, outerStart, outerEnd) {
    let min = 0, max = 0;
    for (const {from, to, idle} of intervals) {
      const overlap = (a,b) => Math.max(0, Math.min(b,to) - Math.max(a,from));
      min += Math.max(0, idle - (to - from - overlap(innerStart,innerEnd)));
      max += Math.min(idle, overlap(outerStart,outerEnd));
    }
    return [min, Math.min(max, outerEnd - outerStart)];
  }
  const pollMs = received.idle - sent.idle;
  // One network interval separates dispatch from notification. Even if
  // the driver polled throughout that interval and both clock samples,
  // any excess necessarily fell on one side of the request or the other.
  const uncertainty = sent.end - sent.at + (received.end - received.at);
  const outside = Math.max(0, responseAt - sentAt - requestMs);
  return {
    thread: {
      unit: counter,
      toHeaders: received[counter] - sent[counter],
      // A late ACK is outside the window. Never attribute it to the save.
      toAck: continuedAt <= responseAt ? continued[counter] - sent[counter] : null,
      switches: windows ? {
        toHeaders: received.switches - sent.switches,
        toAck: continuedAt <= responseAt ? continued.switches - sent.switches : null,
        waits,
      } : null,
    },
    pollMs,
    outsideRequestPollMs: [Math.max(0, pollMs - requestMs - uncertainty), Math.min(pollMs, outside)],
    dispatchPollMs: pollBounds(sentAt, lower, sentAt, upper),
    notificationPollMs: pollBounds(upper + requestMs, responseAt, lower + requestMs, responseAt),
    wakeMs: sentAt - start, continueMs: continuedAt - sentAt, requestMs,
    outsideHandlerMs: requestMs - handlerMs,
    dispatchMs: [lower, upper].map(start => start - sentAt),
    notificationMs: [upper, lower].map(start => responseAt - requestMs - start),
  };
}

const evidence = { inputs, filterInput, hostInputs: {}, hosts: {}, scenarios: {}, comparisons: [], rounds: [], overlaps: [], actionOverlaps: [] };
function median(rows, key) {
  const values = rows.map(r => r[key]).sort((a,b) => a-b);
  return (values[Math.floor((count-1)/2)] + values[Math.floor(count/2)]) / 2;
}
for (const [scenario, {metrics}] of Object.entries(workloads)) {
  const serial = samples(scenario, 1), parallel = samples(scenario, 2);
  evidence.overlaps.push(...intervals(parallel));
  const actions = parallel.flatMap(row =>
    Object.entries(row.actions).map(([action, [start, end]]) => ({
      scenario, project:row.project, repeat:row.repeat, round:row.round, slot:row.slot, action,
      ...innerWindow(row, start, end), overlapMs: 0,
    })));
  evidence.actionOverlaps.push(...intervals(actions));
  for (let round = 0; round < count; round++) {
    const pair = parallel.filter(r => r.round === round);
    assert.equal(pair.length, 2, 'Missing benchmark partner');
    assert.deepEqual(pair.map(r => r.project).sort(), ['firefox-smoke', 'ui-tests'], 'Missing cross-browser pair');
    if (scenario === 'save') {
      assert.notEqual(pair[0].driver?.pid, pair[1].driver?.pid, 'Shared PUT driver across parallel browsers');
    }
    // Download follows the real PUT response. Do not delay it to manufacture overlap.
    for (const metric of metrics) {
      const [x, y] = actions.filter(r => r.round === round && r.action === metric);
      const sharedMs = Math.max(0, Math.min(x.end, y.end) - Math.max(x.start, y.start));
      assert(metric === 'downloadMs' || sharedMs > 0, metric + ' did not overlap in round ' + round);
      evidence.rounds.push({scenario, round, metric, sharedMs});
    }
  }
  if (scenario === 'save') {
    for (const row of [...serial, ...parallel]) {
      row.delivery = saveDelivery(row);
    }
  }
  evidence.scenarios[scenario] = {serial, parallel};
  for (const project of ['firefox-smoke', 'ui-tests']) {
    const [one, two] = [serial, parallel].map(run => run.filter(r => r.project === project));
    if (!browserVersions.has(project)) browserVersions.set(project, one[0]?.browser);
    for (const rows of [one, two]) {
      assert.deepEqual(rows.map(r => r.repeat).sort((a,b) => a-b), Array.from({length: count}, (_,i) => i));
      assert.ok(rows.every(r => r.browser === browserVersions.get(project)), 'Mixed browser versions for ' + project);
    }
    const measured = actions.filter(r => r.project === project);
    for (const metric of metrics) {
      const serialMs = median(one, metric), parallelMs = median(two, metric);
      const samples = measured.filter(row => row.action === metric);
      const concurrent = samples.filter(row => row.overlapMs > 0).length;
      const overlapMs = samples.reduce((sum, row) => sum + row.overlapMs, 0);
      evidence.comparisons.push({scenario, project, metric, serialMs, parallelMs,
        ratio: parallelMs / serialMs, concurrent, overlapMs});
    }
  }
}
const {overlaps} = evidence;
const saves = Object.entries(evidence.scenarios.save).flatMap(([mode, samples]) =>
  samples.map(({project, repeat, saveMs, trace, driver, actions, delivery}) => ({
    mode, project, repeat, saveMs, ...delivery, thread:JSON.stringify(delivery.thread), handlerMs:trace.elapsed_us / 1000,
    queueMs:trace.writer_wait_us / 1000, writeMs:trace.document_write_us / 1000,
    reserveWaitMs:trace.reserve_wait_us / 1000, finishWaitMs:trace.finish_wait_us / 1000,
    commitWaitMs:trace.commit_wait_us / 1000,
    ...Object.fromEntries(localPhases.map(key => ['local_' + key + '_ms', trace['local_' + key + '_us'] / 1000])),
    sqlMs:trace.sql_run_us / 1000, transactionMs:trace.transaction_elapsed_us / 1000,
    beginMs:trace.transaction_begin_wait_us / 1000, afterHeadersMs:actions.saveMs[1] - driver.received.at,
  })));
const hostRows = Object.entries(evidence.hosts).flatMap(([file, phases]) =>
  Object.entries(phases).map(([phase, measurements]) => ({file, phase, ...measurements})));
console.table(hostRows);
console.table(saves);
console.table(evidence.comparisons);
console.table(evidence.rounds);
console.table(overlaps);
const path = join(root, 'comparison.json');
const comparison = {...origin, ...evidence};
if (verify) {
  assert.deepEqual(JSON.parse(readFileSync(path, 'utf8')), comparison, 'Timing evidence mismatch');
  console.log('Verified four timing reports and all action intervals for', origin.batch);
} else {
  writeFileSync(path, JSON.stringify(comparison, null, 2));
}
if (!verify && process.env.GITHUB_STEP_SUMMARY) {
  const lines = ['## Calc release timings', '',
    '|Report|Phase|CPU busy (%)|Free memory (MiB)|Matched compiler CPU (ms)|Unmatched processes|Compiler activity|',
    '|---|---|---:|---:|---:|---:|---|',
    ...hostRows.map(h =>
      `|${h.file}|${h.phase}|${h.busyPercent.toFixed(1)}|${h.freeMiB}|${h.compilerMs}|${h.unmatched}|${h.compilerActivity}|`),
    '', '|Scenario|Round|Same action|Shared time (ms)|',
    '|---|---:|---|---:|',
    ...evidence.rounds.map(r => `|${r.scenario}|${r.round}|${r.metric}|${r.sharedMs.toFixed(3)}|`),
    '', '|Project|Action|Serial median (ms)|Parallel median (ms)|Ratio|Concurrent samples|Overlap (ms)|',
    '|---|---|---:|---:|---:|---:|---:|',
    ...evidence.comparisons.map(r => `|${r.project}|${r.metric}|${r.serialMs.toFixed(2)}|${r.parallelMs.toFixed(2)}|${r.ratio.toFixed(2)}|${r.concurrent}/${count}|${r.overlapMs.toFixed(2)}|`),
    '', '|First sample|Second sample|Concurrent (ms)|Cross-browser|', '|---|---|---:|---|',
    ...overlaps.map(w => `|${w.left}|${w.right}|${w.durationMs.toFixed(2)}|${w.crossBrowser ? 'yes' : 'no'}|`), ''];
  appendFileSync(process.env.GITHUB_STEP_SUMMARY, lines.join('\n'));
}
