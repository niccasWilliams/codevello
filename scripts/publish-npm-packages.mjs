// Publishes the platform packages, waits until npm hands them out, then the launcher.
//   usage: node scripts/publish-npm-packages.mjs <packages-dir> <dist-tag>
//
// npm says "published" as soon as an upload is taken. The larger a package, the longer it checks it
// before anybody can fetch it. The launcher is small and was there minutes before its
// platforms. Whoever installs in between gets a launcher without a program, because npm leaves out an
// optional dependency it cannot fetch without a word. So the launcher goes last, and only once the
// file of every platform package can be fetched. That npm lists a version is not enough: it
// does so earlier. What is published is skipped, so the job can be run again at any time.
import { spawnSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(import.meta.dirname, '..');
const REGISTRY = process.env['npm_config_registry'] ?? 'https://registry.npmjs.org';
const WAIT_MS = 25 * 60_000;
const PAUSE_MS = 15_000;

const idOf = (entry) => `${entry.name}@${entry.version}`;

/** The platform packages the launcher asks for that are not in `packages` in the same version. */
export function unmatched(launcher, packages) {
  const built = new Set(packages.map(idOf));
  return Object.entries(launcher.optionalDependencies ?? {})
    .map(([name, version]) => `${name}@${version}`)
    .filter((id) => !built.has(id));
}

/** Whether npm refused only because the version is there: a step before was cut off, or its answer was. */
export const isConflict = (output) =>
  /EPUBLISHCONFLICT|cannot publish over (?:the )?(?:previously|existing)/i.test(output);

/**
 * Publishes `packages`, waits until all of them can be fetched, and publishes `launcher`. Throws with
 * what is missing; the launcher was not touched then.
 */
export async function release({ launcher, packages, publish, isServed, wait, log = console.log }) {
  const refused = [];
  for (const entry of packages) {
    if (!(await publish(entry))) {
      refused.push(idOf(entry));
    }
  }
  if (refused.length > 0) {
    throw new Error(`npm refused ${refused.join(', ')}, so the launcher was held back. Solve what npm names above.`);
  }
  let missing = packages;
  for (;;) {
    const served = await Promise.all(missing.map(isServed));
    missing = missing.filter((_, index) => !served[index]);
    if (missing.length === 0) {
      break;
    }
    log(`npm does not hand out yet: ${missing.map(idOf).join(', ')}`);
    if (!(await wait())) {
      throw new Error(
        `npm took ${missing.map(idOf).join(', ')} and does not hand it out yet, so the launcher was held back. It may only need more time.`,
      );
    }
  }
  log('Every platform package can be fetched');
  if (!(await publish(launcher))) {
    throw new Error(`npm refused ${idOf(launcher)}. The platform packages are there. Solve what npm names above.`);
  }
}

/** Asks as an installation does: for the list of versions, then for the file it names. */
export async function isServed({ name, version }, registry = REGISTRY) {
  const ask = (url, accept) => fetch(url, { headers: { accept }, signal: AbortSignal.timeout(30_000) });
  try {
    const listed = await ask(
      `${registry.replace(/\/$/, '')}/${name.replace('/', '%2f')}`,
      'application/vnd.npm.install-v1+json',
    );
    if (listed.status !== 200) {
      await listed.body?.cancel();
      return false;
    }
    const tarball = (await listed.json()).versions?.[version]?.dist?.tarball;
    if (typeof tarball !== 'string') {
      return false;
    }
    const file = await ask(tarball, '*/*');
    await file.body?.cancel();
    return file.status === 200;
  } catch {
    return false;
  }
}

function npm(...args) {
  const { status, stdout, stderr, error } = spawnSync('npm', args, { cwd: ROOT, encoding: 'utf8' });
  if (error !== undefined) {
    throw error;
  }
  return { ok: status === 0, output: `${stdout}${stderr}` };
}

function publishWith(distTag) {
  return (entry) => {
    const id = idOf(entry);
    if (npm('view', id, 'version').output.split('\n').includes(entry.version)) {
      console.log(`${id} is already published`);
      return true;
    }
    const args = ['--access', 'public', '--provenance', '--ignore-scripts', '--tag', distTag];
    const { ok, output } = npm('publish', entry.folder, ...args);
    console.log(output);
    if (ok) {
      return true;
    }
    if (isConflict(output)) {
      console.log(`${id} was published before`);
      return true;
    }
    const reason = output.split('\n').find((line) => /^npm (?:error|ERR!) \d{3} /.test(line));
    console.log(`::error title=npm refused ${id}::${reason ?? 'see the log of this step'}`);
    return false;
  };
}

async function main() {
  const [folder, distTag] = process.argv.slice(2);
  if (folder === undefined || distTag === undefined) {
    throw new Error('usage: node scripts/publish-npm-packages.mjs <packages-dir> <dist-tag>');
  }
  const read = (at) => {
    const { name, version, optionalDependencies } = JSON.parse(readFileSync(join(at, 'package.json'), 'utf8'));
    return { name, version, optionalDependencies, folder: at };
  };
  const launcher = read(ROOT);
  const packages = readdirSync(folder, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => read(resolve(folder, entry.name)));
  const absent = unmatched(launcher, packages);
  if (packages.length === 0 || absent.length > 0) {
    throw new Error(`The launcher asks for packages that are not in ${folder}: ${absent.join(', ')}`);
  }
  const deadline = Date.now() + Number(process.env['PUBLISH_WAIT_MS'] ?? WAIT_MS);
  const pause = Number(process.env['PUBLISH_PAUSE_MS'] ?? PAUSE_MS);
  await release({
    launcher,
    packages,
    publish: publishWith(distTag),
    isServed: (entry) => isServed(entry),
    wait: async () => {
      if (Date.now() >= deadline) {
        return false;
      }
      await new Promise((done) => setTimeout(done, pause));
      return true;
    },
  });
}

if (process.argv[1] !== undefined && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    await main();
  } catch (error) {
    console.log(`::error title=npm release incomplete::${error.message} Then run this job again: what is published already is skipped.`);
    process.exitCode = 1;
  }
}
