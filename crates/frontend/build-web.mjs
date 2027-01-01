import { cp, readFile, writeFile } from 'node:fs/promises';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';
import { writeManifest } from './web-manifest.mjs';

const source = dirname(fileURLToPath(import.meta.url));
const assets = resolve(process.argv[2]);
const web = dirname(assets);
if (assets !== join(web, 'assets')) throw new Error('Expected a web root with an assets subdirectory');
await cp(join(source, '../../static'), web, { recursive: true });
// Keep the original cascade order and relative URLs with one shell request.
const styles = ['main.css', 'sapid.css', 'semantic-layout.css', 'shell-layout.css',
  'calc-files-layout.css', 'editors-layout.css', 'ui-consistency.css'];
const css = await Promise.all(styles.map(name =>
  readFile(name === 'sapid.css' ? join(assets, name) : join(source, 'assets', name), 'utf8')));
await writeFile(join(assets, 'site.css'), css.join('\n'));
await cp(join(source, 'assets'), assets, {
  recursive: true,
  filter: path => !styles.includes(basename(path)),
});

const ui = join(source, '../pdf-ui');
await writeFile(join(assets, 'pdf-layer.js'), 'export ' + await readFile(join(ui, 'text-layer.js'), 'utf8'));
await writeFile(join(assets, 'pdf-editor.css'), (await readFile(join(ui, 'text-layer.css'), 'utf8')) +
  (await readFile(join(source, 'assets/pdf-editor.css'), 'utf8')));

// Each navigation and Calc worker loads the same wasm-bindgen module graph.
// Bundle its relative snippets once to keep cold loads within the asset budget.
// Keep the ESM entry next to its WASM so import.meta.url works in both contexts.
const glue = join(assets, 'syntra_frontend.js');
await build({
  entryPoints: [glue],
  bundle: true,
  format: 'esm',
  platform: 'browser',
  target: 'es2022',
  external: ['/assets/*'],
  outfile: glue,
  allowOverwrite: true,
});
await writeManifest(web);
