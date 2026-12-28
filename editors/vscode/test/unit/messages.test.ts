import assert from 'node:assert/strict';
import { test } from 'node:test';
import { fromView, MAX_PROMPT_CHARS } from '../../src/shared/messages';

const draft = { name: 'team', provider: 'openai_compatible', baseUrl: 'https://ai.example.internal/v1', model: 'm' };

test('known messages pass with exactly their fields', () => {
  const cases: [unknown, unknown][] = [
    [{ type: 'ready', extra: 1 }, { type: 'ready' }],
    [{ type: 'send', text: 'hi', withFile: true }, { type: 'send', text: 'hi', withFile: true, withSelection: false }],
    [{ type: 'send', text: 'hi', withFile: 'yes', withSelection: 1 }, { type: 'send', text: 'hi', withFile: false, withSelection: false }],
    [{ type: 'approve', requestId: 'a1', choice: 'allow-once' }, { type: 'approve', requestId: 'a1', choice: 'allow-once' }],
    [{ type: 'answer', requestId: 'q1', option: 'A', text: 7 }, { type: 'answer', requestId: 'q1', option: 'A' }],
    [{ type: 'decline', requestId: 'q1' }, { type: 'decline', requestId: 'q1' }],
    [{ type: 'openDiff', id: 'i3' }, { type: 'openDiff', id: 'i3' }],
    [{ type: 'openChat', id: 'sess_1', cwd: '/elsewhere' }, { type: 'openChat', id: 'sess_1' }],
    [{ type: 'command', name: 'previousChats' }, { type: 'command', name: 'previousChats' }],
    [{ type: 'setMode', value: 'ask' }, { type: 'setMode', value: 'ask' }],
    [{ type: 'searchFiles', seq: 4, query: 'gu' }, { type: 'searchFiles', seq: 4, query: 'gu' }],
    [{ type: 'command', name: 'restart' }, { type: 'command', name: 'restart' }],
    [{ type: 'command', name: 'addFileProblems' }, { type: 'command', name: 'addFileProblems' }],
    [{ type: 'dropProblems', problems: ['x'] }, { type: 'dropProblems' }],
    [{ type: 'unqueue', text: 'x' }, { type: 'unqueue' }],
    [{ type: 'testConnection', draft: { ...draft, apiVersion: '' }, apiKey: '' }, { type: 'testConnection', draft, apiKey: '' }],
    [
      { type: 'saveConnection', draft, apiKey: 'k', models: ['a', 5, 'b'] },
      { type: 'saveConnection', draft, apiKey: 'k', models: ['a', 'b'] },
    ],
  ];
  for (const [raw, expected] of cases) {
    assert.deepEqual(fromView(raw), expected, JSON.stringify(raw));
  }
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
    { type: 'send', text: '   ' },
    { type: 'send', text: 5 },
    { type: 'send', text: 'x'.repeat(MAX_PROMPT_CHARS + 1) },
    { type: 'approve', requestId: 'a1' },
    { type: 'approve', requestId: {}, choice: 'allow-once' },
    { type: 'openDiff' },
    { type: 'openChat' },
    { type: 'openChat', id: '' },
    { type: 'openChat', id: ['sess_1'] },
    { type: 'deleteChat', id: 'sess_1' },
    { type: 'setModel', value: 'x'.repeat(5000) },
    { type: 'searchFiles', seq: '1', query: 'a' },
    { type: 'searchFiles', seq: 1.5, query: 'a' },
    { type: 'command', name: 'runTerminalCommand' },
    { type: 'command', name: 'constructor' },
    { type: 'testConnection', draft: { ...draft, baseUrl: 5 }, apiKey: '' },
    { type: 'saveConnection', draft, apiKey: 5 },
    { type: 'saveConnection', draft: 'team', apiKey: '' },
  ];
  for (const raw of cases) {
    assert.equal(fromView(raw), undefined, JSON.stringify(raw));
  }
});
