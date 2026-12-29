import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';
import { test } from 'node:test';
import { isConflict, isServed, release, unmatched } from './publish-npm-packages.mjs';

const entry = (name) => ({ name, version: '1.0.0' });
const packages = [entry('@x/linux'), entry('@x/windows')];
const launcher = { ...entry('main'), optionalDependencies: { '@x/linux': '1.0.0', '@x/windows': '1.0.0' } };

/** A registry that takes everything and hands a package out after some looks. */
function registry({ refuses = [], looks = 2, patience = 10 } = {}) {
  const published = [];
  let asked = 0;
  return {
    published,
    run: () =>
      release({
        launcher,
        packages,
        publish: ({ name }) => {
          if (refuses.includes(name)) {
            return false;
          }
          published.push(name);
          return true;
        },
        isServed: ({ name }) => name !== '@x/windows' || (asked += 1) > looks,
        wait: () => (patience -= 1) >= 0,
        log: () => undefined,
      }),
  };
}

test('the launcher goes last, once every platform can be fetched', async () => {
  const npm = registry();
  await npm.run();
  assert.deepEqual(npm.published, ['@x/linux', '@x/windows', 'main']);
});

test('the launcher is held back while a platform cannot be fetched or was refused', async () => {
  const slow = registry({ looks: 99, patience: 3 });
  await assert.rejects(slow.run(), /took @x\/windows@1\.0\.0 .*held back/);
  assert.ok(!slow.published.includes('main'));
  const strict = registry({ refuses: ['@x/linux'] });
  await assert.rejects(strict.run(), /refused @x\/linux@1\.0\.0/);
  // The others are there for the next try.
  assert.deepEqual(strict.published, ['@x/windows']);
});

test('a platform that was not built is noticed before anything is published', () => {
  assert.deepEqual(unmatched(launcher, packages), []);
  assert.deepEqual(unmatched(launcher, [packages[0], { ...packages[1], version: '0.9.0' }]), ['@x/windows@1.0.0']);
});

test('a version that is there already is no failure', () => {
  assert.ok(isConflict('npm error 403 You cannot publish over the previously published versions: 1.0.0.'));
  assert.ok(!isConflict('npm error 403 Package name triggered spam detection'));
});

/** Answers like npm: `files` says whether the file behind a listed version is there. */
async function serve(state, use) {
  const server = createServer((request, response) => {
    const path = decodeURIComponent(request.url ?? '');
    const name = path.split('/-/')[0].slice(1);
    if (path.endsWith('.tgz')) {
      response.writeHead(state.hasFile(name) ? 200 : 404).end('x');
    } else {
      const tarball = `http://${request.headers.host}/${name}/-/x-1.0.0.tgz`;
      response.end(JSON.stringify({ versions: state.isListed(name) ? { '1.0.0': { dist: { tarball } } } : {} }));
    }
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  try {
    return await use(`http://127.0.0.1:${server.address().port}/`);
  } finally {
    server.close();
  }
}

test('that npm lists a version is not enough, its file has to be there', async () => {
  const state = { isListed: () => false, hasFile: () => true };
  await serve(state, async (url) => {
    assert.equal(await isServed(packages[0], url), false);
    state.isListed = () => true;
    state.hasFile = () => false;
    assert.equal(await isServed(packages[0], url), false);
    state.hasFile = () => true;
    assert.equal(await isServed(packages[0], url), true);
  });
  assert.equal(await isServed(packages[0], 'http://127.0.0.1:1/'), false);
});

// The whole script with a stand-in for npm; the real one runs on Linux only.
test('a run that gave up is continued by the next one', { skip: process.platform === 'win32' }, async () => {
  const folder = mkdtempSync(join(tmpdir(), 'codevello-npm-'));
  const main = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
  const names = Object.keys(main.optionalDependencies);
  for (const [index, name] of names.entries()) {
    mkdirSync(join(folder, 'packages', String(index)), { recursive: true });
    writeFileSync(join(folder, 'packages', String(index), 'package.json'), JSON.stringify({ name, version: main.version }));
  }
  mkdirSync(join(folder, 'bin'));
  const log = join(folder, 'published');
  writeFileSync(log, '');
  writeFileSync(
    join(folder, 'bin', 'npm'),
    `#!${process.execPath}
const fs = require('node:fs');
const [command, what] = process.argv.slice(2);
const there = fs.readFileSync(${JSON.stringify(log)}, 'utf8').split('\\n');
if (command === 'view') {
  if (!there.includes(what)) { process.exit(1); }
  console.log(what.slice(what.lastIndexOf('@') + 1));
} else {
  const { name, version } = JSON.parse(fs.readFileSync(what + '/package.json'));
  fs.appendFileSync(${JSON.stringify(log)}, name + '@' + version + '\\n');
}
`,
  );
  chmodSync(join(folder, 'bin', 'npm'), 0o755);
  let isReady = false;
  const server = createServer((request, response) => {
    if (request.url?.endsWith('.tgz')) {
      response.writeHead(isReady ? 200 : 404).end();
      return;
    }
    const tarball = `http://${request.headers.host}/x.tgz`;
    response.end(JSON.stringify({ versions: { [main.version]: { dist: { tarball } } } }));
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const run = () =>
    new Promise((done) => {
      const env = {
        ...process.env,
        PATH: `${join(folder, 'bin')}${delimiter}${process.env['PATH']}`,
        npm_config_registry: `http://127.0.0.1:${server.address().port}`,
        PUBLISH_WAIT_MS: '200',
        PUBLISH_PAUSE_MS: '50',
      };
      const script = join(import.meta.dirname, 'publish-npm-packages.mjs');
      const child = spawn(process.execPath, [script, join(folder, 'packages'), 'latest'], { env });
      let output = '';
      child.stdout.on('data', (data) => (output += data));
      child.on('close', (code) => done({ code, output }));
    });
  try {
    const platforms = names.map((name) => `${name}@${main.version}`);
    const published = () => readFileSync(log, 'utf8').trim().split('\n');
    const first = await run();
    assert.equal(first.code, 1, first.output);
    assert.match(first.output, /::error title=npm release incomplete::.*run this job again/);
    assert.deepEqual(published(), platforms);
    isReady = true;
    const second = await run();
    assert.equal(second.code, 0, second.output);
    assert.deepEqual(published(), [...platforms, `${main.name}@${main.version}`]);
  } finally {
    server.close();
    rmSync(folder, { recursive: true });
  }
});
