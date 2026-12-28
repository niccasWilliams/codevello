// Publishes the extension's packages to the Marketplace and waits until it offers all of them.
//   usage: node scripts/publish-vscode-packages.mjs <folder-of-vsix> [--pre-release]
//
// vsce says "Published" as soon as an upload is taken. The Marketplace checks a new version for some
// minutes, and packages for other platforms that arrive meanwhile can be lost without an error: of
// 0.1.0 it kept one of six. So one package goes first, the others follow once it is offered, and what
// is missing in the end is uploaded again. A package that is there is skipped, so the job can be
// run again at any time.
import { spawnSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const EXTENSION = join(import.meta.dirname, '..', 'editors', 'vscode');
const GALLERY = 'https://marketplace.visualstudio.com/_apis/public/gallery/publishers';
const ROUNDS = 3;
const WAIT_MS = 15 * 60_000;
const PAUSE_MS = 20_000;

/** The packages of a version in a folder, by the platform in their name. */
export function packagesIn(files, name, version) {
  const start = `${name}-`;
  const end = `-${version}.vsix`;
  return files
    .filter((file) => file.startsWith(start) && file.endsWith(end) && file.length > start.length + end.length)
    .map((file) => ({ file, target: file.slice(start.length, -end.length) }))
    .sort((a, b) => a.target.localeCompare(b.target));
}

/**
 * Uploads what is not offered yet, the first package on its own, until everything is there.
 * Returns the platforms still missing after the last round.
 */
export async function publishAll({ packages, upload, isOffered, wait, rounds = ROUNDS, log = console.log }) {
  const missingOf = async (some) => {
    const offered = await Promise.all(some.map(isOffered));
    return some.filter((_, index) => !offered[index]);
  };
  const settle = async (some) => {
    let missing = await missingOf(some);
    while (missing.length > 0 && (await wait())) {
      missing = await missingOf(missing);
    }
    return missing;
  };
  let missing = await missingOf(packages);
  if (missing.length === packages.length && packages.length > 1) {
    const [first] = packages;
    log(`${first.target} goes first; the others follow once the Marketplace offers it`);
    upload([first]);
    await settle([first]);
    missing = await missingOf(packages);
  }
  for (let round = 1; missing.length > 0 && round <= rounds; round += 1) {
    log(`round ${round}: ${missing.map((entry) => entry.target).join(', ')}`);
    upload(missing);
    missing = await settle(missing);
  }
  return missing.map((entry) => entry.target);
}

async function main() {
  const [folder, ...flags] = process.argv.slice(2);
  if (folder === undefined || flags.some((flag) => flag !== '--pre-release')) {
    throw new Error('usage: node scripts/publish-vscode-packages.mjs <folder-of-vsix> [--pre-release]');
  }
  const { publisher, name, version } = JSON.parse(readFileSync(join(EXTENSION, 'package.json'), 'utf8'));
  const packages = packagesIn(readdirSync(folder), name, version);
  if (packages.length === 0) {
    throw new Error(`no package of ${name} ${version} in ${folder}`);
  }
  let deadline = 0;
  const missing = await publishAll({
    packages,
    upload: (some) => {
      const paths = some.map((entry) => resolve(folder, entry.file));
      const args = ['--no-install', 'vsce', 'publish', '--oidc', '--skip-duplicate', ...flags, '--packagePath', ...paths];
      const { status } = spawnSync('npx', args, { cwd: EXTENSION, stdio: 'inherit' });
      if (status !== 0) {
        throw new Error(`vsce ended with ${String(status)}`);
      }
      deadline = Date.now() + WAIT_MS;
    },
    isOffered: async ({ target }) => {
      const url = `${GALLERY}/${publisher}/vsextensions/${name}/${version}/vspackage?targetPlatform=${target}`;
      try {
        // Only the answer matters. A HEAD request is refused, so the package is not read further.
        const response = await fetch(url, { signal: AbortSignal.timeout(30_000) });
        await response.body?.cancel();
        return response.status === 200;
      } catch {
        return false;
      }
    },
    wait: async () => {
      if (Date.now() >= deadline) {
        return false;
      }
      await new Promise((done) => setTimeout(done, PAUSE_MS));
      return true;
    },
  });
  if (missing.length > 0) {
    console.log(`::error title=Marketplace release incomplete::Not offered: ${missing.join(', ')}. Run this job again; what is there is skipped.`);
    process.exitCode = 1;
    return;
  }
  console.log(`The Marketplace offers ${name} ${version} for ${packages.map((entry) => entry.target).join(', ')}`);
}

if (process.argv[1] !== undefined && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await main();
}
