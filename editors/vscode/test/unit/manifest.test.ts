// What the package promises, checked against its own files.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { test } from 'node:test';

// Tests run from the extension's directory, as `npm test` starts them.
const ROOT = process.cwd();
const manifest = JSON.parse(readFileSync(join(ROOT, 'package.json'), 'utf8')) as Record<string, unknown>;

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? sources(path) : [path];
  });
}

const SOURCES = sources(join(ROOT, 'src')).map((path) => ({
  path: relative(ROOT, path).replace(/\\/g, '/'),
  text: readFileSync(path, 'utf8'),
}));

test('the publisher is named once, and the version is that of the program', () => {
  assert.equal(String(manifest['publisher']).toLowerCase(), 'niccaswilliams');
  assert.equal(manifest['name'], 'codevello');
  const repeated = SOURCES.filter((source) => /niccaswilliams\.codevello/i.test(source.text));
  assert.deepEqual(repeated.map((source) => source.path), [], 'the identifier is derived, not written down');
  const program = JSON.parse(readFileSync(join(ROOT, '../../package.json'), 'utf8')) as { version: string };
  assert.equal(manifest['version'], program.version);
});

test('a first version is marked as a preview', () => {
  assert.equal(manifest['preview'], true);
});

test('it starts nothing in a workspace that is not trusted and keeps its path setting out of workspaces', () => {
  const capabilities = manifest['capabilities'] as { untrustedWorkspaces: { supported: unknown; restrictedConfigurations: string[] } };
  assert.equal(capabilities.untrustedWorkspaces.supported, 'limited');
  assert.deepEqual(capabilities.untrustedWorkspaces.restrictedConfigurations, ['codevello.executablePath']);
  const contributes = manifest['contributes'] as { configuration: { properties: Record<string, { scope: string }> } };
  assert.equal(contributes.configuration.properties['codevello.executablePath']?.scope, 'machine');
  const controller = SOURCES.find((source) => source.path === 'src/chat/controller.ts')?.text ?? '';
  assert.ok(controller.indexOf('vscode.workspace.isTrusted') < controller.indexOf('new AgentProcess('));
});

test('only one module starts a process, and none opens a connection or reports usage', () => {
  const starters = SOURCES.filter((source) => /node:child_process/.test(source.text));
  assert.deepEqual(starters.map((source) => source.path), ['src/agent/process.ts']);
  const network = /\bfetch\(|XMLHttpRequest|WebSocket|node:https?|node:net|node:dgram|sendBeacon|telemetry/i;
  const calling = SOURCES.filter((source) => network.test(source.text));
  assert.deepEqual(calling.map((source) => source.path), []);
});

test('nothing writes project files: the only file calls make the storage folder and the program executable', () => {
  const writing = /\b(writeFile|appendFile|createWriteStream|rmSync|unlink|rename|copyFile|applyEdit|WorkspaceEdit)\b/;
  const writers = SOURCES.filter((source) => writing.test(source.text));
  assert.deepEqual(writers.map((source) => source.path), []);
});

test('the view never builds markup from text', () => {
  const markup = /\.innerHTML|\.outerHTML|insertAdjacentHTML|document\.write|\beval\(|new Function\(/;
  const offenders = SOURCES.filter((source) => source.path.startsWith('src/webview/') && markup.test(source.text));
  assert.deepEqual(offenders.map((source) => source.path), []);
});

test('the page allows this extension\u2019s script and style and nothing else', () => {
  const view = SOURCES.find((source) => source.path === 'src/chat/view.ts')?.text ?? '';
  assert.match(view, /default-src 'none'/);
  assert.match(view, /script-src 'nonce-\$\{nonce\}'/);
  assert.doesNotMatch(view, /unsafe-inline|unsafe-eval|https:|http:/);
});
