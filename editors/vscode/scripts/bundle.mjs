#!/usr/bin/env node
// Bundles the extension and its webview into dist/, and with --tests the tests into out/.
// No source maps: a published package must not carry paths of the machine that built it.
import { build } from 'esbuild';
import { mkdirSync, readdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const at = (...parts) => join(root, ...parts);
const tests = process.argv.includes('--tests');

const shared = {
  bundle: true,
  logLevel: 'warning',
  legalComments: 'none',
  sourcemap: false,
  target: 'es2022',
};
const node = { ...shared, platform: 'node', format: 'cjs', external: ['vscode'] };

rmSync(at('dist'), { recursive: true, force: true });
mkdirSync(at('dist'), { recursive: true });
await build({ ...node, entryPoints: [at('src/extension.ts')], outfile: at('dist/extension.js') });
await build({
  ...shared,
  platform: 'browser',
  format: 'iife',
  entryPoints: [at('src/webview/main.ts')],
  outfile: at('dist/webview.js'),
});
await build({
  ...shared,
  platform: 'browser',
  format: 'iife',
  entryPoints: [at('src/settings/page/main.ts')],
  outfile: at('dist/settings.js'),
});
// The sheets are put together from their parts; nothing in them refers to a file.
for (const page of ['webview', 'settings']) {
  await build({ ...shared, entryPoints: [at(`src/webview/style/${page}.css`)], outfile: at(`dist/${page}.css`) });
}

if (tests) {
  rmSync(at('out'), { recursive: true, force: true });
  const unit = readdirSync(at('test/unit')).filter((file) => file.endsWith('.test.ts'));
  await build({
    ...node,
    entryPoints: unit.map((file) => at('test/unit', file)),
    outdir: at('out/unit'),
  });
  await build({
    ...node,
    external: ['vscode', '@vscode/test-electron'],
    entryPoints: [at('test/e2e/run.ts'), at('test/e2e/suite.ts')],
    outdir: at('out/e2e'),
  });
}
