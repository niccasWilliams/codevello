import assert from 'node:assert/strict';
import { test } from 'node:test';
import { chatOf, fromView, MAX_PROMPT_CHARS } from '../../src/shared/messages';

test('known messages pass with exactly their fields', () => {
  const cases: [unknown, unknown][] = [
    [{ type: 'ready', extra: 1 }, { type: 'ready' }],
    [{ type: 'send', text: 'hi', withFile: true }, { type: 'send', text: 'hi', withFile: true, withSelection: false }],
    [{ type: 'send', text: 'hi', withFile: 'yes', withSelection: 1 }, { type: 'send', text: 'hi', withFile: false, withSelection: false }],
    // Without text it is a message if something is attached, which only the host knows.
    [{ type: 'send', text: '', withoutImages: true }, { type: 'send', text: '', withFile: false, withSelection: false, withoutImages: true }],
    [{ type: 'retry', withoutImages: 1 }, { type: 'retry' }],
    [{ type: 'compactLater', forever: true }, { type: 'compactLater' }],
    [{ type: 'setWindow', seq: 2, tokens: 128000 }, { type: 'setWindow', seq: 2, tokens: 128000 }],
    [{ type: 'setWindow', seq: 2, tokens: null }, { type: 'setWindow', seq: 2, tokens: null }],
    [{ type: 'retry', withoutImages: true }, { type: 'retry', withoutImages: true }],
    [{ type: 'detach', id: 'a1', all: true }, { type: 'detach', id: 'a1' }],
    [{ type: 'getPicture', id: 'a1' }, { type: 'getPicture', id: 'a1' }],
    [{ type: 'command', name: 'attach' }, { type: 'command', name: 'attach' }],
    [{ type: 'attachPaths', uris: ['file:///w/a.log', 7] }, { type: 'attachPaths', uris: ['file:///w/a.log'] }],
    [{ type: 'attachFile', name: 'notes.csv', text: 'a;b', data: 'AAAA' }, { type: 'attachFile', name: 'notes.csv', text: 'a;b' }],
    [{ type: 'attachFile', name: 'a.bin', data: 'AAAA' }, { type: 'attachFile', name: 'a.bin', data: 'AAAA' }],
    [
      { type: 'attach', id: 'a1', name: 'Screenshot.png', mimeType: 'image/png', data: 'iVBORw0KGgo=', width: 4, height: 3, path: '/etc/passwd' },
      { type: 'attach', id: 'a1', name: 'Screenshot.png', mimeType: 'image/png', data: 'iVBORw0KGgo=', width: 4, height: 3 },
    ],
    [{ type: 'approve', requestId: 'a1', choice: 'allow-once' }, { type: 'approve', requestId: 'a1', choice: 'allow-once' }],
    [{ type: 'answer', requestId: 'q1', option: 'A', text: 7 }, { type: 'answer', requestId: 'q1', option: 'A' }],
    [{ type: 'decline', requestId: 'q1' }, { type: 'decline', requestId: 'q1' }],
    [{ type: 'openDiff', id: 'i3' }, { type: 'openDiff', id: 'i3' }],
    [{ type: 'getDiff', seq: 4, id: 'i3', path: '/etc/passwd' }, { type: 'getDiff', seq: 4, id: 'i3' }],
    [{ type: 'openChat', id: 'sess_1', cwd: '/elsewhere' }, { type: 'openChat', id: 'sess_1' }],
    [{ type: 'command', name: 'previousChats' }, { type: 'command', name: 'previousChats' }],
    [{ type: 'setMode', value: 'ask' }, { type: 'setMode', value: 'ask' }],
    [{ type: 'searchFiles', seq: 4, query: 'gu' }, { type: 'searchFiles', seq: 4, query: 'gu' }],
    [{ type: 'command', name: 'restart' }, { type: 'command', name: 'restart' }],
    [{ type: 'command', name: 'addFileProblems' }, { type: 'command', name: 'addFileProblems' }],
    [{ type: 'dropProblems', problems: ['x'] }, { type: 'dropProblems' }],
    [{ type: 'unqueue', text: 'x' }, { type: 'unqueue' }],
    [{ type: 'viewChanges', id: 'i9', files: ['x'] }, { type: 'viewChanges', id: 'i9' }],
    [{ type: 'undoChanges', id: 'i9', files: ['x'] }, { type: 'undoChanges', id: 'i9' }],
    [{ type: 'retry', prompt: 'x' }, { type: 'retry' }],
    [{ type: 'setThought', value: 'high' }, { type: 'setThought', value: 'high' }],
    [{ type: 'refreshModels', connection: 'x' }, { type: 'refreshModels' }],
    [{ type: 'modelsSeen', values: ['team::gpt-6', 7] }, { type: 'modelsSeen', values: ['team::gpt-6'] }],
    [{ type: 'getContext', seq: 2 }, { type: 'getContext', seq: 2 }],
    [{ type: 'compact', now: true }, { type: 'compact' }],
    [{ type: 'insertCode', text: 'npm test', where: 'terminal', run: true }, { type: 'insertCode', text: 'npm test', where: 'terminal' }],
    [{ type: 'insertCode', text: 'let a = 1;', where: 'editor' }, { type: 'insertCode', text: 'let a = 1;', where: 'editor' }],
    [{ type: 'settings', section: 'mcp' }, { type: 'settings', section: 'mcp' }],
    [{ type: 'settings', section: 'elsewhere' }, { type: 'settings' }],
    [{ type: 'command', name: 'addProjectProblems' }, { type: 'command', name: 'addProjectProblems' }],
    [{ type: 'withdraw', id: 'm2', text: 'x' }, { type: 'withdraw', id: 'm2' }],
    [{ type: 'commandOutput', id: 'c1' }, { type: 'commandOutput', id: 'c1' }],
    [{ type: 'stopCommand', id: 'c1', all: true }, { type: 'stopCommand', id: 'c1' }],
    // What waits in the prompt, kept by the host for the chat it was written in.
    [{ type: 'draft', text: 'half a question', at: 5, chat: 'c2' }, { type: 'draft', text: 'half a question', at: 5 }],
    [{ type: 'draft', text: '', at: 6 }, { type: 'draft', text: '', at: 6 }],
    [{ type: 'command', name: 'openChats' }, { type: 'command', name: 'openChats' }],
    [{ type: 'command', name: 'toTab' }, { type: 'command', name: 'toTab' }],
    [{ type: 'command', name: 'toSide' }, { type: 'command', name: 'toSide' }],
  ];
  for (const [raw, expected] of cases) {
    assert.deepEqual(fromView(raw), expected, JSON.stringify(raw));
  }
});

test('a message names the chat it was sent in, and one that names none belongs to none', () => {
  // The host answers in the chat a page shows only if the message names that chat.
  assert.equal(chatOf({ type: 'approve', requestId: 'c2.a1', choice: 'allow-once', chat: 'c2' }), 'c2');
  for (const raw of [{ type: 'approve' }, { type: 'approve', chat: '' }, { type: 'approve', chat: 7 }, { type: 'approve', chat: ['c2'] }, { type: 'approve', chat: 'c'.repeat(5000) }, null, 'c2']) {
    assert.equal(chatOf(raw), undefined, JSON.stringify(raw));
  }
  assert.equal(fromView({ type: 'draft', text: 'x'.repeat(MAX_PROMPT_CHARS + 1), at: 1 }), undefined);
  assert.equal(fromView({ type: 'draft', text: 7, at: 1 }), undefined);
  assert.equal(fromView({ type: 'draft', text: 'x' }), undefined);
});

test('anything else is dropped', () => {
  const cases: unknown[] = [
    undefined,
    null,
    'ready',
    [],
    {},
    { type: 7 },
    { type: 'eval', code: 'x' },
    { type: 'send', text: 5 },
    // An image is one of the kinds a bitmap has, and its content is Base64 and nothing else.
    { type: 'attach', id: 'a1', name: 'x.svg', mimeType: 'image/svg+xml', data: 'PHN2Zz4=', width: 4, height: 3 },
    { type: 'attach', id: 'a1', name: 'x.png', mimeType: 'image/png', data: 'https://example.com/x.png', width: 4, height: 3 },
    { type: 'attach', id: 'a1', name: 'x.png', mimeType: 'image/png', data: 'iVBORw0KGgo=', width: 0, height: 3 },
    { type: 'attach', id: '', name: 'x.png', mimeType: 'image/png', data: 'iVBORw0KGgo=', width: 4, height: 3 },
    { type: 'attachFile', name: 'a.bin', data: 'not base64!' },
    { type: 'attachFile', name: '', text: 'x' },
    { type: 'attachPaths', uris: [] },
    { type: 'attachPaths', uris: 'file:///w/a.log' },
    { type: 'detach' },
    { type: 'setWindow', seq: 2, tokens: 999 },
    { type: 'setWindow', seq: 2, tokens: '128000' },
    { type: 'setWindow', seq: 2 },
    { type: 'setWindow', tokens: 128000 },
    { type: 'send', text: 'x'.repeat(MAX_PROMPT_CHARS + 1) },
    { type: 'approve', requestId: 'a1' },
    { type: 'approve', requestId: {}, choice: 'allow-once' },
    { type: 'openDiff' },
    { type: 'getDiff', id: 'i3' },
    { type: 'getDiff', seq: '4', id: 'i3' },
    { type: 'getDiff', seq: 4, id: '' },
    { type: 'openChat' },
    { type: 'openChat', id: '' },
    { type: 'openChat', id: ['sess_1'] },
    { type: 'deleteChat', id: 'sess_1' },
    { type: 'setModel', value: 'x'.repeat(5000) },
    { type: 'searchFiles', seq: '1', query: 'a' },
    { type: 'searchFiles', seq: 1.5, query: 'a' },
    { type: 'command', name: 'runTerminalCommand' },
    { type: 'command', name: 'constructor' },
    { type: 'testConnection', draft: {}, apiKey: '' },
    { type: 'saveConnection', draft: {}, apiKey: '' },
    { type: 'viewChanges' },
    { type: 'undoChanges' },
    { type: 'modelsSeen', values: [] },
    { type: 'modelsSeen', values: 'team::gpt-6' },
    { type: 'getContext', seq: 'now' },
    { type: 'withdraw' },
    { type: 'stopCommand', id: 7 },
    { type: 'commandOutput', id: '' },
    { type: 'insertCode', text: 'rm -rf /', where: 'shell' },
    { type: 'insertCode', text: '   ', where: 'editor' },
    { type: 'insertCode', text: 'x'.repeat(MAX_PROMPT_CHARS + 1), where: 'editor' },
  ];
  for (const raw of cases) {
    assert.equal(fromView(raw), undefined, JSON.stringify(raw));
  }
});
