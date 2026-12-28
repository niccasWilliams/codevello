import assert from 'node:assert/strict';
import { test } from 'node:test';
import { MAX_DETAIL_CHARS, Transcript } from '../../src/chat/transcript';
import type { Item } from '../../src/shared/model';

const transcript = (): Transcript => new Transcript((path) => path.replace('/w/', ''));
const chunk = (kind: string, text: string): unknown => ({ sessionUpdate: kind, content: { type: 'text', text } });
const tool = (items: readonly Item[], index = 0): Extract<Item, { kind: 'tool' }> => {
  const found = items.filter((item) => item.kind === 'tool')[index];
  assert.ok(found?.kind === 'tool');
  return found;
};

const DIFF = { type: 'diff', path: '/w/guide.md', oldText: 'timeout = 30\n', newText: 'timeout = 60\n' };
const APPROVAL = {
  sessionId: 's',
  toolCall: {
    toolCallId: 'call-1',
    title: 'Change guide.md',
    status: 'pending',
    content: [DIFF],
    rawInput: { path: 'guide.md', additions: 1, deletions: 1 },
    _meta: { 'codevello/reason': 'Writing to guide.md needs your approval.' },
  },
  options: [
    { optionId: 'allow-once', name: 'Allow once', kind: 'allow_once' },
    { optionId: 'deny', name: 'Deny', kind: 'reject_once' },
  ],
};

test('streamed text grows one item until something else comes between', () => {
  const log = transcript();
  log.user('hi', []);
  const first = log.update(chunk('agent_message_chunk', 'Hel'));
  const second = log.update(chunk('agent_message_chunk', 'lo'));
  log.update(chunk('agent_thought_chunk', 'hm'));
  log.update(chunk('agent_message_chunk', 'Again'));
  log.update(chunk('agent_message_chunk', ''));

  assert.equal(first[0]?.type, 'append');
  assert.deepEqual(second, [{ type: 'delta', id: 'i2', text: 'lo' }]);
  assert.deepEqual(
    log.snapshot().map((item) => [item.kind, 'text' in item ? item.text : '']),
    [['user', 'hi'], ['assistant', 'Hello'], ['thought', 'hm'], ['assistant', 'Again']],
  );
});

test('a tool call is one item from its start to its result', () => {
  const log = transcript();
  log.update({ sessionUpdate: 'tool_call', toolCallId: 'call-1', title: 'Read guide.md', kind: 'read', status: 'in_progress' });
  log.update({
    sessionUpdate: 'tool_call_update',
    toolCallId: 'call-1',
    status: 'completed',
    content: [{ type: 'content', content: { type: 'text', text: '1 line' } }],
    _meta: { 'codevello/durationMs': 12 },
  });

  assert.equal(log.snapshot().length, 1);
  const item = tool(log.snapshot());
  assert.deepEqual([item.title, item.toolKind, item.status, item.detail, item.durationMs], ['Read guide.md', 'read', 'done', '1 line', 12]);
});

test('an approval is shown on its tool call with both texts kept for the diff view', () => {
  const log = transcript();
  log.update({ sessionUpdate: 'tool_call', toolCallId: 'call-1', title: 'Edit guide.md', kind: 'edit', status: 'in_progress' });
  log.approvalRequested('a1', APPROVAL);

  const waiting = tool(log.snapshot());
  assert.equal(waiting.status, 'waiting');
  assert.deepEqual(waiting.diff, { label: 'guide.md', canOpen: true, additions: 1, deletions: 1 });
  assert.deepEqual(waiting.approval?.choices, [
    { id: 'allow-once', label: 'Allow once', role: 'once' },
    { id: 'deny', label: 'Deny', role: 'deny' },
  ]);
  assert.equal(waiting.approval?.reason, 'Writing to guide.md needs your approval.');
  assert.deepEqual(log.diff(waiting.id), { path: '/w/guide.md', before: 'timeout = 30\n', after: 'timeout = 60\n' });
  assert.deepEqual(log.open(), { approvals: ['a1'], questions: [] });

  log.approvalResolved('a1', 'allowed');
  assert.equal(tool(log.snapshot()).status, 'running');
  assert.equal(tool(log.snapshot()).approval?.outcome, 'allowed');
  // An answer counts once.
  assert.deepEqual(log.approvalResolved('a1', 'denied'), []);
  assert.deepEqual(log.open(), { approvals: [], questions: [] });
});

test('a command to approve is kept in full, and a denial fails the call', () => {
  const log = transcript();
  const command = 'cargo test --workspace && echo done';
  log.approvalRequested('a1', {
    toolCall: { toolCallId: 'call-9', title: 'Run a shell command', content: [{ type: 'content', content: { type: 'text', text: command } }] },
    options: [{ optionId: 'allow-session', name: 'Allow every command this session', kind: 'allow_always' }],
  });
  const item = tool(log.snapshot());
  assert.equal(item.approval?.body, command);
  assert.deepEqual(item.approval?.choices.map((choice) => choice.role), ['session']);

  log.approvalResolved('a1', 'denied');
  assert.equal(tool(log.snapshot()).status, 'failed');
});

test('the end of a turn leaves nothing running and nothing to answer', () => {
  const log = transcript();
  log.update({ sessionUpdate: 'tool_call', toolCallId: 'call-1', title: 'Run', kind: 'execute', status: 'in_progress' });
  log.approvalRequested('a1', { ...APPROVAL, toolCall: { ...APPROVAL.toolCall, toolCallId: 'call-2' } });
  log.questionAsked('q1', { question: 'Which?', options: [{ label: 'A' }], choiceField: 'choice', textField: 'answer' });

  log.settle();

  assert.deepEqual(log.snapshot().map((item) => (item.kind === 'tool' ? item.status : item.kind)), ['failed', 'failed', 'question']);
  assert.equal(tool(log.snapshot(), 1).approval?.outcome, 'cancelled');
  const question = log.snapshot()[2];
  assert.ok(question?.kind === 'question' && question.answer === null);
  assert.deepEqual(log.settle(), []);
});

test('notices and unknown updates', () => {
  const log = transcript();
  log.update({ sessionUpdate: 'notice', severity: 'warning', title: 'Answer cut off', description: 'Raise max_tokens.' });
  log.update({ sessionUpdate: 'compaction_update', compactionId: 'c', status: 'completed', _meta: { 'codevello/detail': '40 to 6 messages.' } });
  assert.deepEqual(log.update({ sessionUpdate: 'something_new', value: 1 }), []);
  assert.deepEqual(log.update('junk'), []);
  assert.deepEqual(log.update({ sessionUpdate: 'tool_call_update', status: 'completed' }), []);

  assert.deepEqual(
    log.snapshot().map((item) => (item.kind === 'notice' ? [item.severity, item.title, item.text] : [])),
    [['warning', 'Answer cut off', 'Raise max_tokens.'], ['info', 'History compacted', '40 to 6 messages.']],
  );
});

const FENCED = [{ type: 'content', content: { type: 'text', text: '```\none\n```' } }];
const running = (output: string): unknown => ({ sessionUpdate: 'tool_call_update', toolCallId: 'call-1', rawOutput: { output }, content: FENCED });

test('the output of a running command replaces what was shown, as plain text', () => {
  const log = transcript();
  log.update({ sessionUpdate: 'tool_call', toolCallId: 'call-1', title: 'Run npm test', kind: 'execute', status: 'in_progress' });

  // Nothing but the output changes, which is what lets the view leave the row alone.
  assert.deepEqual(log.update(running('one\r\n')), [{ type: 'patch', id: 'i1', patch: { detail: 'one\n' } }]);
  assert.equal(tool(log.snapshot()).status, 'running');

  // Colour codes and the line ends of Windows draw nothing; any other control character stays to be spelled out.
  log.update(running('one\r\n\u001b[1;31mtwo\u001b[0m\rthree\u0007\u001b[2K'));
  assert.equal(tool(log.snapshot()).detail, 'one\ntwo\rthree\u0007\u001b[2K');

  log.update({
    sessionUpdate: 'tool_call_update',
    toolCallId: 'call-1',
    status: 'failed',
    rawOutput: { summary: 'exit code 3', output: 'one\ntwo\n[stderr]\nboom' },
    content: FENCED,
    _meta: { 'codevello/durationMs': 2400 },
  });
  const done = tool(log.snapshot());
  assert.deepEqual([done.status, done.detail, done.note, done.durationMs], ['failed', 'one\ntwo\n[stderr]\nboom', 'exit code 3', 2400]);
});

test('a command that wrote nothing shows how it ended, not the fence meant for other editors', () => {
  const log = transcript();
  log.update({ sessionUpdate: 'tool_call', toolCallId: 'call-1', title: 'Run true', kind: 'execute', status: 'in_progress' });
  log.update(running(''));
  assert.equal(tool(log.snapshot()).detail, '');
  log.update({ sessionUpdate: 'tool_call_update', toolCallId: 'call-1', status: 'completed', rawOutput: { summary: 'exit code 0' }, content: FENCED });
  const done = tool(log.snapshot());
  assert.deepEqual([done.detail, done.note], ['exit code 0', undefined]);
});

test('long output is cut: its start while the command runs, start and end once it is done', () => {
  const log = transcript();
  const output = `${'a'.repeat(MAX_DETAIL_CHARS)}${'b'.repeat(5_000)}END`;
  log.update({ sessionUpdate: 'tool_call', toolCallId: 'call-1', title: 'Run', kind: 'execute', status: 'in_progress' });

  log.update(running(output.slice(0, MAX_DETAIL_CHARS + 10)));
  const early = tool(log.snapshot()).detail;
  log.update(running(output));
  const later = tool(log.snapshot()).detail;
  // What is shown of it does not move while more arrives.
  assert.equal(early.slice(0, MAX_DETAIL_CHARS), later.slice(0, MAX_DETAIL_CHARS));
  assert.match(early, /\n\u2026 10 characters more so far, not shown\.$/);
  assert.match(later, /\n\u2026 5,003 characters more so far, not shown\.$/);

  log.update({ sessionUpdate: 'tool_call_update', toolCallId: 'call-1', status: 'completed', rawOutput: { summary: 'exit code 0', output } });
  const done = tool(log.snapshot()).detail;
  assert.ok(done.startsWith('aaaa') && done.endsWith('bbbEND'));
  assert.match(done, /\n\u2026 5,003 characters are not shown \u2026\n/);
  assert.ok(done.length < MAX_DETAIL_CHARS + 100);
});
