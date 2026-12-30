import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';
import { isCandidate } from '../../src/gitlab/candidate';
import { Elsewhere, keywordPlaces } from '../../src/gitlab/elsewhere';
import { Lists } from '../../src/gitlab/lists';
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

test('keywords are left to another extension only once it has explained one', async () => {
  let now = 0;
  const text = 'include:\n  - local: a.yml\nstages: [a]\nbuild:\n  image: x\n';
  assert.deepEqual(keywordPlaces(text), [1, 27]);
  const elsewhere = new Elsewhere(() => now);
  const asked: number[] = [];
  const answers = (known: readonly number[]) => (offset: number): Promise<boolean> => {
    asked.push(offset);
    return Promise.resolve(known.includes(offset));
  };
  // Installed, but without its schema: it stays silent, and is not asked with every key.
  assert.equal(await elsewhere.look(text, answers([])), false);
  assert.equal(await elsewhere.look(text, answers([27])), false);
  assert.deepEqual([asked, elsewhere.explained], [[1, 27], false]);
  now += 10_000;
  assert.equal(await elsewhere.look(text, answers([27])), true);
  assert.equal(elsewhere.explained, true);
  now += 10_000;
  assert.equal(await elsewhere.look(text, answers([27])), false, 'it is said once');
  elsewhere.forget();
  assert.equal(elsewhere.explained, false);
  assert.equal(await elsewhere.look('build:\n  script: x\n', answers([27])), false, 'nothing to ask about');
});

test('the way to sign in is offered where the program names it', () => {
  const help = readFileSync(join(process.cwd(), 'src/gitlab/help.ts'), 'utf8');
  const lookup = readFileSync(join(process.cwd(), '../../crates/codevello-forge/src/lookup.rs'), 'utf8');
  const named = /message\.includes\('([^']+)'\)/.exec(help)?.[1] ?? 'nothing';
  assert.ok(lookup.replace(/\\\n\s*/g, '').includes(named), named);
});

test('a list opens after a new line or a click, once at a place, and not while moving about', () => {
  const lists = new Lists();
  lists.changed('a', ['\n    ']);
  assert.equal(lists.comes('a', '2:5:4', false), true, 'a new line');
  assert.equal(lists.comes('a', '2:6:4', false), false, 'an arrow key');
  assert.equal(lists.comes('a', '2:5:4', true), false, 'closed at this place before');
  assert.equal(lists.comes('a', '2:7:9', true), true, 'a click somewhere else');
  assert.equal(lists.comes('a', '2:5:4', true), true, 'and back again');
  for (const texts of [['x'], ['\n  stage: test'], ['\n', '\n'], []]) {
    lists.changed('a', texts);
    assert.equal(lists.comes('a', `3:1:${texts.length}`, false), false, JSON.stringify(texts));
  }
  lists.changed('a', ['\r\n']);
  assert.equal(lists.comes('b', '1:1:1', false), false, 'another file');
});

test('a list nobody asked for is known as one, and the next at the place is not', () => {
  const lists = new Lists();
  assert.equal(lists.isUnasked('a', '1:2:3'), false);
  lists.opens('a', '1:2:3');
  assert.equal(lists.isUnasked('a', '1:2:3'), true);
  lists.opensAgain('a', '1:2:3');
  assert.equal(lists.isUnasked('a', '1:2:3'), true, 'the server had more to say');
  assert.equal(lists.isUnasked('a', '1:2:3'), false, 'asked for by the user');
  lists.opensAgain('a', '1:2:3');
  assert.equal(lists.isUnasked('a', '1:2:3'), false, 'and made anew after that');
  lists.opens('a', '1:2:3');
  assert.equal(lists.isUnasked('a', '2:2:4'), false, 'the text went on');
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
