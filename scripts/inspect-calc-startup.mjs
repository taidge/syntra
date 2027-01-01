// Inspect a first run even when the test or its navigation did not finish.
// Only page performance marks share a clock with the transfer timestamps.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { annotations, calcSources, checkFirefoxProfile, checkFirstSheet, digest, filterInput } from './calc-evidence.mjs';

const refusal = 'Error: no WebAssembly compiler available';
const wasm = '/assets/syntra_frontend_bg.wasm';

const prefix = 'Calc identifies WASM startup failure ';
const init = 'WASM initialization';
// Check the observed failure against the case, including transfers that can
// fail with different browser exceptions. Counting test names misses swaps.
const shared = new Map([
  ['during module import', ['module import', null, 'SyntaxError']],
  ['during WASM request', ['WASM request', 503, 'Error']],
  ['during WASM initialization', [init, 200, 'CompileError']],
  ['during application launch', ['application launch', 200, 'Error']],
  ['during transport before headers', ['WASM request', null, 'TypeError', 'network']],
  ['after headers during a partial transfer', [init, 200, null, 'network']],
  ['after headers before a successful transfer ends', [init, 200, 'LinkError']],
  ['when the compiler is unavailable', [init, 200, 'Error', 'both-compiled']],
  ['with a transient compiler refusal', [init, 200, 'Error', 'recovered']],
  ['with recovery after two page refusals', [init, 200, 'Error', 'recovered-after-worker']],
  ['with a page-only compiler refusal', [init, 200, 'Error', 'page-refused']],
]);
const firefox = new Map([
  ...shared,
  ['with Firefox WebAssembly disabled @firefox-only', ['WebAssembly support', null, 'Error', 'api-unavailable']],
  ['with both Firefox compilers disabled @firefox-only', [init, 200, 'Error', 'both-refused']],
]);
const controlsFor = project => project === 'firefox-smoke' ? firefox : shared;

function checkControl(record, title, project, metadata) {
  const key = title.slice(prefix.length).replace(/ @ui$/, '');
  const expected = controlsFor(project).get(key);
  assert(expected && record.failure, 'Unknown or unexpectedly successful control ' + title);
  const [phase, status, exception, outcome] = expected;
  const f = record.failure;
  assert.equal(f.phase, phase, 'Wrong startup phase for ' + key);
  const reload = phase === 'application launch';
  assert.equal(record.navigation, reload ? 2 : 1, 'Wrong startup navigation');
  assert.equal(record.navigationType, reload ? 'reload' : 'navigate', 'Wrong startup navigation type');
  assert.equal(f.status, status);
  assert(f.exception && (!exception || f.exception === exception), 'Wrong exception for ' + key);
  if (record.compiler) assert.equal(record.compiler.worker.result,
    outcome === 'both-refused' ? 'refused' : 'compiled', 'Wrong worker probe outcome');
  assert.equal(f.networkError ? 'network' : record.compiler?.outcome ?? f.reason, outcome,
    'Wrong startup outcome for ' + key);
  checkFirefoxProfile(project, record, metadata, outcome);
  if (outcome === 'network') assert(!f.finished);
  if (record.compiler) assert(f.finished && record.request.expectedBytes > 0
    && record.transfer?.encodedBodySize === record.request.expectedBytes);
  if (exception === 'LinkError') assert(f.finished && f.afterEndMs < 0);
  return key;
}

function inspect(data, annotations) {
  const { navigation, phase, browser, profile, elapsedBeforeMs, timeoutMs, remainingAtStartMs,
    elapsedMs, tailMs, stages, requests, transfers, errors, pendingOnExit, ready } = data;
  const request = requests[wasm];
  const matches = transfers.filter(t => t.path === wasm);
  const transfer = matches.length === 1 ? matches[0] : null;
  const failed = stages.find(s => s.name === 'failed');
  const offset = time => failed && request.status != null && time > 0 ? failed.ms - time : null;
  if (ready) {
    assert.deepEqual(stages.map(s => s.name), [
      'module import', 'WASM request', 'WASM initialization',
      'application launch', 'stylesheet setup', 'started',
    ]);
    assert(!failed && phase === 'ready' && !errors.length && !pendingOnExit.length);
    assert(request.status === 200 && request.finished && !request.failure);
    assert(transfer?.decodedBodySize > 0, 'missing or ambiguous WASM transfer');
    if (request.expectedBytes) assert.equal(transfer.encodedBodySize, request.expectedBytes);
  }
  const unavailable = phase === 'WASM initialization' && failed?.error === 'Error'
    && errors.some(message => message.includes(refusal));
  const noApi = phase === 'WebAssembly support' && failed?.error === 'Error'
    && errors.some(message => message.includes('WebAssembly API unavailable'));
  const probes = stages.filter(s => s.name === 'compiler probe');
  assert.equal(probes.length, unavailable ? 1 : 0, 'Unexpected or missing immediate compiler probe');
  let compiler;
  if (unavailable) {
    assert(Number.isFinite(failed.ms) && failed.ms >= 0 && Number.isFinite(probes[0].ms)
      && probes[0].ms >= failed.ms && probes[0].result, 'Invalid immediate compiler probe');
    assert(data.compilerProbe, 'Missing same-page compiler probe after network observation');
    const immediate = probes[0].result;
    const later = data.compilerProbe;
    assert(Number.isFinite(data.compilerProbeMs) && data.compilerProbeMs >= probes[0].ms,
      'Compiler probe timestamps out of order');
    const worker = data.workerProbe;
    assert(worker && ['compiled','refused','other-error','worker-error','timeout','unavailable','no-budget'].includes(worker.result),
      'Missing or invalid worker probe');
    if (['no-budget','unavailable'].includes(worker.result)) assert.equal(worker.ms, undefined);
    else assert(Number.isFinite(worker.ms) && worker.ms >= data.compilerProbeMs, 'Worker probe timestamp out of order');
    const twice = immediate === refusal && later === refusal;
    const followup = worker.pageAfter;
    let outcome;
    if (twice && worker.result === 'compiled') {
      assert(followup && typeof followup.result === 'string' && followup.result,
        'Missing compiler probe after worker');
      assert(Number.isFinite(followup.ms) && followup.ms >= worker.ms, 'Page probe precedes worker reply');
      outcome = followup.result === refusal ? 'page-refused'
        : followup.result === 'compiled' ? 'recovered-after-worker' : 'other-error';
    } else {
      assert.equal(followup, undefined, 'Unexpected compiler probe after worker');
      if (twice) outcome = worker.result === 'refused' ? 'both-refused' : 'worker-inconclusive';
      else if (later === 'compiled' && immediate === refusal) outcome = 'recovered';
      else if (later === 'compiled' && immediate === 'compiled') outcome = 'both-compiled';
      else outcome = immediate === 'compiled' && later === refusal ? 'late-refusal' : 'other-error';
    }
    compiler = { immediate, later, worker, outcome, intervalMs:data.compilerProbeMs - probes[0].ms };
  } else {
    assert.equal(data.compilerProbe, undefined);
    assert.equal(data.compilerProbeMs, undefined);
    assert.equal(data.workerProbe, undefined, 'Unexpected worker probe');
  }
  if (noApi) {
    assert.deepEqual(stages.map(s => s.name), ['WebAssembly support', 'failed']);
    assert.deepEqual(request, {});
    assert.deepEqual(requests['/assets/syntra_frontend.js'], {});
    assert.deepEqual(transfers.map(t => t.path), ['/bootstrap.js']);
  }
  const failure = failed && {
    navigation, phase, exception: failed.error,
    ...(unavailable ? {reason:'compiler-unavailable'} : noApi ? {reason:'api-unavailable'} : {}),
    status: request.status ?? null,
    afterHeadersMs: offset(transfer?.responseStart), afterEndMs: offset(transfer?.responseEnd),
    pendingOnExit: pendingOnExit.includes(wasm), finished: request.finished === true,
    networkError: request.failure ?? null,
  };
  assert.deepEqual(data.failure, failure, 'failure disagrees with page clock or final request');
  if (failure) {
    const index = annotations.findIndex(a => a.navigation === navigation);
    assert(index >= 0, 'missing calc-startup annotation');
    assert.deepEqual(annotations.splice(index, 1)[0], failure);
    assert(!ready);
  }
  assert.equal(remainingAtStartMs, timeoutMs ? Math.max(0, timeoutMs - elapsedBeforeMs) : null);
  return { browser, profile, firefoxProfile:data.firefoxProfile, compilerEvents:data.compilerEvents,
    navigation, navigationType:data.navigationType, phase, ready, remainingAtStartMs, elapsedMs, tailMs, errors,
    pendingOnExit, request, transfer, stages, compiler, failure };
}

function* scans(suite, metadata = suite.config.metadata, pair = false) {
  for (const nested of suite.suites ?? []) yield* scans(nested, metadata, pair);
  for (const spec of suite.specs ?? []) {
    const control = spec.title.startsWith(prefix);
    const cold = spec.title.startsWith('Calc records cold startup');
    const filter = spec.title.startsWith('Calc separates manual hiding from filter history');
    for (const test of spec.tests) for (const result of test.results) {
      if (pair) assert(cold || filter, 'Unrelated workload');
      const context = { project: test.projectName, title: spec.title, start: result.startTime,
        retry: result.retry, status: result.status, control };
      const failures = annotations(result, 'calc-startup');
      const records = result.attachments.filter(a => a.name === 'calc-startup');
      if (!records.length && (control || cold || filter || failures.length)) {
        yield { ...context, missing: true, annotations: failures };
        continue;
      }
      if (control || cold || filter) assert.equal(records.length, 1, 'Ambiguous startup evidence');
      for (const item of records) {
        const data = JSON.parse(Buffer.from(item.body, 'base64').toString('utf8'));
        if (cold || filter) {
          // The environment fixture runs only on success. A later edit may
          // fail even when the initial sheet was loaded successfully.
          if (data.ready && result.status === 'passed') checkFirstSheet(result, test.projectName, metadata, data);
          else assert.equal(data.navigation, 1);
          context.kind = cold ? 'cold' : 'filter';
        }
        const record = inspect(data, failures);
        if (control) context.scenario = checkControl(record, spec.title, test.projectName, metadata);
        yield { ...context, ...record };
      }
      assert.equal(failures.length, 0, 'unmatched calc-startup annotation');
    }
  }
}

function compareFirefox(files) {
  assert.equal(files.length, 2, 'Pass two Firefox reports');
  const runs = files.map(file => {
    const source = readFileSync(file);
    const report = JSON.parse(source);
    const { stats, config: { version, metadata } } = report;
    const { benchmark, instance, actualWorkers } = metadata;
    assert.equal(metadata.traceCompilers, false, 'Do not compare traced startup timings');
    assert.deepEqual(benchmark.calcSources, calcSources, 'Different Calc test sources');
    assert(instance && version && benchmark.cpu && benchmark.os && metadata.node && metadata.arch);
    assert(actualWorkers > 0 && actualWorkers === report.config.workers);
    for (const key of ['server', 'bootstrap', 'glue', 'wasm']) assert.match(benchmark[key], /^[a-f0-9]{64}$/i);
    assert(!report.errors.length && !stats.skipped && !stats.unexpected && !stats.flaky);
    const samples = { cold: [], filter: [] };
    let browser, bytes, firefoxProfile;
    for (const r of scans(report, metadata, true)) {
      assert(r.project === 'firefox-smoke' && r.profile === 'release' && !r.control);
      assert(r.status === 'passed' && !r.retry && r.ready && r.request.expectedBytes > 0);
      browser ??= r.browser;
      firefoxProfile ??= r.firefoxProfile;
      assert.deepEqual(r.firefoxProfile, firefoxProfile, 'Different profiles in one Firefox run');
      bytes ??= r.request.expectedBytes;
      assert(browser && browser === r.browser && bytes === r.request.expectedBytes);
      assert(Number.isFinite(r.elapsedMs) && r.elapsedMs > 0);
      samples[r.kind].push(r.elapsedMs);
    }
    const count = samples.cold.length;
    assert(count && count === samples.filter.length && stats.expected === count * 2);
    const times = {};
    for (const [kind, values] of Object.entries(samples)) {
      values.sort((a,b) => a-b);
      const median = (values[Math.floor((count-1)/2)] + values[Math.floor(count/2)]) / 2;
      times[kind] = { median, p95: values[Math.ceil(.95*count)-1], max: values.at(-1) };
    }
    const start = Date.parse(stats.startTime);
    return { file, sha256: digest(source), instance, browser, firefoxProfile, playwright: version, start,
      end: start + stats.duration, times, workload: { benchmark, node: metadata.node,
        arch: metadata.arch, workers: actualWorkers, count, bytes } };
  });
  const [a, b] = runs;
  assert.deepEqual(a.workload, b.workload, 'Different builds, hosts or workloads');
  assert(a.instance !== b.instance && a.browser !== b.browser, 'Expected distinct sessions and versions');
  const overlapMs = Math.min(a.end, b.end) - Math.max(a.start, b.start);
  assert(overlapMs > 0, 'Runs did not overlap');
  console.log(JSON.stringify({ input: filterInput, overlapMs, runs }, null, 2));
}

const files = process.argv.slice(2);
if (files[0] === '--compare-firefox') compareFirefox(files.slice(1));
else inspectReports(files);

function inspectReports(files) {
  const verify = files[0] === '--verify';
  let timing;
  const saved = new Map(), pending = new Set(), coverage = new Map();
  if (verify) {
    const [, index, comparison] = files.splice(0, 3);
    for (const line of readFileSync(index, 'utf8').trim().split(/\r?\n/)) {
      const item = JSON.parse(line);
      assert(!saved.has(item.file), 'Duplicate first-run entry ' + item.file);
      saved.set(item.file, line);
    }
    timing = JSON.parse(readFileSync(comparison, 'utf8'));
    for (const hash of Object.values(timing.inputs)) pending.add(hash);
    assert.equal(pending.size, 4, 'Expected four distinct timing reports');
    for (const project of ['firefox-smoke', 'ui-tests']) coverage.set(project, { cold: false, controls: new Set() });
  }
  assert(files.length, 'Pass one or more Playwright JSON reports');
  for (const file of files) {
    const source = readFileSync(file);
    const report = JSON.parse(source);
    const records = Array.from(scans(report));
    const controls = records.filter(r => r.control && !r.missing);
    const observed = records.filter(r => !r.control && !r.missing);
    const incidents = observed.filter(r => !r.ready);
    const missing = records.filter(r => r.missing);
    const summary = { file, sha256: digest(source),
      stats: report.stats, controls: controls.length, ready: observed.length - incidents.length,
      missing: missing.length, incidents: incidents.length, records };
    const line = JSON.stringify(summary);
    if (verify) {
      assert.equal(line, saved.get(file), 'Changed or missing startup evidence for ' + file);
      saved.delete(file);
      pending.delete(summary.sha256);
      if (records.length) {
        const machine = report.config.metadata.benchmark;
        assert.deepEqual(machine.calcSources, calcSources, 'Different startup test sources');
        assert.deepEqual(machine.calcSources, timing.calcSources, 'Startup and timings use different tests');
        for (const key of ['server','bootstrap','glue','wasm','os','cpu','commit','runId']) {
          assert.equal(machine[key], timing[key], 'Startup and Calc timing evidence differ on ' + key);
        }
      }
      for (const r of records) {
        const group = coverage.get(r.project);
        if (!group || r.missing) continue;
        assert.equal(r.profile, 'release');
        const sample = timing.scenarios.filter.serial.find(s => s.project === r.project);
        assert.equal(r.browser, sample.browser, 'Startup and timing reports use different browsers');
        const traced = r.project !== 'firefox-smoke' || report.config.metadata.traceCompilers;
        if (traced && r.control) group.controls.add(r.scenario);
        if (traced && r.ready && r.kind === 'cold') group.cold = true;
      }
    } else {
      console.log(line);
    }
    if (missing.length || incidents.length || report.errors.length || report.stats.unexpected || report.stats.flaky
        || records.some(r => r.retry || r.status !== 'passed'))
      process.exitCode = 1;
  }
  if (verify) {
    assert.equal(saved.size, 0, 'Missing original Playwright reports');
    assert.equal(pending.size, 0, 'Timing evidence is missing from the first runs');
    for (const [project, group] of coverage) {
      assert(group.cold, 'Missing release cold start for ' + project);
      assert.deepEqual(group.controls, new Set(controlsFor(project).keys()), 'Incomplete startup controls for ' + project);
    }
    console.log('Verified startup records and four timing inputs across', files.length, 'first runs');
  }
}
