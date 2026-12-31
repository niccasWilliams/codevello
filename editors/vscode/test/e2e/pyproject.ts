// The view beside a pyproject.toml in the editor, with the program itself reading a file
// made here: it opens beside the text, follows what is typed before it is saved, keeps the
// last state while the text is broken, leads from an entry to its line, and from a version
// that is behind to the workbench. The project is the one of the stand-in, so what the
// program says here is held against the answers the stand-in keeps.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, realpathSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import * as vscode from 'vscode';
import type { TestApi } from '../../src/extension';
import { answerOf, FILE, FOLDER, halfTyped, LOCK, NEIGHBOURS, PIPELINE, PROJECT, SECRETS } from '../standin/pyproject';
import type { Tools as Base } from './gitlab';

export interface Tools extends Base {
  readonly until: <T>(what: string, probe: () => T | undefined | false | Promise<T | undefined | false>, patience?: number) => Promise<T>;
  /** The folder of the project the editor has open. */
  readonly project: string;
  /** Presses the pointer on an element of the page. */
  readonly click: (selector: string) => Promise<unknown>;
  /** What an expression yields in the page, with `doc` and `win` naming it. */
  readonly read: <T>(expression: string) => Promise<T>;
  /** The same in the page of the workbench. */
  readonly readWorkbench: <T>(expression: string) => Promise<T>;
}

const SIZE = { width: 1440, height: 900, scale: 2, withoutTitle: true };
const OTHER_LOOKS = [['light', 'Default Light Modern'], ['hc-dark', 'Default High Contrast'], ['hc-light', 'Default High Contrast Light']] as const;
const quoted = (text: string): string => JSON.stringify(text);

function lineOf(text: string, part: string): number {
  const at = text.indexOf(part);
  assert.ok(at >= 0, `the file has no ${part}`);
  return text.slice(0, at).split('\n').length;
}

export async function pyproject(api: TestApi, tools: Tools): Promise<void> {
  const { until, shot, theme, click, read } = tools;
  const text = (selector: string): Promise<string> => read<string>(`doc.querySelector(${quoted(selector)})?.textContent ?? ''`);
  const count = (selector: string): Promise<number> => read<number>(`doc.querySelectorAll(${quoted(selector)}).length`);
  /** Marks the entry whose words begin with `words`, so that the pointer can find it. */
  const entry = async (kind: string, words: string): Promise<string> => {
    const found = await until(`the entry ${words}`, () =>
      read<boolean>(
        `(() => { doc.querySelectorAll('[data-e2e]').forEach((el) => el.removeAttribute('data-e2e')); const hit = [...doc.querySelectorAll(${quoted(`.jump${kind}`)})].find((el) => el.textContent.trim().startsWith(${quoted(words)})); if (hit) { hit.setAttribute('data-e2e', 'hit'); hit.scrollIntoView({ block: 'center' }); } return hit != null; })()`,
      ),
    );
    assert.ok(found);
    return '[data-e2e="hit"]';
  };

  const gitIn = (folder: string, ...args: string[]): void => {
    execFileSync('git', ['-C', folder, '-c', 'user.name=Robin Example', '-c', 'user.email=robin@example.com', '-c', 'commit.gpgsign=false', ...args], { stdio: 'ignore' });
  };
  const repository = (folder: string, project: string, files: Readonly<Record<string, string>>, tags: readonly string[]): void => {
    for (const [name, content] of Object.entries(files)) {
      mkdirSync(dirname(join(folder, name)), { recursive: true });
      writeFileSync(join(folder, name), content);
    }
    gitIn(folder, 'init', '-q', '-b', 'main');
    gitIn(folder, 'remote', 'add', 'origin', `git@git.example.com:${project}.git`);
    gitIn(folder, 'add', '--', ...Object.keys(files));
    gitIn(folder, 'commit', '-q', '-m', 'Start');
    for (const tag of tags) {
      gitIn(folder, 'tag', tag);
    }
  };
  // Beside the project are the repositories of the stand-in: one publishes a newer version of
  // a package the project pins, the other has no tag of the name the project asks for.
  const beside = join(dirname(tools.project), 'repos');
  for (const neighbour of NEIGHBOURS) {
    repository(join(beside, neighbour.project), neighbour.project, neighbour.files, neighbour.tags);
  }
  const path = join(tools.project, 'pyproject.toml');
  repository(tools.project, PROJECT, { 'pyproject.toml': FILE, '.gitlab-ci.yml': PIPELINE, 'uv.lock': LOCK }, []);
  const settings = vscode.workspace.getConfiguration('codevello.gitlab');
  await settings.update('roots', [beside], vscode.ConfigurationTarget.Global);

  // The button in the title bar of the file runs this command with the file.
  const document = await vscode.workspace.openTextDocument(vscode.Uri.file(path));
  const editor = await vscode.window.showTextDocument(document, vscode.ViewColumn.One);
  assert.equal(api.controller.greeted, false, 'the program runs only once something asks for it');
  await vscode.commands.executeCommand('codevello.showPyproject', document.uri);
  await until('the page beside the text', () => api.pyproject.isLoaded);
  await until('the file read by the real program', async () => (await text('.head h1 .name > span')) === 'storefront', 60_000);
  assert.equal(vscode.window.tabGroups.all.length, 2, 'the page opens beside the text');
  assert.equal(vscode.window.activeTextEditor?.document, document, 'the cursor stays in the text');
  assert.equal(await count('.notice'), 0, await text('.notice'));

  // Most important first, and nothing of the file swallowed.
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.part-title > span:first-of-type')].map((el) => el.textContent)`), ['Dependencies', 'Sources', 'Commands', 'Tools', 'Build', 'Pipeline', 'Also in this file']);
  assert.match(await text('.head .version'), /^2\.4\.0/);
  assert.match(await text('.facts'), /Python 3\.11 or newer, below 3\.14/);
  assert.match(await text('#dependencies'), /0\.27\.0 or newer, below 0\.28/);
  assert.match(await text('#dependencies'), /installed 0\.115\.2/, 'what the lock file holds is told');
  // Beside the text the page is narrow: an entry is its name and what it means, and what is
  // written stays for whoever rests on it.
  assert.equal(await read<string>(`[...doc.querySelectorAll('.jump.dep-main')].find((el) => el.textContent.includes('httpx'))?.title ?? ''`), `Written ~=0.27.0. Go to line ${lineOf(FILE, '"httpx[http2]')}`);
  assert.ok((await read<number>(`Math.max(...[...doc.querySelectorAll('.jump.dep-main')].map((el) => el.getBoundingClientRect().height))`)) <= 60, 'no dependency takes more than two lines');
  assert.match(await text('.head .meta'), /^Managed with uv\./);
  assert.ok((await count('.legend .legend-item')) >= 3, 'the signs are said once');

  // What needs a look is said at the top and at its entry.
  assert.match(await text('.head .findings-line'), /2 dependencies need a look: acme-sdk, tools\./);
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.dep.has-finding')].map((el) => el.querySelector('.finding > span')?.textContent ?? '')`), ['Behind: 1.3.0 is published.', 'This version does not exist. The newest is v1.5.0.']);

  // The stand-in keeps answers of the program for this very project. They are still what it says.
  const here = [realpathSync(tools.project), tools.project];
  /** Below the folder Windows goes on with its own sign. */
  const slashes = (_: string, value: unknown): unknown => (typeof value === 'string' && value.startsWith(FOLDER) ? value.replaceAll('\\', '/') : value);
  const asWork = (answer: unknown): unknown => JSON.parse(here.reduce((json, folder) => json.split(JSON.stringify(folder).slice(1, -1)).join(FOLDER), JSON.stringify(answer)), slashes);
  const asked = (typed: string): Promise<unknown> => api.controller.call('repo/pyproject', { cwd: tools.project, path, text: typed, roots: [beside] }, false);
  const hint = 'Write the stand-in anew: node scripts/pyproject-standin.mjs';
  assert.deepEqual(asWork(await asked(FILE)), answerOf('full'), hint);
  assert.deepEqual(asWork(await asked(halfTyped(FILE))), answerOf('broken'), hint);
  assert.deepEqual(asWork(await asked('')), answerOf('empty'), hint);
  assert.match(await text('#tools'), /Codevello does not know this tool/);
  assert.match(await text('#rest'), /custom/);
  // What signs in is told to be there, and is not shown.
  const all = await text('.pyproject');
  for (const secret of SECRETS) {
    assert.ok(!all.includes(secret), `${secret} is shown`);
  }
  assert.ok((await count('.src-hidden')) >= 1);
  // The pipeline: what its scripts show, and a guess that is called one.
  assert.ok((await count('.use')) >= 5, await text('#pipeline'));
  assert.equal(await count('.use.guessed'), 1);
  assert.match(await text('.use.guessed'), /A guess/);
  await shot('pyproject-dark', SIZE);
  for (const [short, look] of OTHER_LOOKS) {
    await theme(look);
    await shot(`pyproject-${short}`, SIZE);
  }
  await theme('Default Dark Modern');

  // It follows the text while it is typed, before anything is saved.
  const version = document.lineAt(lineOf(FILE, 'version = "2.4.0"') - 1);
  await editor.edit((change) => change.replace(version.range, 'version = "2.5.0"'));
  assert.equal(document.isDirty, true);
  await until('the version that was typed', async () => /^2\.5\.0/.test(await text('.head .version')));

  // A text that cannot be read: where it breaks, and the last state stays in sight.
  await editor.edit((change) => change.replace(version.range, 'version = '));
  await until('the line that says where the text breaks', async () => (await count('.notice.broken')) === 1);
  assert.match(await text('.notice.broken'), new RegExp(`line ${version.lineNumber + 1}, column`));
  assert.match(await text('.notice.broken'), /as it last read/);
  assert.equal(await text('.head h1 .name > span'), 'storefront');
  await shot('pyproject-broken-dark', SIZE);
  await click('.notice.broken button');
  await until('the cursor at the broken line', () => vscode.window.activeTextEditor?.document === document && vscode.window.activeTextEditor.selection.active.line === version.lineNumber);
  await editor.edit((change) => change.replace(document.lineAt(version.lineNumber).range, 'version = "2.4.0"'));
  await until('the text to read again', async () => (await count('.notice.broken')) === 0 && /^2\.4\.0/.test(await text('.head .version')));

  // An entry leads to its line.
  const httpx = lineOf(FILE, '"httpx[http2]');
  // An entry begins with how firmly its version is held, said to a screen reader.
  await click(await entry('.dep-main', 'Range: httpx'));
  await until('the cursor at the dependency', () => vscode.window.activeTextEditor?.document === document && vscode.window.activeTextEditor.selection.active.line === httpx - 1);
  // And the page shows where the cursor is.
  const ruff = lineOf(FILE, '[tool.ruff]');
  const shown = vscode.window.activeTextEditor;
  assert.ok(shown !== undefined);
  shown.selection = new vscode.Selection(ruff - 1, 0, ruff - 1, 0);
  await until('the mark at the tool the cursor is in', async () => /^Ruff/.test(await text('.jump.at-cursor')));
  assert.equal(await read<string | null>(`doc.querySelector('.jump.at-cursor')?.getAttribute('aria-current') ?? null`), 'location');

  // With the keyboard: Tab reaches an entry, the arrows go on, Enter leads to the line.
  await click(await entry('.name', 'storefront'));
  await until('the cursor at the name', () => vscode.window.activeTextEditor?.selection.active.line === lineOf(FILE, 'name = "storefront"') - 1);
  await vscode.commands.executeCommand('workbench.action.focusSecondEditorGroup');
  await read<boolean>(`(() => { doc.querySelector('.jump.name').focus(); return true; })()`);
  await tools.key('ArrowDown');
  await until('the next entry in focus', async () => (await read<string>(`doc.activeElement?.className ?? ''`)).includes('version'));
  await tools.key('Enter');
  await until('the cursor at the version', () => vscode.window.activeTextEditor?.document === document && vscode.window.activeTextEditor.selection.active.line === version.lineNumber);
  assert.equal(await read<number>(`doc.querySelectorAll('.jump[tabindex="0"]').length`), 1 + (await count('.part')), 'one entry of every part is a stop for Tab');

  // The file is as it was: nothing of all this wrote to it.
  await vscode.commands.executeCommand('workbench.action.files.revert');
  assert.equal(document.getText(), FILE);

  // A version that is behind leads to the workbench, which has the versions to choose from
  // and marks the one that was asked about. Nothing is changed by going there.
  await until('the page of the saved file', async () => /^2\.4\.0/.test(await text('.head .version')) && (await count('.dep.has-finding.warn .finding button')) === 1);
  await entry('.dep-main', 'Pinned: acme-sdk');
  await shot('pyproject-finding-dark', SIZE);
  await click('.dep.has-finding.warn .finding button');
  await until('the workbench', () => api.workbench.isLoaded, 30_000);
  const sdk = 'package|pyproject.toml|acme-sdk|==1.2.0|1';
  await until('the version that was asked about, marked in the workbench', async () => (await tools.readWorkbench<string>(`doc.querySelector('.use.asked')?.dataset.id ?? ''`)) === sdk, 60_000);
  assert.match(await tools.readWorkbench<string>(`doc.querySelector('.use.asked')?.textContent ?? ''`), /acme-sdk/);
  assert.match(await tools.readWorkbench<string>(`doc.querySelector('.use.asked')?.textContent ?? ''`), /1\.3\.0/, 'the newer version is there to choose');
  await shot('pyproject-change-dark', SIZE);
  assert.equal(document.getText(), FILE);
  assert.equal(document.isDirty, false);
  await settings.update('roots', undefined, vscode.ConfigurationTarget.Global);
}
