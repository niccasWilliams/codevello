import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  agentInfo,
  connectionList,
  filePaths,
  permissionOptions,
  questionForm,
  refusal,
  selectOptions,
  sessionPage,
  testResult,
  toolContent,
} from '../../src/agent/protocol';

test('what the program says about itself is read, and what it leaves out is absent', () => {
  const full = agentInfo({
    protocolVersion: 1,
    agentInfo: { name: 'codevello', title: 'Codevello', version: '0.1.0' },
    agentCapabilities: {
      sessionCapabilities: { close: {} },
      _meta: { 'codevello/extensions': { connections: 1, fileSearch: 1, later: 'soon' } },
    },
  });
  assert.equal(full.protocolVersion, 1);
  assert.equal(`${full.name} ${full.version}`, 'Codevello 0.1.0');
  assert.deepEqual(full.extensions, { connections: 1, fileSearch: 1 });
  assert.equal(full.canCloseSessions, true);

  for (const answer of [undefined, null, 'x', [], {}, { agentCapabilities: 7, protocolVersion: '1' }]) {
    const bare = agentInfo(answer);
    assert.equal(bare.protocolVersion, undefined);
    assert.deepEqual(bare.extensions, {});
    assert.equal(bare.canCloseSessions, false);
    assert.equal(bare.canOpenSessions, false);
    assert.equal(bare.canDeleteSessions, false);
  }
});

test('chats are kept only by a program that both lists and loads them', () => {
  const says = (agentCapabilities: unknown): [boolean, boolean] => {
    const info = agentInfo({ protocolVersion: 1, agentCapabilities });
    return [info.canOpenSessions, info.canDeleteSessions];
  };
  // (what the program offers, [opens saved chats, deletes them])
  const cases: [unknown, [boolean, boolean]][] = [
    [{ loadSession: true, sessionCapabilities: { close: {}, delete: {}, list: {}, resume: {} } }, [true, true]],
    [{ loadSession: true, sessionCapabilities: { list: {} } }, [true, false]],
    // The first version of the program: one chat per start.
    [{ sessionCapabilities: { close: {} } }, [false, false]],
    [{ loadSession: true, sessionCapabilities: { close: {} } }, [false, false]],
    [{ sessionCapabilities: { list: {}, delete: {} } }, [false, true]],
    [{ loadSession: 'yes', sessionCapabilities: { list: true } }, [false, false]],
  ];
  for (const [offered, expected] of cases) {
    assert.deepEqual(says(offered), expected, JSON.stringify(offered));
  }
});

test('a page of saved chats is read entry by entry', () => {
  const page = sessionPage({
    sessions: [
      { sessionId: 'sess_2', cwd: '/w', title: 'Raise the timeout', updatedAt: '2026-03-09T10:00:00.5Z' },
      { sessionId: 'sess_1', cwd: '/w', title: null, updatedAt: 'last week' },
      { sessionId: 'sess_0', title: '   ' },
      { title: 'no id' },
      { sessionId: '' },
      'sess_9',
    ],
    nextCursor: '2026-03-09T10:00:00Z/sess_1',
  });
  assert.deepEqual(page.sessions, [
    { id: 'sess_2', title: 'Raise the timeout', updatedAt: Date.UTC(2026, 2, 9, 10, 0, 0, 500) },
    { id: 'sess_1', title: undefined, updatedAt: undefined },
    { id: 'sess_0', title: undefined, updatedAt: undefined },
  ]);
  assert.equal(page.next, '2026-03-09T10:00:00Z/sess_1');
  for (const answer of [undefined, null, [], {}, { sessions: 'all', nextCursor: 7 }, { sessions: [], nextCursor: '' }]) {
    assert.deepEqual(sessionPage(answer), { sessions: [], next: undefined });
  }
});

test('why a chat is not opened is read from the reason, not from the message', () => {
  // (the error the program answers with, what it means)
  const cases: [unknown, string][] = [
    [{ code: -32600, message: 'x', data: { sessionId: 's', reason: 'in_use' } }, 'in_use'],
    [{ code: -32603, message: 'x', data: { reason: 'damaged' } }, 'damaged'],
    [{ code: -32603, message: 'x', data: { reason: 'storage' } }, 'storage'],
    [{ code: -32602, message: 'x', data: { reason: 'other_project' } }, 'other_project'],
    [{ code: -32002, message: 'Resource not found: no such session', data: { sessionId: 's' } }, 'unknown'],
    [{ code: -32002, data: { reason: 'in_use' } }, 'in_use'],
    [{ code: -32603, message: 'this session is in_use', data: { reason: 'something new' } }, 'other'],
    [new Error('in_use'), 'other'],
    [undefined, 'other'],
  ];
  for (const [error, expected] of cases) {
    assert.equal(refusal(error), expected, JSON.stringify(error));
  }
});

test('options are read flat or in groups, and anything else is skipped', () => {
  const options = selectOptions([
    {
      id: 'mode',
      name: 'Mode',
      category: 'mode',
      type: 'select',
      currentValue: 'ask',
      options: [{ value: 'ask', name: 'Ask' }, { value: 'auto-edit', name: 'Auto', description: 'd' }, { name: 'broken' }],
    },
    {
      id: 'model',
      category: 'model',
      type: 'select',
      currentValue: 'team::a',
      options: [
        { group: 'team', name: 'Team', options: [{ value: 'team::a', name: 'a' }] },
        { group: 'empty', name: 'Empty', options: [] },
      ],
    },
    { id: 'flag', type: 'boolean' },
    'junk',
  ]);
  assert.deepEqual(options.map((option) => option.id), ['mode', 'model']);
  assert.deepEqual(options[0]?.groups, [
    { name: '', options: [{ value: 'ask', name: 'Ask' }, { value: 'auto-edit', name: 'Auto', description: 'd' }] },
  ]);
  assert.deepEqual(options[1]?.groups, [{ name: 'Team', options: [{ value: 'team::a', name: 'a' }] }]);
  assert.deepEqual(selectOptions(undefined), []);
});

test('an approval offers only options that name an id and a kind', () => {
  const options = permissionOptions([
    { optionId: 'allow-once', name: 'Allow once', kind: 'allow_once' },
    { optionId: 'deny', kind: 'reject_once' },
    { name: 'no id', kind: 'allow_once' },
    { optionId: 'no-kind' },
  ]);
  assert.deepEqual(options, [
    { id: 'allow-once', name: 'Allow once', kind: 'allow_once' },
    { id: 'deny', name: 'deny', kind: 'reject_once' },
  ]);
});

test('tool content is text, or both texts of a change', () => {
  const content = toolContent([
    { type: 'content', content: { type: 'text', text: 'ran' } },
    { type: 'diff', path: '/w/a.txt', oldText: null, newText: 'new\n' },
    { type: 'content', content: { type: 'image', data: '' } },
    { type: 'terminal', terminalId: 't' },
  ]);
  assert.deepEqual(content.texts, ['ran']);
  assert.deepEqual(content.diff, { path: '/w/a.txt', before: undefined, after: 'new\n' });
  assert.equal(toolContent([{ type: 'diff', path: '/w/a.txt' }]).diff, undefined);
});

test('a question form yields its options with their descriptions', () => {
  const form = questionForm({
    mode: 'form',
    message: 'Which database?',
    requestedSchema: {
      type: 'object',
      properties: {
        choice: { type: 'string', oneOf: [{ const: 'Postgres' }, { const: 'SQLite' }] },
        answer: { type: 'string' },
        count: { type: 'number' },
      },
    },
    _meta: {
      'codevello/question': {
        options: [{ label: 'Postgres', description: 'What production runs.' }, { label: 'SQLite' }],
      },
    },
  });
  assert.deepEqual(form, {
    question: 'Which database?',
    options: [{ label: 'Postgres', description: 'What production runs.' }, { label: 'SQLite' }],
    choiceField: 'choice',
    textField: 'answer',
  });
  assert.equal(questionForm({ mode: 'url', url: 'https://example.com' }), undefined);
  assert.equal(questionForm({ mode: 'form', requestedSchema: { properties: { n: { type: 'number' } } } }), undefined);
});

test('answers of the connection methods are read field by field', () => {
  const listed = connectionList({
    active: 'team',
    connections: [
      { name: 'team', label: 'Team', provider: 'openai_compatible', baseUrl: 'https://ai.example.internal/v1', model: 'm', models: ['m', 7], dataBoundaryLabel: 'Cloud', needsKey: true, hasKey: true },
      { label: 'no name' },
    ],
  });
  assert.equal(listed.active, 'team');
  assert.equal(listed.connections.length, 1);
  assert.deepEqual(listed.connections[0]?.models, ['m']);
  assert.equal(listed.connections[0]?.hasKey, true);
  assert.equal(listed.connections[0]?.builtIn, false);

  assert.deepEqual(testResult({ ok: true, models: ['a'], error: null }), { ok: true, error: undefined, warning: undefined, models: ['a'] });
  assert.equal(testResult('nonsense').ok, false);
  assert.deepEqual(filePaths({ files: [{ path: 'a.rs' }, { name: 'b' }, 'c'] }), ['a.rs']);
});
