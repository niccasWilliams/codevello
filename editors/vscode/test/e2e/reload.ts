// What a window that is loaded again brings back. The editor ends a test run when its window
// is loaded again, and keeps what an extension remembers in memory only while one goes on. So
// these steps are not a test run but a small extension beside the one they are about: they
// begin when the window has started, load it again, and go on in what comes after that.

import assert from 'node:assert/strict';
import { existsSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import * as vscode from 'vscode';
import { cursorInPrompt, inView, page, pause, type, until } from './asking';
import { handOver } from './handOver';
import { ANSWERS, PROMPTS } from './model';

const ASKED = process.env['CODEVELLO_E2E_ASKED'] ?? '';
const RESULT = process.env['CODEVELLO_E2E_RESULT'] ?? '';
/** There once the window was loaded again. */
const LOADED = join(dirname(ASKED), 'loaded-again');
const UNSENT = 'And how long does it wait';

const chatTabs = (): vscode.Tab[] =>
  vscode.window.tabGroups.all.flatMap((group) => group.tabs).filter((tab) => tab.input instanceof vscode.TabInputWebview && tab.input.viewType.includes('codevello.chatTab'));
const shown = (): Promise<string> => inView<string>("doc.querySelector('.scroller').textContent");

async function aChatMovesIntoATab(): Promise<void> {
  await vscode.commands.executeCommand('codevello.focus');
  await until('the prompt', () => inView<boolean>("doc.querySelector('.composer')?.hidden === false").catch(() => false));
  await type(PROMPTS.plain);
  await inView("doc.querySelector('textarea').focus()");
  await page('press', 'Enter');
  await until('the answer', async () => (await shown()).includes(ANSWERS.plain.slice(0, 20)));
  await vscode.commands.executeCommand('codevello.chatToTab');
  await until('the tab', () => chatTabs().length === 1);
  // Only one chat page is left to look at then: that of the tab.
  await vscode.commands.executeCommand('workbench.action.closeSidebar');
  await until('the chat in it', async () => (await shown().catch(() => '')).includes(PROMPTS.plain));
  await cursorInPrompt('moving the chat into a tab');
  await type(UNSENT);
  // What is open is written down a moment after the last change.
  await pause(1500);
}

async function theTabIsBackWithItsChat(): Promise<void> {
  const [tab, ...others] = await until('the tab after the reload', () => (chatTabs().length > 0 ? chatTabs() : undefined));
  assert.ok(tab !== undefined && others.length === 0);
  await until('what was said in the chat', async () => (await shown().catch(() => '')).includes(ANSWERS.plain.slice(0, 20)));
  assert.equal(await inView<string>("doc.querySelector('textarea').value"), UNSENT);
  // The chat is in its tab, for the extension as well: there it is shown, and nothing opens a second one.
  await vscode.commands.executeCommand('codevello.focus');
  // The editor takes the focus from the page for a moment to give it back.
  await pause(300);
  await cursorInPrompt('going to the chat in its tab');
  assert.equal(chatTabs().length, 1);
  assert.equal(chatTabs()[0]?.isActive, true);
}

async function steps(): Promise<void> {
  if (!existsSync(LOADED)) {
    await aChatMovesIntoATab();
    console.log(`  ok  ${aChatMovesIntoATab.name}`);
    writeFileSync(LOADED, '');
    await vscode.commands.executeCommand('workbench.action.reloadWindow');
    return;
  }
  await theTabIsBackWithItsChat();
  console.log(`  ok  ${theTabIsBackWithItsChat.name}`);
  handOver(RESULT, 'passed');
  await vscode.commands.executeCommand('workbench.action.quit');
}

export function activate(): void {
  void steps().catch(async (error: unknown) => {
    handOver(RESULT, `failed: ${String(error)}`);
    await vscode.commands.executeCommand('workbench.action.quit');
  });
}
