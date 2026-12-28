import assert from 'node:assert/strict';
import { test } from 'node:test';
import { packagesIn, publishAll } from './publish-vscode-packages.mjs';

const FILES = ['codevello-darwin-arm64-0.2.0.vsix', 'codevello-win32-x64-0.2.0.vsix', 'codevello-linux-x64-0.2.0.vsix'];
const packages = packagesIn(FILES, 'codevello', '0.2.0');

/** A Marketplace that `takes` some of what is uploaded, given how many uploads came before. */
function marketplace(takes, offered = []) {
  const there = new Set(offered);
  const uploads = [];
  return {
    uploads,
    options: {
      packages,
      upload: (some) => {
        const targets = some.map((entry) => entry.target);
        takes(targets, uploads.length).forEach((target) => there.add(target));
        uploads.push(targets);
      },
      isOffered: async ({ target }) => there.has(target),
      wait: async () => false,
      log: () => {},
    },
  };
}

test('the platform is read from the name, for this version only', () => {
  const files = [...FILES, 'codevello-linux-x64-0.1.0.vsix', 'codevello-0.2.0.vsix', 'SHA256SUMS'];
  assert.deepEqual(packagesIn(files, 'codevello', '0.2.0').map((entry) => entry.target), ['darwin-arm64', 'linux-x64', 'win32-x64']);
});

test('one package goes first and the others follow', async () => {
  const { options, uploads } = marketplace((targets) => targets);
  assert.deepEqual(await publishAll(options), []);
  assert.deepEqual(uploads, [['darwin-arm64'], ['linux-x64', 'win32-x64']]);
});

test('what the Marketplace lost is uploaded again', async () => {
  const { options, uploads } = marketplace((targets) => targets.slice(0, 1));
  assert.deepEqual(await publishAll(options), []);
  assert.deepEqual(uploads, [['darwin-arm64'], ['linux-x64', 'win32-x64'], ['win32-x64']]);
});

test('a second run uploads only what is missing, and nothing when all is there', async () => {
  const half = marketplace((targets) => targets, ['darwin-arm64']);
  assert.deepEqual(await publishAll(half.options), []);
  assert.deepEqual(half.uploads, [['linux-x64', 'win32-x64']]);
  const full = marketplace((targets) => targets, ['darwin-arm64', 'linux-x64', 'win32-x64']);
  assert.deepEqual(await publishAll(full.options), []);
  assert.deepEqual(full.uploads, []);
});

test('it gives up after its rounds and names what is missing', async () => {
  const { options, uploads } = marketplace(() => ['darwin-arm64']);
  assert.deepEqual(await publishAll(options), ['linux-x64', 'win32-x64']);
  assert.equal(uploads.length, 4);
});
