import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';
import { isCandidate } from '../../src/gitlab/candidate';
import { Decoder, encode } from '../../src/gitlab/wire';

test('messages arrive whole however the bytes are cut', () => {
  const bytes = Buffer.concat([encode({ id: 1, text: '\u00fc' }), encode({ id: 2 }), encode({ id: 3 })]);
  const expected = ['{"jsonrpc":"2.0","id":1,"text":"\u00fc"}', '{"jsonrpc":"2.0","id":2}', '{"jsonrpc":"2.0","id":3}'];
  for (let cut = 1; cut < bytes.length; cut += 1) {
    const decoder = new Decoder();
    assert.deepEqual([...decoder.push(bytes.subarray(0, cut)), ...decoder.push(bytes.subarray(cut))], expected, `cut at ${cut}`);
  }
  const single = new Decoder();
  assert.deepEqual([...bytes].flatMap((byte) => single.push(Buffer.from([byte]))), expected);
});

test('a stream that holds no messages is given up instead of kept', () => {
  assert.throws(() => new Decoder().push(Buffer.alloc(5000, 'x')));
  assert.throws(() => new Decoder().push(Buffer.from('Content-Length: 99999999999\r\n\r\n')));
  assert.throws(() => new Decoder().push(Buffer.from('Other: 1\r\n\r\n')));
});

test('the program starts only for files that may be a pipeline', () => {
  // (path, text, wanted)
  const cases: [string, string, boolean][] = [
    ['/p/.gitlab-ci.yml', '', true],
    ['/p/base.gitlab-ci.yaml', '', true],
    ['/p/python.yml', '.python:\n  script:\n    - make\n', true],
    ['/p/deploy.yml', 'spec:\n  inputs:\n', true],
    ['/p/compose.yml', 'services:\n  web:\n    image: x\n', false],
    ['/p/new.yml', '', false],
    ['/p/notes.md', 'include:\n', false],
  ];
  for (const [path, text, wanted] of cases) {
    assert.equal(isCandidate(path, text), wanted, path);
  }
});

const manifest = JSON.parse(readFileSync(join(process.cwd(), 'package.json'), 'utf8')) as {
  contributes: { configuration: { properties: Record<string, { scope?: string; items?: { enum?: string[] } }> }; grammars: { path: string }[] };
};
const settings = manifest.contributes.configuration.properties;

test('a repository cannot name folders to search', () => {
  assert.equal(settings['codevello.gitlab.roots']?.scope, 'machine');
  assert.equal(settings['codevello.gitlab.projects']?.scope, 'machine');
});

test('nothing starts in a workspace that is not trusted', () => {
  const help = readFileSync(join(process.cwd(), 'src/gitlab/help.ts'), 'utf8');
  assert.ok(help.indexOf('!vscode.workspace.isTrusted') > 0);
  assert.ok(help.indexOf('!vscode.workspace.isTrusted') < help.indexOf('new Server('));
  assert.equal(help.split('new Server(').length, 2, 'it is started in one place');
});

test('every hint of the program can be turned off by its name', () => {
  const source = readFileSync(join(process.cwd(), '../../crates/codevello-gitlab/src/check.rs'), 'utf8');
  const list = /pub const CODES[^=]*= \[([^\]]*)\]/.exec(source)?.[1] ?? '';
  const codes = [...list.matchAll(/"([^"]+)"/g)].map((match) => match[1]);
  assert.ok(codes.length > 10);
  assert.deepEqual(settings['codevello.gitlab.disabledChecks']?.items?.enum, codes);
});

test('the colours for scripts are in the package', () => {
  const packed = readFileSync(join(process.cwd(), '.vscodeignore'), 'utf8');
  for (const { path } of manifest.contributes.grammars) {
    assert.ok(packed.includes(`!${path.replace('./', '')}`), path);
    JSON.parse(readFileSync(join(process.cwd(), path), 'utf8'));
  }
});
