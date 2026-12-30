#!/usr/bin/env node
// Bundles the extension and its webview into dist/, and with --tests the tests into out/.
// No source maps: a published package must not carry paths of the machine that built it.
import { build } from 'esbuild';
import { copyFileSync, mkdirSync, readdirSync, rmSync } from 'node:fs';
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
await build({
  ...shared,
  platform: 'browser',
  format: 'iife',
  entryPoints: [at('src/workbench/page/main.ts')],
  outfile: at('dist/workbench.js'),
});
await build({
  ...shared,
  platform: 'browser',
  format: 'iife',
  entryPoints: [at('src/pyproject/page/main.ts')],
  outfile: at('dist/pyproject.js'),
});
// The world of the map is a script of its own, which the page of the workbench fetches when
// somebody first chooses it. Nearly all of it is the library that draws in three dimensions,
// of which only what is used is taken in, so it is the one script that is made small.
await build({
  ...shared,
  platform: 'browser',
  format: 'iife',
  minify: true,
  entryPoints: [at('src/workbench/world/main.ts')],
  outfile: at('dist/world.js'),
});
// The sheets are put together from their parts; nothing in them refers to a file.
for (const page of ['webview', 'settings', 'workbench', 'pyproject']) {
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
    entryPoints: [at('test/e2e/run.ts'), at('test/e2e/suite.ts'), at('test/e2e/reload.ts')],
    outdir: at('out/e2e'),
  });
  // The pages outside the editor, for working on their look: see test/harness/README.md.
  await build({
    ...shared,
    platform: 'browser',
    format: 'iife',
    entryPoints: [at('test/harness/host.ts'), at('test/harness/strip.ts'), at('test/harness/chat.ts'), at('test/harness/pyproject.ts')],
    outdir: at('out/harness'),
  });
  for (const file of ['workbench.html', 'strip.html', 'chat.html', 'pyproject.html', 'theme.css']) {
    copyFileSync(at('test/harness', file), at('out/harness', file));
  }
}
