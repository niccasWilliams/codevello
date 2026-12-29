import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  agentInfo,
  backgroundCommands,
  commandNames,
  contextReport,
  filePaths,
  permissionOptions,
  questionForm,
  reason,
  refusal,
  sameFile,
  selectOptions,
  sessionPage,
  toolContent,
  usageReport,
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

test('how many chats a program runs at once is read only where it says that it runs several', () => {
  const capabilities = (extensions: Record<string, unknown>, chats: unknown): unknown => ({
    agentCapabilities: { _meta: { 'codevello/extensions': extensions, 'codevello/chats': chats } },
  });
  assert.deepEqual(agentInfo(capabilities({ chats: 1 }, { maxOpen: 12, maxRunning: 4 })).chats, { maxOpen: 12, maxRunning: 4 });
  // Numbers without the extension mean nothing, and neither do numbers that are none.
  assert.equal(agentInfo(capabilities({}, { maxOpen: 12, maxRunning: 4 })).chats, undefined);
  for (const said of [undefined, {}, { maxOpen: 12 }, { maxOpen: 0, maxRunning: 4 }, { maxOpen: '12', maxRunning: 4 }]) {
    assert.equal(agentInfo(capabilities({ chats: 1 }, said)).chats, undefined, JSON.stringify(said));
  }
});

test('a refusal says by its reason what it is about, and an approval which other chats touch the same file', () => {
  assert.equal(reason({ code: -32602, message: 'Four chats are answering.', data: { reason: 'too_many_running' } }), 'too_many_running');
  for (const error of [undefined, new Error('x'), { data: 'too_many_chats' }, { data: { reason: 7 } }]) {
    assert.equal(reason(error), undefined);
  }
  const call = {
    _meta: {
      'codevello/sameFile': {
        path: 'src/app.ts',
        chats: [
          { sessionId: 's1', title: 'Fix the build', state: 'changed' },
          { sessionId: 's2', state: 'waiting' },
          // Without a name to find it by, or in a state nobody knows.
          { title: 'Nobody', state: 'changed' },
          { sessionId: 's3', state: 'reading' },
        ],
      },
    },
  };
  assert.deepEqual(sameFile(call), [
    { sessionId: 's1', title: 'Fix the build', state: 'changed' },
    { sessionId: 's2', title: undefined, state: 'waiting' },
  ]);
  assert.deepEqual(sameFile({}), []);
  assert.deepEqual(sameFile({ _meta: { 'codevello/sameFile': { chats: 'all' } } }), []);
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
      options: [{ value: 'ask', name: 'Ask' }, { value: 'auto', name: 'Auto', description: 'd' }, { name: 'broken' }],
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
    { name: '', options: [{ value: 'ask', name: 'Ask' }, { value: 'auto', name: 'Auto', description: 'd' }] },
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
    // The program asks the model to name the answer it would give first.
    options: [{ label: 'Postgres', description: 'What production runs.', recommended: true }, { label: 'SQLite' }],
    choiceField: 'choice',
    textField: 'answer',
  });
  // A form of another agent has no such order, and neither has a single answer.
  const plain = { type: 'string', oneOf: [{ const: 'Yes' }, { const: 'No' }] };
  assert.deepEqual(questionForm({ mode: 'form', message: 'Go on?', requestedSchema: { properties: { choice: plain } } })?.options, [{ label: 'Yes' }, { label: 'No' }]);
  const single = questionForm({
    mode: 'form',
    message: 'Go on?',
    requestedSchema: { properties: { choice: { type: 'string', oneOf: [{ const: 'Yes' }] } } },
    _meta: { 'codevello/question': { options: [{ label: 'Yes', description: ' ' }] } },
  });
  assert.deepEqual(single?.options, [{ label: 'Yes' }]);
  // The call that asked is named, so that the question is shown once and not as a step too.
  assert.equal(questionForm({ mode: 'form', message: 'Go on?', toolCallId: 'call-7', requestedSchema: { properties: { choice: plain } } })?.call, 'call-7');
  assert.equal(questionForm({ mode: 'url', url: 'https://example.com' }), undefined);
  assert.equal(questionForm({ mode: 'form', requestedSchema: { properties: { n: { type: 'number' } } } }), undefined);
});

test('the paths of a file search are read, and nothing else', () => {
  assert.deepEqual(filePaths({ files: [{ path: 'a.rs' }, { name: 'b' }, 'c'] }), ['a.rs']);
});

test('an option says what the program knows of it: the window of a model, that it is new, what to agree to first', () => {
  const [mode, model] = selectOptions([
    {
      id: 'mode', category: 'mode', type: 'select', name: 'Permission mode', currentValue: 'ask',
      options: [
        { value: 'ask', name: 'Ask', description: 'Asks before every step.' },
        { value: 'auto', name: 'Auto', _meta: { 'codevello/warning': '  Everyday steps run without asking.  ' } },
        { value: 'odd', name: 'Odd', _meta: { 'codevello/warning': 7 } },
      ],
    },
    {
      id: 'model', category: 'model', type: 'select', name: 'Model', currentValue: 'team::gpt-6',
      options: [
        { group: 'team', name: 'Team', options: [
          { value: 'team::gpt-6', name: 'gpt-6', _meta: { 'codevello/model': { contextWindow: 400000, isNew: true } } },
          { value: 'team::own', name: 'own', _meta: { 'codevello/model': { contextWindow: null, isNew: false } } },
        ] },
        { group: 'azure', name: 'Azure', options: [], _meta: { 'codevello/modelList': { status: 'deployments', message: 'Enter the name of your deployment.' } } },
        { group: 'empty', name: 'Empty', options: [] },
      ],
    },
  ]);
  const modes = mode?.groups[0]?.options ?? [];
  assert.equal(modes[0]?.warning, undefined);
  assert.equal(modes[1]?.warning, 'Everyday steps run without asking.');
  assert.equal(modes[2]?.warning, undefined, 'a warning that is no text is none');
  assert.deepEqual(model?.groups[0]?.options[0], { value: 'team::gpt-6', name: 'gpt-6', contextWindow: 400000, isNew: true });
  assert.deepEqual(model?.groups[0]?.options[1], { value: 'team::own', name: 'own' });
  assert.deepEqual(model?.groups.map((group) => group.name), ['Team', 'Azure'], 'a group without models stays only if it says why');
  assert.equal(model?.groups[1]?.note, 'Enter the name of your deployment.');
});

test('usage says whether it was counted or estimated, and what came from the cache', () => {
  assert.deepEqual(usageReport({ used: 4210, size: 128000, _meta: { 'codevello/usage': { used: 'measured', cachedTokens: 3000 } } }), { used: 4210, size: 128000, estimated: false, cached: 3000 });
  assert.deepEqual(usageReport({ used: 900, size: 0, _meta: { 'codevello/usage': { used: 'estimated', cachedTokens: 0 } } }), { used: 900, size: 0, estimated: true });
  assert.deepEqual(usageReport({ used: 5, size: 10 }), { used: 5, size: 10, estimated: false }, 'an older program says nothing more');
  assert.equal(usageReport({ used: -1, size: 10 }), undefined);
  assert.equal(usageReport('nonsense'), undefined);
});

test('the account of the context window is read part by part', () => {
  const report = contextReport({
    model: 'gpt-4.1', contextWindow: 128000, contextWindowSource: 'server', maxOutputTokens: 8192, reportedTokens: null, estimatedTokens: 3987,
    parts: [
      { kind: 'projectRules', group: 'fixed', label: 'Project rules (AGENTS.md)', count: 1, tokens: 410 },
      { kind: 'toolResults', group: 'conversation', label: 'Tool results', count: 6, tokens: 1890 },
      { kind: 'odd', group: 'elsewhere', label: 'Odd', tokens: 1 },
      { kind: 'broken', label: 7, tokens: 1 },
    ],
  });
  assert.equal(report.window, 128000);
  assert.equal(report.reported, undefined, 'after the conversation got shorter nothing is counted yet');
  assert.equal(report.estimated, 3987);
  assert.deepEqual(report.parts.map((part) => [part.group, part.label, part.count, part.tokens]), [
    ['fixed', 'Project rules (AGENTS.md)', 1, 410],
    ['conversation', 'Tool results', 6, 1890],
    ['conversation', 'Odd', 1, 1],
  ]);
  const unknown = contextReport({ contextWindow: null, parts: [{ label: 'a', tokens: 3 }, { label: 'b', tokens: 4 }] });
  assert.equal(unknown.window, undefined);
  assert.equal(unknown.estimated, 7, 'without a sum the parts are added up');
  assert.deepEqual(contextReport('nonsense').parts, []);
});

test('the commands of a session are read by name', () => {
  assert.deepEqual(commandNames({ availableCommands: [{ name: 'compact', description: 'x' }, { description: 'no name' }, 'odd'] }), ['compact']);
  assert.deepEqual(commandNames({}), []);
});

test('what a prompt may carry is read from the capabilities, and an older program carries text alone', () => {
  const info = (promptCapabilities: unknown): ReturnType<typeof agentInfo> => agentInfo({ protocolVersion: 1, agentCapabilities: { promptCapabilities } });
  assert.equal(info(undefined).attach, undefined);
  assert.equal(info({ image: false, _meta: { 'codevello/images': { maxCount: 4 } } }).attach, undefined);
  // Images without a word on their size get the usual limits, and no files go along.
  const plain = info({ image: true }).attach;
  assert.equal(plain?.images.suggestedSide, 2048);
  assert.equal(plain?.images.maxCount, 10);
  assert.equal(plain?.files, undefined);
  const full = info({
    image: true,
    _meta: {
      'codevello/images': { mimeTypes: ['image/png', 7], maxCount: 4, maxBytes: 1000, maxTotalBytes: 3000, maxSide: 8000, suggestedSide: 1024 },
      'codevello/files': { maxBytes: 500, maxChars: 100 },
    },
  }).attach;
  assert.deepEqual(full, { images: { mimeTypes: ['image/png'], maxCount: 4, maxBytes: 1000, maxTotalBytes: 3000, suggestedSide: 1024 }, files: { maxBytes: 500 } });
});

test('a model says whether it sees images, and only yes and no are taken as known', () => {
  const [models] = selectOptions([
    {
      id: 'model',
      name: 'Model',
      category: 'model',
      type: 'select',
      currentValue: 'a',
      options: [
        { value: 'a', name: 'a', _meta: { 'codevello/model': { images: 'no' } } },
        { value: 'b', name: 'b', _meta: { 'codevello/model': { images: 'yes' } } },
        { value: 'c', name: 'c', _meta: { 'codevello/model': { images: 'unknown' } } },
        { value: 'd', name: 'd' },
      ],
    },
  ]);
  assert.deepEqual(models?.groups.flatMap((group) => group.options.map((option) => option.images)), ['no', 'yes', undefined, undefined]);
});

test('the commands in the background are read as listed, and one nobody can place is left out', () => {
  const listed = backgroundCommands([
    { id: 'c1', command: 'npm run dev', state: 'running', exitCode: null, startedAt: '2026-01-05T10:00:00Z', endedAt: null, lastLine: 'ready on port 5173' },
    { id: 'c2', command: 'npm test', state: 'exited', exitCode: 1, startedAt: '2026-01-05T10:00:00Z', endedAt: '2026-01-05T10:01:06Z', lastLine: '' },
    { id: 'c3', command: 'sleep 9', state: 'paused' },
    { command: 'no id', state: 'running' },
    'c5',
  ]);
  assert.deepEqual(listed, [
    { id: 'c1', command: 'npm run dev', state: 'running', startedAt: Date.parse('2026-01-05T10:00:00Z'), lastLine: 'ready on port 5173' },
    { id: 'c2', command: 'npm test', state: 'exited', exitCode: 1, startedAt: Date.parse('2026-01-05T10:00:00Z'), endedAt: Date.parse('2026-01-05T10:01:06Z') },
  ]);
  assert.deepEqual(backgroundCommands(undefined), []);
  assert.deepEqual(backgroundCommands([{ id: 'c1', command: 'x', state: 'running', startedAt: 'yesterday' }]), [{ id: 'c1', command: 'x', state: 'running' }]);
});
