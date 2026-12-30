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

test('it is published as a release', () => {
  // A preview goes to the pre-release channel. With nothing else there, the button to install
  // the extension fails: "it has no release version".
  assert.equal(manifest['preview'], false);
});

test('it starts nothing in a workspace that is not trusted and keeps its path setting out of workspaces', () => {
  const capabilities = manifest['capabilities'] as { untrustedWorkspaces: { supported: unknown; restrictedConfigurations: string[] } };
  assert.equal(capabilities.untrustedWorkspaces.supported, 'limited');
  assert.deepEqual(capabilities.untrustedWorkspaces.restrictedConfigurations, ['codevello.executablePath']);
  const contributes = manifest['contributes'] as { configuration: { properties: Record<string, { scope: string }> } };
  assert.equal(contributes.configuration.properties['codevello.executablePath']?.scope, 'machine');
  // One module starts the program, for all chats of the window, and looks at the trust first.
  const agent = SOURCES.find((source) => source.path === 'src/chat/agent.ts')?.text ?? '';
  assert.ok(agent.includes('new AgentProcess('));
  assert.ok(agent.indexOf('vscode.workspace.isTrusted') < agent.indexOf('new AgentProcess('));
  assert.deepEqual(SOURCES.filter((source) => /new AgentProcess\(/.test(source.text)).map((source) => source.path), ['src/chat/agent.ts']);
});

test('only the two modules that talk to the program start a process, and none opens a connection or reports usage', () => {
  const starters = SOURCES.filter((source) => /node:child_process/.test(source.text));
  assert.deepEqual(starters.map((source) => source.path), ['src/agent/process.ts', 'src/gitlab/server.ts']);
  const network = /\bfetch\(|XMLHttpRequest|WebSocket|node:https?|node:net|node:dgram|sendBeacon|telemetry/i;
  const calling = SOURCES.filter((source) => network.test(source.text));
  assert.deepEqual(calling.map((source) => source.path), []);
});

test('nothing writes project files, except that the user has the editor save what is unsaved there', () => {
  const writing = /\b(writeFile|appendFile|createWriteStream|rmSync|unlink|copyFile|applyEdit|WorkspaceEdit)\b|\brename(Sync)?\(|\.save(As)?\(/;
  const writers = SOURCES.filter((source) => writing.test(source.text));
  assert.deepEqual(writers.map((source) => source.path), ['src/chat/controller.ts', 'src/workbench/panel.ts']);
  for (const writer of writers) {
    assert.deepEqual(writer.text.match(new RegExp(writing, 'g')) ?? [], ['.save('], `${writer.path} saves in one place`);
  }
  assert.match(writers[0]?.text ?? '', /private async approve\([^}]*\{[^]*?document\.save\(\)[^]*?private resolveApproval/, 'and only as an answer of the user');
  // The workbench has the program change a file on disk. What the editor holds unsaved of that
  // file is saved first, and only after the user said so.
  assert.match(writers[1]?.text ?? '', /private async saved\([^}]*\{[^]*?await this\.host\.confirm\([^]*?if \(!sure\) \{\s*return false;[^]*?document\.save\(\)/, 'and only as an answer of the user');
});

test('code of an answer reaches an editor in one place, as typing would, and is never saved from here', () => {
  const typing = SOURCES.filter((source) => /\beditor\.edit\(|TextEditorEdit|insertSnippet/.test(source.text));
  assert.deepEqual(typing.map((source) => source.path), ['src/chat/controller.ts', 'src/gitlab/help.ts']);
  assert.equal((typing[0]?.text.match(/\beditor\.edit\(/g) ?? []).length, 1);
  // The help with pipelines writes what the user clicked: a version, a value, missing inputs.
  assert.deepEqual(typing[1]?.text.match(/\beditor\.edit\(|TextEditorEdit|insertSnippet/g), ['insertSnippet']);
});

test('the settings page reaches the program only through methods the host lists, and can never say yes for the user', () => {
  const panel = SOURCES.find((source) => source.path === 'src/settings/panel.ts')?.text ?? '';
  assert.match(panel, /withoutConfirmed\(message\.params\)/, 'a yes the page sent along is dropped');
  assert.match(panel, /default-src 'none'/);
  assert.match(panel, /script-src 'nonce-\$\{nonce\}'/);
  assert.doesNotMatch(panel, /unsafe-inline|unsafe-eval/);
  const opening = SOURCES.filter((source) => /openExternal\(/.test(source.text));
  assert.deepEqual(opening.map((source) => source.path), ['src/settings/panel.ts', 'src/workbench/panel.ts'], 'a browser is opened by the two pages in a tab, once each');
  assert.ok(panel.indexOf("page.scheme !== 'https'") < panel.indexOf('openExternal('), 'and only for an address of the web');
});

test('the workbench page is held as the others are: its own script, a web address only, and no yes of its own', () => {
  const panel = SOURCES.find((source) => source.path === 'src/workbench/panel.ts')?.text ?? '';
  assert.match(panel, /default-src 'none'/);
  assert.match(panel, /script-src 'nonce-\$\{nonce\}'/);
  assert.doesNotMatch(panel, /unsafe-inline|unsafe-eval/);
  assert.equal((panel.match(/openExternal\(/g) ?? []).length, 1);
  assert.match(panel, /if \(page\.scheme === 'https' \|\| page\.scheme === 'http'\) \{\s*await vscode\.env\.openExternal\(page\);/, 'a browser only for an address of the web');
  // The page names a change by the id of its preview. What is run, and whether a typed name
  // matches, is decided where the preview is kept: in the host.
  const desk = SOURCES.find((source) => source.path === 'src/workbench/desk.ts')?.text ?? '';
  assert.match(desk, /this\.waiting\.get\(/, 'a change runs only from a preview the host kept');
  assert.match(desk, /typed !== [\w.]*confirm/, 'and a dangerous one only with the name typed');
  const page = SOURCES.filter((source) => source.path.startsWith('src/workbench/page/'));
  assert.ok(page.length > 0);
  assert.deepEqual(page.filter((source) => /actions\/run/.test(source.text)).map((source) => source.path), [], 'the page cannot name the method that runs a change');
});

test('the view never builds markup from text', () => {
  const markup = /\.innerHTML|\.outerHTML|insertAdjacentHTML|document\.write|\beval\(|new Function\(/;
  const offenders = SOURCES.filter((source) => /^src\/(webview|settings|workbench)\//.test(source.path) && markup.test(source.text));
  assert.deepEqual(offenders.map((source) => source.path), []);
});

test('the page allows this extension\u2019s script and style and nothing else', () => {
  // The side bar and a tab show the same page, which is built in one place.
  const view = SOURCES.find((source) => source.path === 'src/chat/page.ts')?.text ?? '';
  const pages = SOURCES.filter((source) => source.path.startsWith('src/chat/') && /webview\.html\s*=/.test(source.text));
  assert.deepEqual(pages.map((source) => source.path), ['src/chat/page.ts']);
  assert.match(view, /default-src 'none'/);
  assert.match(view, /script-src 'nonce-\$\{nonce\}'/);
  assert.doesNotMatch(view, /unsafe-inline|unsafe-eval|https:|http:/);
});

const contributes = manifest['contributes'] as {
  commands: { command: string; title: string }[];
  menus: Record<string, { command: string; when?: string }[]>;
  configuration: { properties: Record<string, { default?: unknown }> };
};

test('every command the package offers is one the extension registers, and every menu names one of them', () => {
  const code = SOURCES.map((source) => source.text).join('\n');
  const offered = contributes.commands.map((entry) => entry.command);
  for (const command of offered) {
    assert.ok(code.includes(`'${command}'`), `${command} is registered`);
  }
  for (const [menu, entries] of Object.entries(contributes.menus)) {
    for (const entry of entries) {
      assert.ok(offered.includes(entry.command), `${menu} names ${entry.command}`);
    }
  }
});

test('the quick fixes only run from where they are offered, and an answer at a diff only for a change that waits', () => {
  const palette = new Map((contributes.menus['commandPalette'] ?? []).map((entry) => [entry.command, entry.when]));
  assert.equal(palette.get('codevello.fixProblems'), 'false');
  assert.equal(palette.get('codevello.explainProblems'), 'false');
  for (const command of ['codevello.allowChange', 'codevello.denyChange']) {
    assert.equal(palette.get(command), 'resourceScheme == codevello-review');
    const shown = (contributes.menus['editor/title'] ?? []).find((entry) => entry.command === command);
    assert.equal(shown?.when, 'resourceScheme == codevello-review');
    const offered = contributes.commands.find((entry) => entry.command === command) as { enablement?: string };
    assert.equal(offered.enablement, 'codevello.canDecide');
  }
});

test('the list of chats is offered only where the program keeps chats', () => {
  const places = ['view/title', 'commandPalette'].map((menu) => (contributes.menus[menu] ?? []).find((entry) => entry.command === 'codevello.previousChats'));
  assert.deepEqual(places.map((entry) => entry?.when), ['view == codevello.chat && codevello.canOpenChats', 'codevello.canOpenChats']);
});

test('a terminal is opened in one place, with the program itself and no shell', () => {
  const opening = SOURCES.filter((source) => /createTerminal\(/.test(source.text));
  assert.deepEqual(opening.map((source) => source.path), ['src/terminal.ts']);
  const terminal = opening[0]?.text ?? '';
  assert.match(terminal, /shellPath: located\.path/);
  assert.doesNotMatch(terminal, /shellArgs/);
  // A command of an answer is put at the prompt and left there: nothing sends the Enter.
  const sent = terminal.match(/sendText\([^)]*\)/g) ?? [];
  assert.deepEqual(sent, ['sendText(command, false)']);
  assert.deepEqual(SOURCES.filter((source) => /sendText\(|sendSequence/.test(source.text)).map((source) => source.path), ['src/terminal.ts']);
  assert.ok(terminal.indexOf('vscode.workspace.isTrusted') < terminal.indexOf('createTerminal('));
});

test('the README shows on the Marketplace: every address in it is absolute and secure, and no picture is an SVG', () => {
  const readme = readFileSync(join(ROOT, 'README.md'), 'utf8');
  const targets = [...readme.matchAll(/\]\(([^)\s]+)[^)]*\)/g)].map((match) => match[1] ?? '');
  assert.ok(targets.length > 4);
  for (const target of targets) {
    assert.match(target, /^https:\/\//, target);
  }
  const pictures = [...readme.matchAll(/!\[[^\]]*\]\(([^)\s]+)/g)].map((match) => match[1] ?? '');
  assert.ok(pictures.length > 0);
  for (const picture of pictures) {
    assert.doesNotMatch(picture, /\.svg(\?|$)/i, picture);
    // A picture of this repository has to be in it, at the path its address names.
    const own = /^https:\/\/raw\.githubusercontent\.com\/niccasWilliams\/codevello\/main\/(.+)$/.exec(picture);
    assert.ok(own, `${picture} is served from the main branch of this repository`);
    assert.ok(statSync(join(ROOT, '../..', own[1] ?? '')).isFile(), picture);
  }
  assert.doesNotMatch(readme, /<img|<picture/i, 'pictures are written as Markdown, which every reader of it shows');
});

test('the picture in the README is sharp where it is shown at half its size', () => {
  const png = readFileSync(join(ROOT, 'art/overview.png'));
  assert.equal(png.subarray(1, 4).toString('latin1'), 'PNG');
  const [width, height] = [png.readUInt32BE(16), png.readUInt32BE(20)];
  assert.ok(width >= 1800 && width <= 2400, `width ${width}`);
  assert.ok(height / width > 0.5 && height / width < 0.75, `${width}x${height}`);
});

/** Every source a page is built from: its entry and all it imports, directly or not. */
function pageSources(entry: string): string[] {
  const seen = new Set<string>();
  const walk = (path: string): void => {
    const source = SOURCES.find((candidate) => candidate.path === path);
    if (source === undefined || seen.has(path)) {
      return;
    }
    seen.add(path);
    for (const [, from] of source.text.matchAll(/^import (?!type )[^;]*? from '(\.[^']+)';/gm)) {
      walk(join(path, '..', from ?? '').replace(/\\/g, '/') + '.ts');
    }
  };
  walk(entry);
  return [...seen];
}

test('each page asks the editor for its channel once: a second time the editor refuses, and the page stays empty', () => {
  for (const entry of ['src/webview/main.ts', 'src/settings/page/main.ts', 'src/workbench/page/main.ts']) {
    const asking = pageSources(entry).filter((path) => /= acquireVsCodeApi\(\)/.test(SOURCES.find((source) => source.path === path)?.text ?? ''));
    assert.equal(asking.length, 1, `${entry} is built from ${asking.join(' and ')}`);
  }
});


test('no shortcut takes one of the editor\u2019s own', () => {
  const { keybindings } = manifest['contributes'] as { keybindings: { key: string; mac: string }[] };
  // "Show Remote Menu" on Windows and Linux, and "Toggle Overtype" on macOS, are on O.
  const taken = ['ctrl+alt+o', 'cmd+alt+o'];
  assert.deepEqual(keybindings.flatMap(({ key, mac }) => [key, mac]).filter((key) => taken.includes(key)), []);
});
