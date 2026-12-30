import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

const EXTENSION = process.cwd();
const read = (path: string): string => readFileSync(join(EXTENSION, path), 'utf8');

// A page whose script is left out of the package works in every checkout and is empty for
// everybody who installs it.
test('every script and sheet that is built is also packed', () => {
  const bundle = read('scripts/bundle.mjs');
  const scripts = [...bundle.matchAll(/outfile: at\('(dist\/[\w.]+)'\)/g)].map((found) => found[1]);
  const pages = /for \(const page of \[([^\]]*)\]\)/.exec(bundle)?.[1] ?? '';
  const sheets = [...pages.matchAll(/'(\w+)'/g)].map((found) => `dist/${found[1]}.css`);
  assert.ok(scripts.length >= 6 && sheets.length >= 4, 'the bundle script is read as it is written');

  const kept = read('.vscodeignore').split('\n').filter((line) => line.startsWith('!dist/')).map((line) => line.slice(1));
  assert.deepEqual(kept.sort(), [...scripts, ...sheets].sort());
});
