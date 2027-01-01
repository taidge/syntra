// SHA256SUMS is also checked by coreutils in the final runtime image.
import { createHash } from 'node:crypto';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const manifest = 'SHA256SUMS';

async function inventory(root) {
  const files = [];
  async function visit(dir) {
    for (const entry of await readdir(join(root, dir), { withFileTypes: true })) {
      const path = dir + entry.name;
      if (/[\\\r\n]/.test(path) || (!entry.isDirectory() && !entry.isFile()))
        throw new Error('Unsupported web asset: ' + path);
      if (entry.isDirectory()) await visit(path + '/');
      else if (path !== manifest) files.push(path);
    }
  }
  await visit('');
  const lines = [];
  for (const path of files.sort()) {
    const bytes = await readFile(join(root, path));
    lines.push(createHash('sha256').update(bytes).digest('hex') + '  ' + path + '\n');
  }
  return lines;
}

export async function writeManifest(root) {
  const lines = await inventory(root);
  await writeFile(join(root, manifest), lines.join(''));
  console.log('Indexed ' + lines.length + ' web assets');
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const root = resolve(process.argv[2]);
  const expected = await readFile(join(root, manifest), 'utf8');
  const actual = await inventory(root);
  if (!actual.length || actual.join('') !== expected) {
    const paths = new Set(actual);
    const mismatch = expected.split('\n').find(line => line && !paths.has(line + '\n'));
    throw new Error('Web asset inventory mismatch: ' + (mismatch?.slice(66) || 'unexpected files or invalid manifest'));
  }
  console.log('Verified ' + actual.length + ' web assets');
}
