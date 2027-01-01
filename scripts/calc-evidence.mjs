import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createHash } from 'node:crypto';

export const digest = bytes => createHash('sha256').update(bytes).digest('hex');
// Bind timings to the checked-out actions and launch configuration, including
// when a second Playwright installation supplies a different browser build.
const files = JSON.parse(readFileSync(new URL('./calc-sources.json', import.meta.url)));
export const calcSources = Object.fromEntries(files.map(name =>
  [name, digest(readFileSync(new URL('../e2e/' + name, import.meta.url))).toUpperCase()]));

const bytes = readFileSync(new URL('../crates/export/tests/fixtures/filtered.xlsx', import.meta.url));
export const filterInput = { name: 'filtered.xlsx', route: 'api', size: bytes.length, sha256: digest(bytes) };

export function annotations(result, type) {
  return result.annotations.filter(a => a.type === type).map(a => JSON.parse(a.description));
}

// Persisted overrides are evidence about the launched test process only.
// Preserve unexpected values on real incidents, require the stated conditions
// for comparisons and controls, and never accept raw profile details.
export function checkFirefoxProfile(project, data, metadata, outcome) {
  const profile = data.firefoxProfile;
  const trace = metadata.traceCompilers;
  assert.equal(typeof trace, 'boolean', 'Missing compiler trace setting');
  if (!trace) assert.equal(data.compilerEvents, undefined, 'Unexpected compiler events');
  if (project !== 'firefox-smoke') {
    assert(!trace, 'Tracing requires Firefox');
    assert.equal(profile, undefined, 'Unexpected Firefox profile');
    return;
  }
  assert(profile && typeof profile.build === 'string', 'Missing Firefox profile');
  const { build, invalidateCaches } = profile;
  assert.match(build, /^\d+(?:\.\d+)+(?:[ab]\d+)?_\d+\/\d+$/, 'Invalid Firefox build');
  assert.equal(build.split('_')[0], data.browser, 'Firefox profile version mismatch');
  assert.equal(typeof invalidateCaches, 'boolean');
  const disabled = outcome === 'both-refused' ? false : null;
  assert.deepEqual(profile, {build, invalidateCaches, trace:trace ? true : null, safeModeArgument:false,
    wasm:outcome === 'api-unavailable' ? false : null, baseline:disabled, optimizing:disabled},
    'Unexpected Firefox profile or overrides');
  if (!trace) return;

  // Successful selection reports availability, not which tier executed.
  // A mocked API bypasses the native entry point entirely.
  const calls = outcome === 'both-refused' ? ['loader', 'immediate', 'later', 'worker']
    : outcome === 'both-compiled' ? ['immediate', 'later', 'worker']
    : outcome === 'recovered' ? ['later', 'worker']
    : outcome === 'recovered-after-worker' ? ['worker', 'recheck']
    : outcome === 'page-refused' ? ['worker']
    : data.ready || data.failure?.exception === 'CompileError' ||
      (data.phase === 'WASM initialization' && outcome === 'network') ? ['loader'] : [];
  const events = data.compilerEvents;
  assert(Array.isArray(events), 'Missing compiler events');
  let i = 0;
  for (const source of calls) {
    assert.equal(events[i++], source + ':start', 'Wrong native compiler call');
    if (outcome !== 'both-refused') {
      assert(['baseline', 'ion', 'baseline+ion'].some(tier => events[i] === source + ':' + tier),
        'Missing or invalid available tiers for ' + source);
      i++;
    }
  }
  assert.equal(i, events.length, 'Unexpected compiler events');
}

// Both startup experiments and the timed filter actions use the same first sheet.
export function checkFirstSheet(result, project, metadata, startup) {
  assert.equal(startup.navigation, 1);
  checkFirefoxProfile(project, startup, metadata);
  assert.deepEqual(annotations(result, 'office-input'), [filterInput]);
  const envs = annotations(result, 'office-environment');
  assert.equal(envs.length, 1);
  const [env] = envs;
  assert.equal(env.version, startup.browser);
  assert.equal(env.browser, project === 'ui-tests' ? 'chromium' : 'firefox');
  assert.equal(env.instance, metadata.instance);
  assert.equal(env.os, metadata.benchmark.os);
  assert.equal(env.node, metadata.node);
  assert.equal(env.arch, metadata.arch);
}
