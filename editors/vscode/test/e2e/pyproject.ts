// The view beside a pyproject.toml in the editor, with the program itself reading a file
// made here: it opens beside the text, follows what is typed before it is saved, keeps the
// last state while the text is broken, and leads from an entry to its line.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import * as vscode from 'vscode';
import type { TestApi } from '../../src/extension';
import { FILE, LOCK, PIPELINE, SECRETS } from '../standin/pyproject';
import type { Tools as Base } from './gitlab';

export interface Tools extends Base {
  readonly until: <T>(what: string, probe: () => T | undefined | false | Promise<T | undefined | false>, patience?: number) => Promise<T>;
  /** The folder of the project the editor has open. */
  readonly project: string;
  /** Presses the pointer on an element of the page. */
  readonly click: (selector: string) => Promise<unknown>;
  /** What an expression yields in the page, with `doc` and `win` naming it. */
  readonly read: <T>(expression: string) => Promise<T>;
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

  const git = (...args: string[]): void => {
    execFileSync('git', ['-c', 'user.name=Robin Example', '-c', 'user.email=robin@example.com', '-c', 'commit.gpgsign=false', ...args], { cwd: tools.project, stdio: 'ignore' });
  };
  const path = join(tools.project, 'pyproject.toml');
  writeFileSync(path, FILE);
  writeFileSync(join(tools.project, '.gitlab-ci.yml'), PIPELINE);
  writeFileSync(join(tools.project, 'uv.lock'), LOCK);
  git('init', '-q', '-b', 'main');
  git('add', '.');
  git('commit', '-q', '-m', 'Start');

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
  assert.match(await text('#dependencies'), /installed: 0\.115\.2/, 'what the lock file holds is told');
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
  await click(await entry('.dep-main', 'httpx'));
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
}
