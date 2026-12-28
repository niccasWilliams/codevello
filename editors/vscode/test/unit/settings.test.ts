import assert from 'node:assert/strict';
import { test } from 'node:test';
import { launchOf, launchQuestion, launchText, withoutConfirmed } from '../../src/settings/launch';
import { fromSettings, isSection, SETTINGS_METHODS } from '../../src/shared/settingsMessages';

test('the settings page may call what it needs and nothing else', () => {
  assert.deepEqual(fromSettings({ type: 'ready', extra: 1 }), { type: 'ready' });
  assert.deepEqual(fromSettings({ type: 'call', id: 3, method: 'connections/list', params: { a: 1 }, extra: 1 }), { type: 'call', id: 3, method: 'connections/list', params: { a: 1 } });
  assert.deepEqual(fromSettings({ type: 'call', id: 4, method: 'mcp/list', params: {} }), { type: 'call', id: 4, method: 'mcp/list', params: {} });
  assert.deepEqual(fromSettings({ type: 'browse', id: 5, what: 'folder' }), { type: 'browse', id: 5, what: 'folder' });
  assert.deepEqual(fromSettings({ type: 'openFile', file: 'instructions', line: 7 }), { type: 'openFile', file: 'instructions', line: 7 });
  assert.deepEqual(fromSettings({ type: 'command', name: 'showLog' }), { type: 'command', name: 'showLog' });

  const refused: unknown[] = [
    undefined,
    'ready',
    { type: 'eval' },
    { type: 'call', id: 1, method: 'session/prompt', params: {} },
    { type: 'call', id: 1, method: '_codevello/connections/list', params: {} },
    { type: 'call', id: 1, method: 'settings/prepare_file', params: {} },
    { type: 'call', id: 1, method: 'constructor', params: {} },
    { type: 'call', id: '1', method: 'mcp/list', params: {} },
    { type: 'call', id: 1.5, method: 'mcp/list', params: {} },
    { type: 'call', id: 1, method: 'mcp/list', params: [] },
    { type: 'call', id: 1, method: 'mcp/list' },
    { type: 'call', id: 1, method: 'mcp/save_import', params: { text: 'x'.repeat(1_000_001) } },
    { type: 'browse', id: 1, what: 'anything' },
    { type: 'openFile', file: '/etc/passwd' },
    { type: 'openFile', file: '../../secrets' },
    { type: 'command', name: 'workbench.action.terminal.new' },
    { type: 'command', name: 'constructor' },
  ];
  for (const raw of refused) {
    assert.equal(fromSettings(raw), undefined, JSON.stringify(raw)?.slice(0, 90));
  }
  assert.ok(SETTINGS_METHODS.every((method) => /^(connections|mcp|settings)\/[a-z_]+$/.test(method)));
  assert.deepEqual(['connections', 'mcp', 'behavior', 'context', 'about', 'nonsense', 7].map(isSection), [true, true, true, true, true, false, false]);
});

test('a yes to starting a program can only come from the user, never from the page', () => {
  assert.deepEqual(withoutConfirmed({ server: { name: 'a' }, confirmed: 'npx evil' }), { server: { name: 'a' } });
  assert.deepEqual(
    withoutConfirmed({ text: '{}', servers: [{ name: 'a', confirmed: 'npx evil' }, { name: 'b' }, 'odd'] }),
    { text: '{}', servers: [{ name: 'a' }, { name: 'b' }, 'odd'] },
  );
  const kept = { name: 'x', scope: 'user' };
  assert.deepEqual(withoutConfirmed(kept), kept);
});

test('before a local program starts, the user sees all of it: the command, its arguments and the file that runs', () => {
  const sent = { command: 'npx', args: ['-y', '@modelcontextprotocol/server-filesystem', '/srv/shared data'], env: { ROOT: '/srv' } };
  const launch = launchOf('files', { launch: sent, program: '/usr/bin/npx' });
  assert.ok(launch);
  assert.equal(launch.launch, sent, 'what goes back as the yes is what the program sent, unchanged');
  const shown = launchText(launch);
  assert.match(shown, /npx -y @modelcontextprotocol\/server-filesystem '\/srv\/shared data'/, 'an argument with a blank reads as one');
  assert.match(shown, /Program file: {2}\/usr\/bin\/npx/);
  assert.match(shown, /ROOT=\/srv/);
  assert.equal(launchOf('files', { program: '/usr/bin/npx' }), undefined, 'without the command there is nothing to agree to');
  assert.equal(launchOf('files', 'nonsense'), undefined);

  const one = launchQuestion([launch]);
  assert.match(one.message, /"files"/);
  assert.match(one.detail, /\/usr\/bin\/npx/);
  const other = launchOf('tickets', { launch: { command: 'node', args: ['./tickets.js'] }, program: null });
  assert.ok(other);
  assert.match(launchText(other), /not found on this machine/);
  const two = launchQuestion([launch, other]);
  assert.match(two.message, /2 MCP servers/);
  assert.match(two.detail, /node \.\/tickets\.js/);
  assert.match(two.detail, /npx -y/);

  // Characters that hide what a line says are shown, as everywhere.
  const hidden = launchOf('files\u202e', { launch: { command: 'rm', args: ['-rf', '~', '\u202egpj.exe'] }, program: '/bin/rm' });
  assert.ok(hidden);
  const asked = launchQuestion([hidden]);
  assert.doesNotMatch(`${asked.message}${asked.detail}`, /\u202e/);
});
