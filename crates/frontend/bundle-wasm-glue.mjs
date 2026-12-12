import { resolve } from 'node:path';
import { build } from 'esbuild';

// Each navigation and Calc worker loads the same wasm-bindgen module graph.
// Bundle its relative snippets once to keep cold loads within the asset budget.
// Keep the ESM entry next to its WASM so import.meta.url works in both contexts.
if (!process.argv[2]) throw new Error('Pass the browser assets output directory.');
const glue = resolve(process.argv[2], 'syntra_frontend.js');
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
