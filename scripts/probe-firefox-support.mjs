// Paired, disposable Firefox controls. Never enable Marionette in benchmark runs.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { subscribe, unsubscribe } from 'node:diagnostics_channel';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { createInterface } from 'node:readline';

const [, , web, ...installations] = process.argv;
assert(web && installations.length, 'Pass the release web directory and one or more e2e directories');
const sha = bytes => createHash('sha256').update(bytes).digest('hex');
const assets = new Map([
  ['/', 'text/html'], ['/bootstrap.js', 'text/javascript'], ['/assets/site.css', 'text/css'],
  ['/assets/pdf-editor.js', 'text/javascript'], ['/assets/pdf-layer.js', 'text/javascript'], ['/assets/pdf-bridge.js', 'text/javascript'],
  ['/assets/syntra_frontend.js', 'text/javascript'], ['/assets/syntra_frontend_bg.wasm', 'application/wasm'],
].map(([url, contentType]) => [url, {contentType, body:readFileSync(resolve(web,
  url === '/' ? 'index.html' : url.slice(1)))}]));
const identity = {assets:Object.fromEntries([...assets].map(([k,v]) => [k, sha(v.body)])),
  script:sha(readFileSync(new URL(import.meta.url)))};
const origin = 'http://127.0.0.1';
const refusal = 'Error: no WebAssembly compiler available';

async function probe() {
  const bytes = new Uint8Array([0,97,115,109,1,0,0,0]);
  const sample = () => new Response(bytes,{headers:{'Content-Type':'application/wasm'}});
  const result = {};
  const app = await fetch('/assets/syntra_frontend_bg.wasm');
  if (!app.ok) throw new Error('Application module unavailable');
  for (const [key, attempt] of Object.entries({
    application: () => WebAssembly.compileStreaming(app),
    sync: () => new WebAssembly.Module(bytes),
    async: () => WebAssembly.compile(bytes),
    streaming: () => WebAssembly.instantiateStreaming(sample()),
  })) {
    try { await attempt(); result[key] = 'compiled'; }
    catch (error) { result[key] = String(error); }
  }
  return result;
}

const worker = '(' + probe + ')().then(value => postMessage(value))';
const control = 'window.main = (' + probe + ')();' +
  'window.background = new Promise((resolve, reject) => {' +
  'const w = new Worker("/worker.js"); w.onmessage = e => resolve(e.data); w.onerror = reject; });';

async function observe(firefox, driver, mode, traced) {
  const native = {launches:0, listeners:0, dialogs:0};
  const watch = ({process:child}) => child.once('spawn', () => {
    if (child.spawnfile !== firefox.executablePath() || !child.spawnargs.includes('-juggler-pipe')) return;
    native.launches++;
    for (const input of [child.stdout, child.stderr]) {
      createInterface({input}).on('line', line => {
        if (/^\d+\tMarionette\tINFO\tListening on port \d+$/.test(line)) native.listeners++;
        if (/^\d+\tMarionette\tTRACE\tSafe mode detected, suppressing dialog$/.test(line)) native.dialogs++;
      });
    }
  });
  subscribe('child_process', watch);
  let browser;
  try {
    const env = {...process.env, MOZ_DISABLE_SAFE_MODE_KEY:'1',
      MOZ_MARIONETTE_PREF_STATE_ACROSS_RESTARTS:'{"marionette.port":0}'};
    delete env.MOZ_SAFE_MODE_RESTART;
    if (mode === 'restart') env.MOZ_SAFE_MODE_RESTART = '1';
    browser = await firefox.launch({
      headless:true, timeout:20000, env,
      args:mode === 'argument' ? ['-marionette','-safe-mode'] : ['-marionette'],
      firefoxUserPrefs:{'remote.log.level':'Trace', 'javascript.options.wasm_trace_api':traced},
    });
    const page = await browser.newPage();
    const starts = {loader:0, immediate:0, page:0, worker:0};
    const tiers = {loader:[], immediate:[], page:[], worker:[]};
    page.on('console', message => {
      const source = message.location().url;
      const target = source === origin + '/worker.js' ? 'worker'
        : source === origin + '/probe.js' ? 'page'
        : source === origin + '/assets/syntra_frontend.js' ? 'loader'
        : source === origin + '/bootstrap.js' ? 'immediate' : null;
      if (!target || message.type() !== 'warning') return;
      const warning = message.text();
      if (/WebAssembly verbose: .* started"/.test(warning)) starts[target]++;
      const match = /available wasm compilers: tier1=(baseline|none) tier2=(ion|none)/.exec(warning);
      if (match) tiers[target].push(match.slice(1).join('+'));
    });
    await page.route('**/*', route => {
      const {origin:host, pathname} = new URL(route.request().url());
      if (host !== origin) return route.abort();
      if (assets.has(pathname)) return route.fulfill(assets.get(pathname));
      if (pathname === '/worker.js' || pathname === '/probe.js')
        return route.fulfill({contentType:'text/javascript', body:pathname === '/worker.js' ? worker : control});
      return route.abort();
    });
    // Keep the first compilation cold. No diagnostic script runs before
    // the unmodified application has launched or reported a failure.
    await page.goto(origin + '/');
    await page.waitForFunction(() => performance.getEntriesByName('syntra:started').length ||
      document.getElementById('main')?.dataset.startupFailure);
    const startup = await page.evaluate(() => ({
      stages: performance.getEntriesByType('mark').filter(m => m.name.startsWith('syntra:')).map(m => m.name.slice(7)),
      failure: document.getElementById('main')?.dataset.startupFailure ?? null,
      reason: document.getElementById('main')?.dataset.startupReason ?? null,
      immediate: performance.getEntriesByName('syntra:compiler probe')[0]?.detail ?? null,
    }));
    await page.addScriptTag({url:origin + '/probe.js'});
    const results = await page.evaluate(() => Promise.race([
      Promise.all([window.main,window.background]),
      new Promise((_,reject) => setTimeout(() => reject(new Error('Probe timeout')),30000)),
    ]));
    return {...identity, driver, browser:browser.version(), mode, traced, native, starts, tiers, startup,
      page:results[0], worker:results[1]};
  } finally {
    unsubscribe('child_process', watch);
    await browser?.close();
  }
}

for (const directory of installations) {
  const require = createRequire(resolve(directory, 'package.json'));
  const {firefox} = require('playwright');
  const driver = require('playwright/package.json').version;
  const byArgument = new Map();
  for (const mode of ['normal','argument','restart']) {
    const requested = mode !== 'normal';
    let reference;
    for (const traced of [false,true]) {
      const row = await observe(firefox,driver,mode,traced);
      console.log(JSON.stringify(row));
      if (mode === 'argument') byArgument.set(traced, row);
      if (mode === 'restart') assert.deepEqual({...row, mode:'argument'}, byArgument.get(traced),
        'Firefox restart and argument controls disagree');
      assert.deepEqual(row.native, {launches:1,listeners:1,dialogs:Number(requested)});
      assert.deepEqual(row.page, row.worker);
      assert.equal(Object.keys(row.page).length,4);
      assert.equal(new Set(Object.values(row.page)).size,1);
      const answer = row.page.application;
      assert(answer === 'compiled' || (requested && answer === refusal));
      const initial = ['module import', 'WASM request', 'WASM initialization'];
      assert.deepEqual(row.startup, answer === 'compiled'
        ? {stages:[...initial, 'application launch', 'stylesheet setup', 'started'], failure:null, reason:null, immediate:null}
        : {stages:[...initial, 'failed', 'compiler probe'], failure:'WASM initialization',
           reason:'compiler-unavailable', immediate:refusal});
      assert.equal(row.starts.loader, Number(traced));
      assert.equal(row.starts.immediate, Number(traced && answer === refusal));
      assert.deepEqual(row.tiers.immediate, []);
      assert.deepEqual(row.tiers.loader, row.tiers.page.slice(0,1));
      for (const context of ['page','worker']) {
        assert.equal(row.starts[context], traced ? 4 : 0);
        const expected = traced && answer === 'compiled' ? 4 : 0;
        assert.equal(row.tiers[context].length, expected);
        if (expected) {
          assert.equal(new Set(row.tiers[context]).size, 1);
          assert.notEqual(row.tiers[context][0], 'none+none');
        }
      }
      assert.deepEqual(row.tiers.page, row.tiers.worker);
      if (traced) assert.deepEqual(row.page, reference);
      else reference = row.page;
    }
  }
}
