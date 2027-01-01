import { test as base, type APIRequestContext, type FileChooser, type Page } from '@playwright/test';
import { createHash } from 'node:crypto';
import { platform, release } from 'node:os';

type Input = { name: string; mimeType: string; buffer: Buffer };

// Keep the observation next to the actual request. A later read of the
// original file cannot establish which revision was submitted.
function record(input: {route:'api' | 'chooser'; name:string; size:number; sha256:string}) {
  base.info().annotations.push({type:'office-input', description:JSON.stringify(input)});
}

export async function postOffice(request: APIRequestContext, options: {
  headers: Record<string,string>; multipart: {file:Input; parent_id?:string};
}) {
  const {name,buffer} = options.multipart.file;
  record({route:'api', name, size:buffer.length, sha256:createHash('sha256').update(buffer).digest('hex')});
  return request.post('/api/v1/files/upload', options);
}

export async function chooseOffice(chooser: FileChooser, path: string) {
  // Use a real file selection. Snapshot the File before the app clears the input.
  const captured = await chooser.element().evaluateHandle(input => {
    const selection: {file?:File} = {};
    input.addEventListener('change', () => {
      selection.file = (input as HTMLInputElement).files?.[0];
    }, {capture:true, once:true});
    return selection;
  });
  await chooser.setFiles(path);
  const file = await captured.evaluate(async ({file}) => {
    if (!file) throw new Error('File chooser did not deliver a file');
    const digest = await crypto.subtle.digest('SHA-256', await file.arrayBuffer());
    const sha256 = Array.from(new Uint8Array(digest), n => n.toString(16).padStart(2,'0')).join('');
    return {name:file.name, size:file.size, sha256};
  });
  await captured.dispose();
  record({route:'chooser', ...file});
}

export async function recordOfficeEnvironment(page: Page) {
  const info = base.info();
  const browser = page.context().browser()!;
  const display = await page.evaluate(() => ({
    locale:navigator.language, timezone:Intl.DateTimeFormat().resolvedOptions().timeZone,
    width:innerWidth, height:innerHeight, scale:devicePixelRatio,
  }));
  info.annotations.push({type:'office-environment', description:JSON.stringify({
    instance:info.config.metadata.instance, id:info.testId,
    os:platform() + ' ' + release(), node:process.version, arch:process.arch,
    browser:browser.browserType().name(), version:browser.version(), ...display,
  })});
}

export const test = base.extend({
  page: async ({page}, use, info) => {
    await use(page);
    if (info.status === 'passed' && (info.annotations.some(a => a.type === 'office-input') ||
        info.attachments.some(a => a.name === 'browser-paths.json' || a.name === 'browser-overflow.json'))) {
      await recordOfficeEnvironment(page);
    }
  },
});
