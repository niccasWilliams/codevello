import assert from 'node:assert/strict';
import { posix, win32 } from 'node:path';
import { test } from 'node:test';
import { locate, type Platform } from '../../src/agent/locate';

function platform(os: 'win32' | 'linux' | 'darwin', files: string[]): Platform {
  const path = os === 'win32' ? win32 : posix;
  return {
    os,
    join: (...parts) => path.join(...parts),
    isAbsolute: (file) => path.isAbsolute(file),
    isFile: (file) => files.includes(file),
  };
}

test('the program that comes with the extension is used by default', () => {
  const linux = locate('', '/ext', platform('linux', ['/ext/bin/codevello']));
  const windows = locate('  ', 'C:\\ext', platform('win32', ['C:\\ext\\bin\\codevello.exe']));
  assert.deepEqual(linux, { kind: 'found', path: '/ext/bin/codevello', source: 'bundled' });
  assert.deepEqual(windows, { kind: 'found', path: 'C:\\ext\\bin\\codevello.exe', source: 'bundled' });
});

test('a configured path wins, on a drive or a network share', () => {
  const files = ['C:\\Tools\\codevello.exe', '\\\\server\\share\\codevello.exe', 'C:\\ext\\bin\\codevello.exe'];
  for (const chosen of files.slice(0, 2)) {
    const found = locate(chosen, 'C:\\ext', platform('win32', files));
    assert.deepEqual(found, { kind: 'found', path: chosen, source: 'setting' });
  }
});

test('a configured path that cannot be used is reported, never replaced', () => {
  const bundled = '/ext/bin/codevello';
  // (configured, system, what the reason says)
  const cases: [string, 'win32' | 'linux', RegExp][] = [
    ['bin/codevello', 'linux', /absolute path/],
    ['codevello.exe', 'win32', /absolute path/],
    ['/opt/missing/codevello', 'linux', /does not exist/],
    ['C:\\Tools\\codevello.cmd', 'win32', /script/],
    ['C:\\Tools\\start.BAT', 'win32', /script/],
  ];
  for (const [configured, os, reason] of cases) {
    const located = locate(configured, '/ext', platform(os, [bundled, 'C:\\Tools\\codevello.cmd', 'C:\\Tools\\start.BAT']));
    assert.equal(located.kind, 'missing', configured);
    assert.match(located.kind === 'missing' ? located.reason : '', reason, configured);
  }
});

test('a build without the program says how to get one', () => {
  const located = locate('', '/ext', platform('darwin', []));
  assert.equal(located.kind, 'missing');
  assert.match(located.kind === 'missing' ? located.reason : '', /codevello\.executablePath/);
});
