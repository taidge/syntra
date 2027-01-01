// Compare the same Windows Firefox build, document and worker with and without
// Playwright's Juggler connection. Only disposable test profiles are used.
import assert from 'node:assert/strict';
import { createHash, randomUUID } from 'node:crypto';
import { createServer } from 'node:http';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createReadStream, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { rm } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { createRequire } from 'node:module';

async function probe() {
  const bytes = new Uint8Array([0,97,115,109,1,0,0,0]);
  const response = () => new Response(bytes,{headers:{'Content-Type':'application/wasm'}});
  const outcomes = [];
  for (const attempt of [() => new WebAssembly.Module(bytes), () => WebAssembly.compile(bytes),
                         () => WebAssembly.instantiateStreaming(response())]) {
    try { await attempt(); outcomes.push('compiled'); }
    catch (error) { outcomes.push(String(error)); }
  }
  return outcomes;
}

const worker = `(${probe})().then(r => postMessage(r))`;
const page = `<!doctype html><script>
  const background = new Worker('/worker.js');
  const inWorker = new Promise(resolve => background.onmessage = e => resolve(e.data));
  Promise.all([(${probe})(),inWorker]).then(([page,worker]) =>
    fetch(location.pathname,{method:'POST',body:JSON.stringify({page,worker,ua:navigator.userAgent})}));
</script>`;
const hash = data => createHash('sha256').update(data).digest('hex');
const [, , output, ...installations] = process.argv;
assert(output && installations.length, 'Pass a new results folder and one or more e2e directories');
const folder = resolve(output);
mkdirSync(folder);
const report = {result:'incomplete', script:hash(readFileSync(new URL(import.meta.url))),
  page:hash(page), worker:hash(worker), runs:[]};
const save = () => writeFileSync(join(folder,'results.json'), JSON.stringify(report,null,2));
save();

async function run(firefox, attached, prefs) {
  const profile = mkdtempSync(join(folder, 'profile-'));
  const endpoint = '/' + randomUUID();
  let completed;
  const result = new Promise(resolve => completed = resolve);
  const server = createServer(async (req,res) => {
    if (req.url === '/worker.js') return res.writeHead(200,{'Content-Type':'text/javascript'}).end(worker);
    if (req.url !== endpoint) return res.writeHead(404).end();
    if (req.method === 'GET') return res.writeHead(200,{'Content-Type':'text/html'}).end(page);
    let data = '';
    for await (const chunk of req) data += chunk;
    res.end();
    completed(data);
  });
  let context, child, timer;
  try {
    writeFileSync(join(profile,'user.js'),prefs);
    server.listen(0,'127.0.0.1');
    await once(server,'listening');
    const url = 'http://127.0.0.1:' + server.address().port + endpoint;
    if (attached) {
      context = await firefox.launchPersistentContext(profile,{headless:true});
      await context.pages()[0].goto(url);
    } else {
      child = spawn(firefox.executablePath(),['-no-remote','-headless','-profile',profile,url],
                    {windowsHide:true,stdio:'ignore'});
      await once(child,'spawn');
    }
    const deadline = new Promise((_,reject) => {
      timer = setTimeout(() => reject(new Error('No compiler measurements')),30000);
    });
    return JSON.parse(await Promise.race([result,deadline]));
  } finally {
    clearTimeout(timer);
    server.close();
    server.closeAllConnections();
    if (context) await context.close();
    if (child?.pid && child.exitCode === null && child.signalCode === null) {
      const closed = once(child,'close');
      child.kill();
      await closed;
    }
    await rm(profile,{recursive:true, force:true, maxRetries:12, retryDelay:100});
  }
}

for (const directory of installations) {
  const require = createRequire(resolve(directory,'package.json'));
  const { firefox } = require('playwright');
  const path = firefox.executablePath();
  const driver = require('playwright/package.json').version;
  const xul = createHash('sha256');
  for await (const chunk of createReadStream(join(dirname(path),'xul.dll'))) xul.update(chunk);
  const identity = {driver, engine:xul.digest('hex'), executable:hash(readFileSync(path)),
                    omni:hash(readFileSync(join(dirname(path),'omni.ja')))};
  for (const [baseline,optimizing] of [[null,null],[true,true],[false,true],[true,false],[false,false]]) {
    const prefs = baseline === null ? '' : `user_pref("javascript.options.wasm_baselinejit", ${baseline});
user_pref("javascript.options.wasm_optimizingjit", ${optimizing});
`;
    for (const attached of [false,true]) {
      const row = {...identity,baseline,optimizing,attached,preferences:hash(prefs),
                   ...await run(firefox,attached,prefs)};
      report.runs.push(row);
      save();
      console.log(driver,baseline,optimizing,attached,row.page[0],row.worker[0]);
    }
  }
}
// Keep the raw results even on unexpected engine or worker behavior.
for (const row of report.runs) {
  assert.match(row.ua,/Firefox\/\d+/);
  const answers = [...row.page, ...row.worker];
  assert.equal(row.page.length,3);
  assert.equal(row.worker.length,3);
  assert.equal(new Set(answers).size,1,'Compiler behavior differs by API or context');
  const refusal = 'Error: no WebAssembly compiler available';
  if (row.baseline !== false) assert.equal(answers[0],'compiled');
  else if (!row.optimizing) assert.equal(answers[0],refusal);
  else assert([refusal,'compiled'].includes(answers[0]));
}
report.result='measured';
save();
