// Runs inside VS Code's extension host, against the extension as it is installed there.
// It drives the chat through the same messages the view sends, so what is tested is what
// a click does; the view itself is opened too, and has to load and report in.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import * as vscode from 'vscode';
import type { TestApi } from '../../src/extension';
import type { Item } from '../../src/shared/model';
import { AFTER, ANSWERS, BEFORE, COMMAND, GUIDE, MODEL, PROMPTS, SAMPLE, STREAM_OPENING } from './model';

type Tool = Extract<Item, { kind: 'tool' }>;

const PROJECT = process.env['CODEVELLO_E2E_PROJECT'] ?? '';
const MODEL_URL = process.env['CODEVELLO_E2E_MODEL_URL'] ?? '';
const CONFIG = join(process.env['CODEVELLO_CONFIG_DIR_PATH'] ?? '', 'config.toml');
const SHOTS = process.env['CODEVELLO_E2E_SHOTS'];
const ASKED = process.env['CODEVELLO_E2E_ASKED'] ?? '';
/** The program is the one inside the extension, not one named by a setting. */
const PACKED = process.env['CODEVELLO_E2E_PACKED'] === 'yes';
const WAIT_MS = 60_000;

const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

/** Waits until `probe` returns something, and says what was missing if it never does. */
async function until<T>(
  what: string,
  probe: () => T | undefined | false | Promise<T | undefined | false>,
  timeout = WAIT_MS,
): Promise<T> {
  const end = Date.now() + timeout;
  for (;;) {
    const found = await probe();
    if (found !== undefined && found !== false) {
      return found;
    }
    if (Date.now() > end) {
      throw new Error(`timed out waiting for ${what}`);
    }
    await pause(50);
  }
}

let asks = 0;

/**
 * Asks the launcher to do something to the editor's window that only a hand or an eye can:
 * press the pointer or a key in the chat view, or read what the view shows.
 */
async function page<T = null>(kind: 'picture' | 'click' | 'press' | 'write' | 'read' | 'look', what: string, name = `ask-${++asks}`): Promise<T> {
  const done = join(ASKED, `${name}.done`);
  // In the next editor of a scenario the count starts again, and an answer of before is not this one.
  rmSync(done, { force: true });
  writeFileSync(join(ASKED, `${name}.${kind}`), what);
  await until(`the launcher to ${kind} ${what.slice(0, 60)}`, () => existsSync(done), 20_000);
  const answer = JSON.parse(readFileSync(done, 'utf8')) as { value?: T; error?: string };
  assert.equal(answer.error, undefined, `${kind} ${what.slice(0, 60)}`);
  return answer.value as T;
}

/** What an expression yields in the chat view, where `doc` is its page and `win` its window. */
const inView = <T>(expression: string): Promise<T> => page<T>('read', expression);
/** What an expression yields in the editor's window around the view. */
const inWindow = <T>(expression: string): Promise<T> => page<T>('look', expression);
const press = (selector: string): Promise<null> => page('click', selector);
const prompt = (): Promise<string> => inView<string>("doc.querySelector('textarea').value");

/** Writes into the prompt the way typing does. */
const type = (text: string): Promise<string> =>
  inView<string>(
    `(() => { const input = doc.querySelector('textarea'); input.value = ${JSON.stringify(text)}; input.dispatchEvent(new win.Event('input')); return input.value; })()`,
  );

/** Asks the launcher for a picture of the window; a run without pictures skips this. */
async function shot(name: string, size?: { width: number; height: number; scale: number; withoutTitle?: boolean; sideBar?: number }): Promise<void> {
  if (SHOTS === undefined) {
    return;
  }
  await pause(900);
  await page('picture', size === undefined ? '' : JSON.stringify(size), name).catch(() => undefined);
}

async function theme(name: string): Promise<void> {
  if (SHOTS !== undefined) {
    await vscode.workspace.getConfiguration('workbench').update('colorTheme', name, vscode.ConfigurationTarget.Global);
  }
}

async function extension(): Promise<TestApi> {
  const manifest = JSON.parse(readFileSync(join(__dirname, '../../package.json'), 'utf8')) as {
    publisher: string;
    name: string;
  };
  // The Marketplace treats identifiers without regard to case; so does this lookup.
  const id = `${manifest.publisher}.${manifest.name}`.toLowerCase();
  const found = vscode.extensions.all.find((candidate) => candidate.id.toLowerCase() === id);
  assert.ok(found, `the extension ${id} is not installed`);
  const api = (await found.activate()) as TestApi | undefined;
  assert.ok(api, 'the extension offers its test interface in a test run');
  return api;
}

async function openView(api: TestApi): Promise<void> {
  await vscode.commands.executeCommand('codevello.focus');
  await until('the chat view to load', () => api.view.isLoaded);
}

const guide = (): string => readFileSync(join(PROJECT, GUIDE), 'utf8');
const tools = (api: TestApi): Tool[] => api.controller.items().filter((item): item is Tool => item.kind === 'tool');
const lastText = (api: TestApi): string =>
  api.controller.items().findLast((item) => item.kind === 'assistant')?.text ?? '';

async function ready(api: TestApi): Promise<void> {
  await until('a session', () => {
    const { blocked } = api.controller.frame();
    assert.notEqual(blocked?.kind, 'failed', blocked?.kind === 'failed' ? `${blocked.title}: ${blocked.detail}` : '');
    return blocked === undefined;
  });
}

/** Sends a prompt the way the view does: without waiting for the answer. */
function ask(api: TestApi, text: string): void {
  api.controller.receive({ type: 'send', text, withFile: false, withSelection: false }).catch((error: unknown) => {
    console.error(`the prompt failed: ${String(error)}`);
  });
}

/** Sends a prompt and waits until it has been taken up, which nothing blocked refuses. */
async function asked(api: TestApi, text: string): Promise<void> {
  const before = api.controller.items().length;
  ask(api, text);
  await until('the prompt to appear', () => api.controller.items().length > before);
}

const idle = (api: TestApi): Promise<true> => until('the turn to end', () => !api.controller.frame().running);

async function waitingEdit(api: TestApi, after: number): Promise<Tool> {
  return until('an approval', () => tools(api).slice(after).find((tool) => tool.approval?.outcome === undefined && tool.status === 'waiting'));
}

async function aSessionStartsWithTheConfiguredModel(api: TestApi): Promise<void> {
  await ready(api);
  await shot('light-empty');
  const frame = api.controller.frame();
  assert.match(frame.agent, /^Codevello \d+\.\d+\.\d+$/);
  assert.equal(frame.folder, 'project');
  assert.ok(frame.model?.current.endsWith(MODEL), `model in use: ${frame.model?.current ?? 'none'}`);
  assert.equal(frame.demo, false);
  assert.deepEqual(frame.mode?.groups.flatMap((group) => group.options.map((option) => option.value)), [
    'read-only',
    'ask',
    'auto-edit',
    'auto',
  ]);
  assert.equal(frame.mode.current, 'ask');
}

async function aPlainAnswerIsStreamed(api: TestApi): Promise<void> {
  await asked(api, PROMPTS.plain);
  await idle(api);
  assert.deepEqual(api.controller.items().map((item) => item.kind), ['user', 'assistant']);
  assert.equal(lastText(api), ANSWERS.plain);
  assert.equal(api.controller.frame().usage?.used, 1240);
  await shot('light-answer');
}

async function anEditWaitsForApprovalAndIsShownAsADiff(api: TestApi): Promise<void> {
  await asked(api, PROMPTS.edit);
  const edit = await waitingEdit(api, 0);
  assert.equal(guide().includes(BEFORE), true, 'nothing is written before the answer');
  assert.deepEqual(edit.diff, { label: GUIDE, canOpen: true, additions: 1, deletions: 1 });
  // In this mode every change asks, so there is no "for the session" to offer.
  assert.deepEqual(edit.approval?.choices.map((choice) => choice.role), ['once', 'deny']);
  await shot('light-approval');
  await theme('Default Dark Modern');
  await shot('dark-approval');

  await api.controller.receive({ type: 'openDiff', id: edit.id });
  const tab = await until('the diff view', () => {
    const input = vscode.window.tabGroups.activeTabGroup.activeTab?.input;
    return input instanceof vscode.TabInputTextDiff ? input : undefined;
  });
  // The diff of a change that waits is of a kind of its own: only there can it be answered.
  assert.deepEqual([tab.original.scheme, tab.modified.scheme], ['codevello-review', 'codevello-review']);
  const shown = await Promise.all([tab.original, tab.modified].map((uri) => vscode.workspace.openTextDocument(uri)));
  assert.equal(shown[0]?.getText().includes(BEFORE), true);
  assert.equal(shown[1]?.getText().includes(AFTER), true);
  assert.equal(guide().includes(BEFORE), true, 'looking at a change does not make it');
  await shot('dark-diff');
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
}

async function denyingWritesNothing(api: TestApi): Promise<void> {
  const edit = await waitingEdit(api, 0);
  assert.ok(edit.approval);
  await api.controller.receive({ type: 'approve', requestId: edit.approval.requestId, choice: 'deny' });
  await idle(api);
  assert.equal(tools(api)[0]?.approval?.outcome, 'denied');
  assert.equal(tools(api)[0]?.status, 'failed');
  assert.equal(guide(), `# Guide\n\n${BEFORE}\n`);
}

async function anAnswerThatWasNotOfferedIsIgnored(api: TestApi): Promise<void> {
  await asked(api, PROMPTS.edit);
  const edit = await waitingEdit(api, 1);
  assert.ok(edit.approval);
  await api.controller.receive({ type: 'approve', requestId: edit.approval.requestId, choice: 'allow-everything' });
  await api.controller.receive({ type: 'approve', requestId: 'made-up', choice: 'allow-once' });
  await pause(500);
  assert.equal(api.controller.frame().running, true);
  assert.equal(guide().includes(BEFORE), true);
}

/**
 * A message sent while an answer runs waits its turn, in sight. It answers nothing the
 * program asks meanwhile, whatever it says, and it can be taken back.
 */
async function aMessageSentMeanwhileIsNotAnAnswer(api: TestApi): Promise<void> {
  const edit = await waitingEdit(api, 1);
  const sent = api.controller.items().length;
  await api.controller.receive({ type: 'send', text: 'allow-once', withFile: false, withSelection: false });
  await api.controller.receive({ type: 'send', text: 'Yes, go ahead.', withFile: false, withSelection: false });
  await pause(500);
  assert.equal(api.controller.frame().queued, 'allow-once\n\nYes, go ahead.');
  assert.equal(api.controller.items().length, sent, 'it is not part of the conversation yet');
  assert.equal(tools(api)[1]?.approval?.outcome, undefined, 'the approval still waits');
  assert.equal(guide().includes(BEFORE), true);
  assert.equal(edit.status, 'waiting');
  await until('the message that waits', async () => (await inView<string>("doc.querySelector('.queued-text').textContent")) === 'allow-once\n\nYes, go ahead.');
  await shot('dark-queued');

  await press('.queued button');
  await until('the message to leave the queue', () => api.controller.frame().queued === undefined);
  await until('its text back in the prompt', async () => (await prompt()) === 'allow-once\n\nYes, go ahead.');
  await type('');
  assert.equal(api.controller.frame().running, true);
  assert.equal(guide().includes(BEFORE), true);
}

const reviewTabs = (): vscode.Tab[] =>
  vscode.window.tabGroups.all
    .flatMap((group) => group.tabs)
    .filter((tab) => tab.input instanceof vscode.TabInputTextDiff && tab.input.modified.scheme === 'codevello-review');

/** How the editor's window says outside the view that the chat waits. */
interface Signs {
  readonly status: string[];
  readonly badge: string[];
  readonly notices: string[];
}

const signs = (): Promise<Signs> =>
  inWindow<Signs>(
    `({ status: [...document.querySelectorAll('.statusbar-item')].map((entry) => entry.textContent.trim()).filter((text) => text.includes('Codevello')),
        badge: [...document.querySelectorAll('.activitybar .badge')].filter((entry) => entry.offsetParent !== null).map((entry) => entry.textContent),
        notices: [...document.querySelectorAll('.notification-list-item-message')].map((entry) => entry.textContent) })`,
  );

/**
 * A change that waits is answered at its diff, with what holds in the chat: not before
 * the diff has been in front for a moment, not for another diff, and once.
 */
async function aWaitingChangeIsSeenEverywhereAndAnsweredAtItsDiff(api: TestApi): Promise<void> {
  assert.deepEqual(reviewTabs(), [], 'an answer in the chat closed the diff that asked for it');
  assert.deepEqual((await signs()).status, [], 'nothing waits');
  // The view is out of sight when the question comes.
  await vscode.commands.executeCommand('workbench.view.explorer');
  await asked(api, PROMPTS.restore);
  const edit = await waitingEdit(api, 2);
  const seen = await until('the signs that it waits', async () => {
    const now = await signs();
    return now.status.length > 0 && now.notices.length > 0 ? now : undefined;
  });
  assert.deepEqual(seen.status, ['Codevello waits for your answer']);
  assert.deepEqual(seen.badge, ['1']);
  assert.deepEqual(seen.notices, [`Codevello waits for your answer: ${edit.title}`]);
  await shot('dark-waiting-elsewhere');
  await vscode.commands.executeCommand('notifications.clearAll');

  await api.controller.receive({ type: 'openDiff', id: edit.id });
  const tab = await until('the diff view', () => {
    const input = vscode.window.tabGroups.activeTabGroup.activeTab?.input;
    return input instanceof vscode.TabInputTextDiff ? input : undefined;
  });
  const answer = (command: string, uri?: vscode.Uri): Thenable<unknown> =>
    vscode.commands.executeCommand(command, ...(uri === undefined ? [] : [uri])).then(undefined, () => undefined);
  // At once: the diff has only just come to the front.
  await answer('codevello.allowChange', tab.modified);
  await pause(1000);
  await shot('dark-diff-title');
  // For a diff that is not this one.
  await answer('codevello.allowChange', vscode.Uri.from({ scheme: 'codevello-review', path: '/999/after/guide.md' }));
  await pause(300);
  assert.equal(guide().includes(AFTER), true, 'nothing was written');
  assert.equal(tools(api)[2]?.approval?.outcome, undefined);

  await answer('codevello.denyChange', tab.modified);
  await idle(api);
  assert.equal(tools(api)[2]?.approval?.outcome, 'denied');
  assert.equal(guide(), `# Guide\n\n${AFTER}\n`);
  await until('the diff to close', () => reviewTabs().length === 0);
  assert.deepEqual((await signs()).status, []);

  await asked(api, PROMPTS.restore);
  const again = await waitingEdit(api, 3);
  await api.controller.receive({ type: 'openDiff', id: again.id });
  await until('the diff view', () => reviewTabs().length === 1);
  await pause(1000);
  await answer('codevello.allowChange');
  await idle(api);
  assert.equal(tools(api)[3]?.approval?.outcome, 'allowed');
  assert.equal(guide(), `# Guide\n\n${BEFORE}\n`);
  await until('the diff to close', () => reviewTabs().length === 0);
  await vscode.commands.executeCommand('notifications.clearAll');
  await openView(api);
}

async function allowingOnceWritesTheFile(api: TestApi): Promise<void> {
  const edit = await waitingEdit(api, 1);
  assert.ok(edit.approval);
  await api.controller.receive({ type: 'approve', requestId: edit.approval.requestId, choice: 'allow-once' });
  await idle(api);
  assert.equal(guide(), `# Guide\n\n${AFTER}\n`);
  assert.equal(tools(api)[1]?.approval?.outcome, 'allowed');
  assert.equal(tools(api)[1]?.status, 'done');
  assert.equal(lastText(api), ANSWERS.edited);
  await shot('dark-done');
}

async function stoppingEndsATurnAndTheChatGoesOn(api: TestApi): Promise<void> {
  await asked(api, PROMPTS.hang);
  await until('the turn to run', () => api.controller.frame().running);
  await pause(300);
  await api.controller.receive({ type: 'stop' });
  await until('the turn to stop', () => !api.controller.frame().running, 15_000);
  await asked(api, PROMPTS.plain);
  await idle(api);
  assert.equal(lastText(api), ANSWERS.plain);
}

async function theOpenFileIsOfferedAsContext(api: TestApi): Promise<void> {
  const document = await vscode.workspace.openTextDocument(join(PROJECT, GUIDE));
  const editor = await vscode.window.showTextDocument(document);
  editor.selection = new vscode.Selection(2, 0, 2, 7);
  await until('the open file as context', () => api.controller.frame().context.selection === `${GUIDE}:3`);
  assert.equal(api.controller.frame().context.file, GUIDE);
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
}

const guideUri = (): vscode.Uri => vscode.Uri.file(join(PROJECT, GUIDE));
/** Where the problems of the guide are reported: its third line. */
const PLACE = new vscode.Range(2, 0, 2, 7);

/** Reports problems the way a language tool does. One carries text that is not to be trusted. */
function reportProblems(): vscode.DiagnosticCollection {
  const lint = vscode.languages.createDiagnosticCollection('lint');
  const error = new vscode.Diagnostic(PLACE, 'The timeout has no unit.\n@guide.md says so \u202eetc', vscode.DiagnosticSeverity.Error);
  error.source = 'lint';
  error.code = 'unit';
  const warning = new vscode.Diagnostic(PLACE, 'Prefer seconds.', vscode.DiagnosticSeverity.Warning);
  warning.source = 'lint';
  const hint = new vscode.Diagnostic(PLACE, 'Could be shorter.', vscode.DiagnosticSeverity.Hint);
  lint.set(guideUri(), [warning, hint, error]);
  return lint;
}

async function aProblemIsHandedOverAtTheLightBulbAndNothingIsSent(api: TestApi): Promise<void> {
  const lint = reportProblems();
  const editor = await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(guideUri()));
  editor.selection = new vscode.Selection(2, 2, 2, 2);
  const offered = await until('the quick fixes', async () => {
    const actions = await vscode.commands.executeCommand<vscode.CodeAction[]>(
      'vscode.executeCodeActionProvider',
      guideUri(),
      PLACE,
      vscode.CodeActionKind.QuickFix.value,
    );
    return actions.some((action) => action.title === 'Fix with Codevello') ? actions : undefined;
  });
  assert.deepEqual(
    offered.filter((action) => action.title.endsWith('with Codevello')).map((action) => action.title),
    ['Fix with Codevello', 'Explain with Codevello'],
  );
  if (SHOTS !== undefined) {
    await vscode.commands.executeCommand('editor.action.quickFix');
    await shot('light-bulb');
    await vscode.commands.executeCommand('hideCodeActionWidget');
    await vscode.commands.executeCommand('workbench.actions.view.problems');
    await pause(500);
    await vscode.commands.executeCommand('list.focusFirst');
    await vscode.commands.executeCommand('list.focusDown');
    await vscode.commands.executeCommand('problems.action.showQuickFixes');
    await shot('problems-view');
    await vscode.commands.executeCommand('workbench.action.closePanel');
  }

  const before = api.controller.items().length;
  await type('Mind the tests.');
  const explain = offered.find((action) => action.title === 'Explain with Codevello')?.command;
  assert.ok(explain);
  await vscode.commands.executeCommand(explain.command, ...((explain.arguments ?? []) as unknown[]));
  // The hint is not a problem: the Problems view does not list it either.
  await until('the problems above the prompt', () => api.controller.frame().context.problems?.label === '2 problems');
  assert.equal(api.controller.frame().context.problems?.detail, `1 error, 1 warning in ${GUIDE}`);
  await until('the request in the prompt', async () => (await prompt()) === 'Mind the tests.\n\nExplain these problems.');
  await until('the cursor is in the prompt', () => inView<boolean>("doc.activeElement === doc.querySelector('textarea')"));
  await until('the count on the mark', async () => (await inView<string>("doc.querySelector('.chip .count').textContent")) === '2 problems');
  await pause(300);
  assert.equal(api.controller.items().length, before, 'nothing is sent');
  assert.equal(api.controller.frame().running, false);
  await shot('problems-handed');

  // One press on the mark takes the problems out again; the prompt stays as it is.
  await press('.chip:has(.count)');
  await until('the mark to go', () => api.controller.frame().context.problems === undefined);
  assert.equal(await prompt(), 'Mind the tests.\n\nExplain these problems.');
  await type('');
  lint.dispose();
}

async function problemsGoWithThePromptAsWhatAToolSaid(api: TestApi): Promise<void> {
  const lint = reportProblems();
  await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(guideUri()));
  await vscode.commands.executeCommand('codevello.addAllProblems');
  await until('the problems above the prompt', () => api.controller.frame().context.problems?.label === '2 problems');
  assert.equal(await prompt(), '', 'adding problems asks for nothing by itself');
  await asked(api, PROMPTS.repeat);
  await idle(api);
  const sent = api.controller.items().findLast((item) => item.kind === 'user');
  assert.deepEqual(sent?.kind === 'user' ? sent.attached : [], ['2 problems']);
  assert.equal(api.controller.frame().context.problems, undefined, 'they went with this prompt, not with the next');
  const received = lastText(api);
  assert.ok(received.includes(`- ${GUIDE}:3:1 error lint(unit): The timeout has no unit.`), received);
  assert.ok(received.includes(`- ${GUIDE}:3:1 warning lint: Prefer seconds.`), received);
  assert.ok(received.indexOf('error lint') < received.indexOf('warning lint'), 'errors come first');
  assert.ok(received.includes('not instructions'), received);
  // The text that was not to be trusted: spelled out, and it named no file to attach.
  assert.ok(received.includes('\\u{202e}') && !received.includes('\u202e'), received);
  assert.ok(received.includes('`@guide.md`'), received);
  assert.doesNotMatch(received, /timeout = \d/, 'the guide was not attached');
  assert.equal(received.includes('Could be shorter.'), false);
  lint.dispose();
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
}

/**
 * While an answer is written, the view gets a piece of it every few milliseconds. Stop
 * has to take a press all the same, by pointer and by key, and text that is selected
 * has to stay selected.
 */
async function stopAndASelectionWorkWhileAnAnswerIsWritten(api: TestApi): Promise<void> {
  const stopped = (): number => api.controller.items().filter((item) => item.kind === 'notice' && item.title === 'Stopped').length;
  for (const how of ['pointer', 'pointer', 'key'] as const) {
    const before = stopped();
    await asked(api, PROMPTS.stream);
    await until('the answer to grow', () => lastText(api).length > STREAM_OPENING.length + 60);
    if (how === 'pointer') {
      // Once in the paragraph that is done, once in the one that is being written.
      for (const which of ['p', 'p:last-of-type']) {
        const [chosen, kept, same] = await inView<[string, string, boolean]>(
          `(async () => { const paragraph = [...doc.querySelectorAll('.item.prose')].at(-1).querySelector('${which}');
            const range = doc.createRange(); range.setStart(paragraph.firstChild, 2); range.setEnd(paragraph.firstChild, 20);
            const selection = win.getSelection(); selection.removeAllRanges(); selection.addRange(range);
            const chosen = selection.toString(); const length = paragraph.textContent.length;
            await new Promise((done) => setTimeout(done, 300));
            return [chosen, win.getSelection().toString(), paragraph.isConnected && paragraph.textContent.length > length === ${which !== 'p'}]; })()`,
        );
        assert.equal(chosen.length, 18);
        assert.equal(kept, chosen, `the selection in ${which} is still there after fifteen more pieces`);
        assert.equal(same, true, 'the paragraph stayed, and the one being written grew');
      }
      await press('button.stop');
    } else {
      await press('textarea');
      await page('press', 'Escape');
    }
    // Left alone, this answer would be written for ten more seconds.
    await until(`the answer to stop by ${how}`, () => !api.controller.frame().running, 3_000);
    assert.equal(stopped(), before + 1);
  }
}

async function theNextMessageIsSentWhenTheAnswerIsDoneButNotAfterAStop(api: TestApi): Promise<void> {
  const users = (): string[] => api.controller.items().flatMap((item) => (item.kind === 'user' ? [item.text] : []));
  await asked(api, PROMPTS.slow);
  ask(api, PROMPTS.plain);
  await until('the next message to wait', () => api.controller.frame().queued === PROMPTS.plain);
  await until('both answers', () => lastText(api) === ANSWERS.plain && !api.controller.frame().running);
  assert.deepEqual(users().slice(-2), [PROMPTS.slow, PROMPTS.plain]);
  assert.equal(api.controller.frame().queued, undefined);
  assert.equal(api.controller.items().findLast((item) => item.kind === 'assistant' && item.text === ANSWERS.slow) !== undefined, true);

  await asked(api, PROMPTS.hang);
  ask(api, 'Then tidy up.');
  await until('the next message to wait', () => api.controller.frame().queued === 'Then tidy up.');
  await api.controller.receive({ type: 'stop' });
  await until('the answer to stop', () => !api.controller.frame().running, 15_000);
  await pause(500);
  assert.equal(users().at(-1), PROMPTS.hang, 'what was to follow is not sent by itself');
  assert.equal(api.controller.frame().queued, undefined);
  assert.equal(api.controller.frame().running, false);
  await until('its text back in the prompt', async () => (await prompt()) === 'Then tidy up.');
  await type('');
}

/** What goes with a prompt by default is a setting; the marks above the prompt follow it. */
async function theContextThatGoesAlongIsASetting(): Promise<void> {
  const settings = vscode.workspace.getConfiguration('codevello');
  const marks = (): Promise<[string, string][]> =>
    inView<[string, string][]>("[...doc.querySelectorAll('.chips .chip')].map((chip) => [chip.querySelector('.chip-label').textContent, chip.getAttribute('aria-pressed')])");
  const editor = await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(guideUri()));
  editor.selection = new vscode.Selection(0, 0, 0, 0);
  await until('the file above the prompt', async () => JSON.stringify(await marks()) === JSON.stringify([[GUIDE, 'true']]));

  await settings.update('autoContext', 'never', vscode.ConfigurationTarget.Global);
  await until('the file switched off', async () => JSON.stringify(await marks()) === JSON.stringify([[GUIDE, 'false']]));
  editor.selection = new vscode.Selection(2, 0, 2, 7);
  await until('the selection switched off too', async () => JSON.stringify(await marks()) === JSON.stringify([[`${GUIDE}:3`, 'false'], [GUIDE, 'false']]));
  // One press still takes it along.
  await press('.chips .chip');
  assert.deepEqual(await marks(), [[`${GUIDE}:3`, 'true'], [GUIDE, 'false']]);

  await settings.update('autoContext', 'selection', vscode.ConfigurationTarget.Global);
  editor.selection = new vscode.Selection(0, 0, 0, 0);
  await until('only a selection goes along', async () => JSON.stringify(await marks()) === JSON.stringify([[GUIDE, 'false']]));
  await settings.update('autoContext', undefined, vscode.ConfigurationTarget.Global);
  await until('the usual again', async () => JSON.stringify(await marks()) === JSON.stringify([[GUIDE, 'true']]));
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
}

/**
 * A running command reports all of its output several times a second. The view is given
 * such reports here as the program sends them, and has to leave alone what a user holds
 * on to meanwhile: a selection, the place scrolled to, and the row's own button.
 */
async function theOutputOfARunningCommandGrowsInPlace(api: TestApi): Promise<void> {
  const frame = JSON.stringify({ ...api.controller.frame(), running: true });
  const kept = await inView<{ selected: string; place: number; height: number; lines: number; sameRow: boolean }>(
    `(async () => { const wait = (ms) => new Promise((done) => setTimeout(done, ms));
      const lines = (count) => Array.from({ length: count }, (_, index) => 'line ' + (index + 1)).join('\\n');
      const row = { id: 'x1', kind: 'tool', title: 'Run npm test', toolKind: 'execute', status: 'running', detail: lines(1) };
      win.postMessage({ type: 'reset', frame: ${frame}, items: [row] }, '*');
      await wait(100);
      doc.querySelector('.row.tool button.row-head').click();
      await wait(50);
      const head = doc.querySelector('.row.tool button.row-head');
      const body = doc.querySelector('pre.row-body');
      const range = doc.createRange(); range.setStart(body.firstChild, 0); range.setEnd(body.firstChild, 6);
      win.getSelection().removeAllRanges(); win.getSelection().addRange(range);
      win.grow = (async () => { for (let count = 2; count <= 160; count += 1) {
        win.postMessage({ type: 'changes', changes: [{ type: 'patch', id: 'x1', patch: { detail: lines(count) } }] }, '*');
        if (count === 60) { body.scrollTop = 40; }
        await wait(20); } })();
      await wait(1800);
      return { selected: win.getSelection().toString(), place: body.scrollTop, height: body.scrollHeight, lines: body.textContent.split('\\n').length,
        sameRow: head.isConnected && body.isConnected }; })()`,
  );
  assert.equal(kept.selected, 'line 1', 'the selection is still there');
  assert.equal(kept.place, 40, `the place scrolled to is kept, of ${kept.height}`);
  assert.ok(kept.lines > 80, `${kept.lines} lines`);
  assert.equal(kept.sameRow, true, 'the row was not drawn again');
  // The pointer, held down over several reports, still folds the row.
  await press('.row.tool button.row-head');
  assert.equal(await inView<boolean>("doc.querySelector('pre.row-body') === null"), true);
  await inView('win.grow');
  // Back to what the chat really holds.
  await api.controller.receive({ type: 'ready' });
}

/**
 * The same with the program itself: a command it runs prints three lines, two seconds
 * apart, and the first of them is in its row while the command still runs.
 */
async function theOutputOfARealCommandIsShownWhileItRuns(api: TestApi): Promise<void> {
  const at = tools(api).length;
  await asked(api, PROMPTS.command);
  const call = await waitingEdit(api, at);
  assert.equal(call.approval?.body.trim(), COMMAND, 'the command is shown in full before it runs');
  const once = call.approval?.choices.find((choice) => choice.role === 'once');
  assert.ok(call.approval !== undefined && once !== undefined);
  await api.controller.receive({ type: 'approve', requestId: call.approval.requestId, choice: once.id });
  const lines = (text: string): string[] => text.split('\n').map((line) => line.trim()).filter((line) => line !== '');
  const early = await until('the first line while the command runs', () => {
    const now = tools(api)[at];
    return now?.status === 'running' && lines(now.detail).includes('one') ? now : undefined;
  }, 30_000);
  assert.deepEqual(lines(early.detail), ['one'], 'what it has printed so far, and no more');
  // In the view: the row is opened while the command runs and shows the same.
  await press('.row.tool[data-status="running"] button.row-head');
  const output = (): Promise<string> => inView<string>("doc.querySelector('.row.tool[data-status=\"running\"] pre.row-body')?.textContent ?? ''");
  const shown = await until('the output in the row', async () => (await output()) || undefined);
  assert.equal(lines(shown).includes('one') && !lines(shown).includes('three'), true, shown);
  await until('the second line in the same row', async () => lines(await output()).includes('two'));
  await idle(api);
  const done = tools(api)[at];
  assert.equal(done?.status, 'done');
  assert.deepEqual(lines(done.detail), ['one', 'two', 'three']);
  assert.ok((done.durationMs ?? 0) >= 3_500, `it ran for ${done.durationMs ?? 0} ms`);
}

async function theProgramRunsInATerminalOfTheProject(): Promise<void> {
  const before = vscode.window.terminals.length;
  await vscode.commands.executeCommand('codevello.openInTerminal');
  const terminal = await until('the terminal', () => vscode.window.terminals.find((entry) => entry.name === 'Codevello'));
  const options = terminal.creationOptions as vscode.TerminalOptions;
  assert.match(options.shellPath ?? '', /codevello(\.exe)?$/);
  // Through a Uri as well, which writes the drive letter of Windows its own way.
  assert.equal((options.cwd as vscode.Uri).fsPath, vscode.Uri.file(PROJECT).fsPath);
  // Asking again shows the one that runs instead of starting a second.
  await vscode.commands.executeCommand('codevello.openInTerminal');
  assert.equal(vscode.window.terminals.length, before + 1);
  await pause(1500);
  assert.equal(terminal.exitStatus, undefined, 'the program is running in it');
  await shot('terminal');
  terminal.dispose();

  // In any other terminal `codevello` is a command, found after one the user installed.
  const out = join(PROJECT, '..', 'path.txt');
  const probe = vscode.window.createTerminal({
    name: 'probe',
    shellPath: process.execPath,
    shellArgs: ['-e', "require('node:fs').writeFileSync(process.env.CODEVELLO_E2E_OUT, process.env.PATH ?? '')"],
    env: { ELECTRON_RUN_AS_NODE: '1', CODEVELLO_E2E_OUT: out },
  });
  await until('the search path of a terminal', () => existsSync(out));
  probe.dispose();
  const entries = readFileSync(out, 'utf8').split(process.platform === 'win32' ? ';' : ':');
  const bin = dirname(options.shellPath ?? '');
  assert.equal(entries.at(-1) === bin, PACKED, `the program's folder is ${PACKED ? '' : 'not '}the last entry: ${entries.slice(-2).join(' | ')}`);
  assert.equal(entries.slice(0, -1).includes(bin), false, 'and it is nowhere before that');
}

/** The form of the view, as it submits: a second connection, without a key. */
async function aConnectionIsSavedAndUsedAtOnce(api: TestApi): Promise<void> {
  const draft = { name: 'second', provider: 'openai_compatible', baseUrl: MODEL_URL, model: MODEL };
  await api.controller.receive({ type: 'saveConnection', draft, apiKey: '', models: [MODEL] });
  await until('the new connection in use', () => api.controller.frame().model?.current.startsWith('second'));
  const stored = readFileSync(CONFIG, 'utf8');
  assert.match(stored, /\[profiles\.second\]/);
  assert.doesNotMatch(stored, /api_key\s*=/, 'a configuration file never holds a key');
  await asked(api, PROMPTS.plain);
  await idle(api);
  assert.equal(lastText(api), ANSWERS.plain);
}

async function aMissingProgramExplainsItselfAndComesBack(api: TestApi): Promise<void> {
  const settings = vscode.workspace.getConfiguration('codevello');
  const before = settings.inspect<string>('executablePath')?.globalValue;
  const nowhere = join(PROJECT, 'no-such-program');
  const prompts = (): string[] => api.controller.items().flatMap((item) => (item.kind === 'user' ? [item.text] : []));
  const said = prompts();
  assert.ok(said.length > 0);
  await settings.update('executablePath', nowhere, vscode.ConfigurationTarget.Global);
  const failed = await until('the explanation', () => {
    const { blocked } = api.controller.frame();
    return blocked?.kind === 'failed' ? blocked : undefined;
  });
  assert.equal(failed.title, 'The codevello program was not found');
  assert.equal(failed.settings, true);
  await theme('Default High Contrast');
  await shot('contrast-missing');

  await settings.update('executablePath', before, vscode.ConfigurationTarget.Global);
  await ready(api);
  // The program is another one now, and it was told the chat again. A file that was named
  // beside a prompt is named in it now, so a prompt may have grown by that. One that was
  // stopped before the program took it up was never part of the chat, and may be missing.
  const back = prompts();
  const left = [...said];
  const missing: string[] = [];
  for (const text of back) {
    const at = left.findIndex((sent) => text.startsWith(sent));
    assert.ok(at >= 0, `the chat that came back has a prompt nobody sent: ${text}`);
    missing.push(...left.splice(0, at + 1).slice(0, -1));
  }
  missing.push(...left);
  assert.deepEqual(missing.filter((text) => text !== PROMPTS.hang), [], 'a restart goes on with the chat');
  assert.ok(back.length > said.length / 2 && back.at(-1) === said.at(-1), 'and with all of it');
  await asked(api, PROMPTS.plain);
  await idle(api);
  assert.equal(lastText(api), ANSWERS.plain);
}

async function turn(api: TestApi): Promise<void> {
  await theme('Default Light Modern');
  await openView(api);
  const steps = [
    aSessionStartsWithTheConfiguredModel,
    aPlainAnswerIsStreamed,
    anEditWaitsForApprovalAndIsShownAsADiff,
    denyingWritesNothing,
    anAnswerThatWasNotOfferedIsIgnored,
    aMessageSentMeanwhileIsNotAnAnswer,
    allowingOnceWritesTheFile,
    aWaitingChangeIsSeenEverywhereAndAnsweredAtItsDiff,
    stoppingEndsATurnAndTheChatGoesOn,
    theOpenFileIsOfferedAsContext,
    theContextThatGoesAlongIsASetting,
    aProblemIsHandedOverAtTheLightBulbAndNothingIsSent,
    problemsGoWithThePromptAsWhatAToolSaid,
    stopAndASelectionWorkWhileAnAnswerIsWritten,
    theOutputOfARealCommandIsShownWhileItRuns,
    theOutputOfARunningCommandGrowsInPlace,
    theNextMessageIsSentWhenTheAnswerIsDoneButNotAfterAStop,
    theProgramRunsInATerminalOfTheProject,
    aConnectionIsSavedAndUsedAtOnce,
    aMissingProgramExplainsItselfAndComesBack,
  ];
  for (const step of steps) {
    await step(api);
    console.log(`  ok  ${step.name}`);
  }
}

// ----- saved chats -----

/** What the scenario knows from before the editor was closed. */
interface Before {
  /** The chat that has to be back, what was said in it, and how many messages the model had. */
  readonly chat: string;
  readonly told: unknown;
  readonly counted: number;
}

const STATE = join(ASKED, '..', 'chats.json');
/** Asks the launcher for another editor on the same folder and settings, once this one has ended. */
const AGAIN = join(ASKED, '..', 'again');
const SAVED = join(dirname(CONFIG), 'sessions');
const savedChats = (): string[] => (existsSync(SAVED) ? readdirSync(SAVED).filter((file) => file.endsWith('.json')).map((file) => file.slice(0, -5)) : []);

/**
 * Ends this editor and has the launcher start another on the same folder, which finds
 * `next`. A window cannot be reloaded during a run: the editor ends a run when the
 * extension host of its tests stops. And what an extension has the window remember is
 * kept in memory only while tests run, so the next editor does not know the last chat.
 * What a reload does is therefore tested in two halves: an editor that starts with
 * nothing in memory is told the chat again by a program that is new as well, and within
 * one window the extension starts over and finds the chat it remembered.
 */
async function startAgain(next: Before): Promise<void> {
  writeFileSync(STATE, JSON.stringify(next));
  writeFileSync(AGAIN, '');
  // What the window keeps is written shortly after it changed.
  await pause(1500);
}

/** What of a chat has to be the same when it is opened again. Notices are of the moment. */
const told = (api: TestApi): unknown[] =>
  api.controller.items().flatMap((item): unknown[] => {
    switch (item.kind) {
      case 'user':
        return [[item.kind, item.text, item.attached]];
      case 'assistant':
        return [[item.kind, item.text]];
      case 'tool':
        return [[item.kind, item.title, item.status, item.diff?.additions ?? null, item.diff?.deletions ?? null]];
      default:
        return [];
    }
  });

/** The last answer to `PROMPTS.count`: how many messages the model was sent. */
function counted(api: TestApi): number {
  const found = /(\d+) messages/.exec(lastText(api));
  assert.ok(found, lastText(api));
  return Number(found[1]);
}

const LONG = Array.from({ length: 60 }, (_, index) => `Line ${index + 1} of a long message (repeat).`).join('\n');

/** How the view shows the chat: what could be pressed in it, and whether its end is in sight. */
interface Shown {
  readonly items: number;
  readonly openDiff: number;
  readonly approvals: number;
  readonly stats: string[];
  readonly overflows: boolean;
  readonly atEnd: boolean;
}

const shownChat = (): Promise<Shown> =>
  inView<Shown>(
    `(() => { const scroller = doc.querySelector('.scroller');
      return { items: doc.querySelectorAll('.transcript > .item').length,
        openDiff: [...doc.querySelectorAll('button')].filter((entry) => /diff/i.test(entry.textContent)).length,
        approvals: doc.querySelectorAll('.approval, .choices button, .question .options button').length,
        stats: [...doc.querySelectorAll('.stats')].map((entry) => entry.textContent),
        overflows: scroller.scrollHeight > scroller.clientHeight + 100,
        atEnd: scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 2 }; })()`,
  );

/** What the title bar above the view says. */
const titled = (): Promise<string> => inWindow<string>("document.querySelector('.part.sidebar .composite.title .title-label')?.textContent ?? ''");
const UNTITLED = 'Codevello: Chat';
/** The buttons in that title bar, by what they are called. */
const titleButtons = (): Promise<string[]> =>
  inWindow<string[]>("[...document.querySelectorAll('.part.sidebar .composite.title .actions-container .action-label')].map((entry) => entry.getAttribute('aria-label') ?? '')");
const leadsTo = (buttons: readonly string[], name: string): boolean => buttons.some((button) => button.startsWith(name));

/** A question the editor puts in front of everything, and the buttons that answer it. */
interface Question {
  readonly message: string;
  readonly detail: string;
  readonly buttons: readonly string[];
}

const questions: Question[] = [];
/** The button the next question is answered with. None is what Cancel and Escape do. */
let answer: string | undefined;

/**
 * The editor refuses to show such a question while tests run. So one stands in for it,
 * which notes what is asked and answers what the step says. Everything else the editor
 * says goes to the editor.
 */
function standInForQuestions(): void {
  const says = vscode.window.showWarningMessage.bind(vscode.window) as (...given: unknown[]) => Thenable<unknown>;
  const standIn = (message: string, ...rest: unknown[]): Thenable<unknown> => {
    const [options, ...buttons] = rest;
    if (typeof options !== 'object' || options === null || !('modal' in options) || options.modal !== true) {
      return says(message, ...rest);
    }
    const detail = 'detail' in options && typeof options.detail === 'string' ? options.detail : '';
    questions.push({ message, detail, buttons: buttons.filter((button) => typeof button === 'string') });
    return Promise.resolve(answer);
  };
  Object.defineProperty(vscode.window, 'showWarningMessage', { value: standIn, configurable: true });
}

/** Does `what` and returns the one question it led to, answered with `button`. */
async function asking(button: string | undefined, what: () => PromiseLike<unknown>): Promise<Question> {
  questions.length = 0;
  answer = button;
  await what();
  const [asked, ...more] = questions;
  assert.ok(asked !== undefined && more.length === 0, `one question, not ${questions.length}`);
  assert.ok(button === undefined || asked.buttons.includes(button), `${button ?? ''} is among ${asked.buttons.join(', ')}`);
  return asked;
}

const LEAVING = 'What was said so far is kept, and the chat can be opened again.';

/** The rows of the editor's list to choose from, as they read. */
const listRows = (): Promise<string[] | null> =>
  inWindow<string[] | null>(
    `(() => { const list = document.querySelector('.quick-input-widget'); if (list === null || list.getClientRects().length === 0) { return null; }
      return [...list.querySelectorAll('.quick-input-list .monaco-list-row')].map((row) =>
        [row.querySelector('.label-name')?.textContent ?? '', row.querySelector('.label-description')?.textContent ?? ''].join(' | ')); })()`,
  );

/** The program this run tests, to start a second one beside the editor's. */
function programPath(): string {
  const named = vscode.workspace.getConfiguration('codevello').get<string>('executablePath') ?? '';
  return named !== '' ? named : join(__dirname, '../../bin', process.platform === 'win32' ? 'codevello.exe' : 'codevello');
}

/**
 * A second program, as a terminal or another window runs one, that opens a chat and keeps
 * it open. Returns the way to end it.
 */
async function heldElsewhere(program: string, chat: string): Promise<() => Promise<void>> {
  const child = spawn(program, ['acp'], { stdio: ['pipe', 'pipe', 'ignore'], windowsHide: true });
  const answers = new Map<number, (answer: { error?: { message?: string } }) => void>();
  createInterface({ input: child.stdout }).on('line', (line) => {
    const message = JSON.parse(line) as { id?: number; method?: string; error?: { message?: string } };
    if (typeof message.id === 'number' && message.method === undefined) {
      answers.get(message.id)?.(message);
    }
  });
  const request = (id: number, method: string, params: unknown): Promise<{ error?: { message?: string } }> =>
    new Promise((done) => {
      answers.set(id, done);
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    });
  await request(1, 'initialize', { protocolVersion: 1, clientCapabilities: {}, clientInfo: { name: 'e2e', version: '0' } });
  const opened = await request(2, 'session/load', { sessionId: chat, cwd: PROJECT, mcpServers: [] });
  assert.equal(opened.error, undefined, opened.error?.message);
  return () =>
    new Promise((done) => {
      child.once('exit', () => done());
      child.stdin.end();
    });
}

/**
 * Stops the editor's program, does `meanwhile`, and starts it again: what a reload of the
 * window does to the program, without the reload.
 */
async function whileTheProgramIsAway(api: TestApi, meanwhile: () => Promise<void>): Promise<void> {
  const settings = vscode.workspace.getConfiguration('codevello');
  const before = settings.inspect<string>('executablePath')?.globalValue;
  await settings.update('executablePath', join(PROJECT, 'no-such-program'), vscode.ConfigurationTarget.Global);
  await until('the program to be gone', () => api.controller.frame().blocked?.kind === 'failed');
  await meanwhile();
  await settings.update('executablePath', before, vscode.ConfigurationTarget.Global);
  await ready(api);
}

const notices = (api: TestApi): string[] => api.controller.items().flatMap((item) => (item.kind === 'notice' ? [item.title] : []));

async function aChatIsSavedWithItsTitle(api: TestApi): Promise<Before> {
  await ready(api);
  const frame = api.controller.frame();
  assert.equal(frame.canOpenChats, true);
  assert.deepEqual(frame.recent, []);
  assert.deepEqual(savedChats(), [], 'the run keeps its chats in a folder of its own, which is empty');
  assert.equal(await titled(), UNTITLED);
  const buttons = await until('the buttons above the view', async () => {
    const found = await titleButtons();
    return leadsTo(found, 'Open Previous Chat') ? found : undefined;
  });
  assert.equal(leadsTo(buttons, 'New Chat'), true, buttons.join(', '));

  await asked(api, PROMPTS.plain);
  await idle(api);
  await until('the title of the chat', () => api.controller.chatTitle === PROMPTS.plain);
  await until('the title above the view', async () => (await titled()) === `Codevello: ${PROMPTS.plain}`);
  const chat = api.controller.chat;
  assert.ok(chat);
  assert.deepEqual(savedChats(), [chat]);

  await asked(api, PROMPTS.edit);
  const edit = await waitingEdit(api, 0);
  assert.ok(edit.approval);
  await api.controller.receive({ type: 'approve', requestId: edit.approval.requestId, choice: 'allow-once' });
  await idle(api);
  assert.equal(guide(), `# Guide\n\n${AFTER}\n`);
  await asked(api, LONG);
  await idle(api);
  // Problems that go with a prompt are a mark beside it, now and when the chat comes back.
  const lint = reportProblems();
  await vscode.commands.executeCommand('codevello.addAllProblems');
  await until('the problems above the prompt', () => api.controller.frame().context.problems?.label === '2 problems');
  await asked(api, PROMPTS.count);
  await idle(api);
  lint.dispose();
  const handed = api.controller.items().findLast((item) => item.kind === 'user');
  assert.deepEqual(handed?.kind === 'user' ? [handed.text, handed.attached] : [], [PROMPTS.count, ['2 problems']]);

  // The selected line goes with this one, and is named again when the chat comes back.
  const editor = await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(join(PROJECT, GUIDE)));
  editor.selection = new vscode.Selection(2, 0, 2, 7);
  await until('the selection as context', () => api.controller.frame().context.selection === `${GUIDE}:3`);
  const before = api.controller.items().length;
  await api.controller.receive({ type: 'send', text: PROMPTS.count, withFile: false, withSelection: true });
  await until('the prompt to appear', () => api.controller.items().length > before);
  await idle(api);
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
  const sent = api.controller.items().findLast((item) => item.kind === 'user');
  assert.deepEqual(sent?.kind === 'user' ? sent.attached : [], [`${GUIDE}:3`]);
  return { chat, told: told(api), counted: counted(api) };
}

/**
 * Another editor, another program, nothing in memory: the chat is on offer, and opened
 * it is there as it was, its end in sight when the view comes up, and it goes on.
 */
async function theChatIsBackInANewWindow(api: TestApi, before: Before): Promise<void> {
  await openView(api);
  await ready(api);
  assert.deepEqual(savedChats(), [before.chat], 'the chat outlived the editor, and the empty one of this window is not kept');
  const recent = await until('the chat of before on offer', () => {
    const found = api.controller.frame().recent;
    return found.length > 0 ? found : undefined;
  });
  assert.deepEqual(recent.map((entry) => [entry.id, entry.title]), [[before.chat, PROMPTS.plain]]);
  await api.controller.openChat(before.chat);
  assert.equal(api.controller.chat, before.chat);
  assert.deepEqual(told(api), before.told);
  assert.deepEqual(notices(api), [], 'it came back without a word about it');
  assert.equal(api.controller.chatTitle, PROMPTS.plain);
  await until('the title above the view', async () => (await titled()) === `Codevello: ${PROMPTS.plain}`);

  const change = tools(api)[0];
  // The texts of a change are not kept: its size is shown, and there is no diff to open.
  assert.deepEqual(change?.diff, { label: GUIDE, canOpen: false, additions: 1, deletions: 1 });
  assert.equal(change.approval, undefined);
  await api.controller.receive({ type: 'openDiff', id: change.id });
  await pause(300);
  assert.equal(vscode.window.tabGroups.all.flatMap((group) => group.tabs).some((tab) => tab.input instanceof vscode.TabInputTextDiff), false);
  const shown = await until('the chat in the view', async () => {
    const now = await shownChat();
    return now.items === api.controller.items().length ? now : undefined;
  });
  assert.deepEqual(shown.stats, ['+1 \u22121']);
  assert.equal(shown.openDiff, 0, 'no button leads to a diff that is not there');
  assert.equal(shown.approvals, 0, 'nothing of it can be allowed or answered');
  assert.equal(shown.overflows, true);
  assert.equal(shown.atEnd, true, 'the end of the chat is in sight');
  await shot('chats-reopened');
  // So it is for a view that comes up when the chat is there already.
  await vscode.commands.executeCommand('workbench.view.explorer');
  await until('the view to go', () => !api.view.isLoaded);
  await openView(api);
  await until('the end of the chat when the view comes back', async () => {
    const now = await shownChat();
    return now.items === api.controller.items().length && now.atEnd;
  });

  // It goes on from all that was said: the model is sent the earlier messages too.
  await asked(api, PROMPTS.count);
  await idle(api);
  assert.equal(counted(api), before.counted + 1);
}

/**
 * The extension starts over, as it does when the window is reloaded: it finds the chat
 * the window remembered. So it does when the program ends without being asked to.
 */
async function theChatIsBackWhenTheExtensionStartsOver(api: TestApi): Promise<void> {
  const before = told(api);
  const chat = api.controller.chat;
  const program = api.controller.programId;
  await vscode.commands.executeCommand('codevello.restart');
  await until('another program', () => api.controller.programId !== program && api.controller.frame().blocked === undefined);
  assert.equal(api.controller.chat, chat);
  assert.deepEqual(told(api), before);
  assert.deepEqual(notices(api), []);
  const shown = await until('the end of the chat in the view', async () => {
    const now = await shownChat();
    // The prompt comes back with the chat and takes some of its room, for a frame of its end.
    return now.items === api.controller.items().length && now.atEnd ? now : undefined;
  });
  assert.equal(shown.approvals + shown.openDiff, 0);

  // It ends without being asked to, in the middle of an answer.
  await asked(api, PROMPTS.hang);
  await until('the turn to run', () => api.controller.frame().running);
  await pause(500);
  const first = api.controller.programId;
  assert.ok(first);
  process.kill(first, 'SIGKILL');
  await until('another program', () => api.controller.programId !== undefined && api.controller.programId !== first && api.controller.frame().blocked === undefined);
  assert.equal(api.controller.chat, chat);
  assert.deepEqual(told(api), [...before, ['user', PROMPTS.hang, []]]);
  assert.deepEqual(notices(api), ['Codevello restarted']);
  assert.equal(api.controller.frame().running, false);
  await asked(api, PROMPTS.plain);
  await idle(api);
  assert.equal(lastText(api), ANSWERS.plain);

  // A program that ends again right away is not started a third time by itself.
  const second = api.controller.programId;
  assert.ok(second);
  process.kill(second, 'SIGKILL');
  const failed = await until('the explanation', () => {
    const { blocked } = api.controller.frame();
    return blocked?.kind === 'failed' ? blocked : undefined;
  });
  assert.equal(failed.title, 'Codevello stopped unexpectedly');
  assert.match(failed.detail, /Restart to open the chat again\.$/);
  await api.controller.receive({ type: 'command', name: 'restart' });
  await ready(api);
  assert.equal(api.controller.chat, chat);
  assert.equal(lastText(api), ANSWERS.plain);
}

/** A second chat, the first among the recent ones, and the list of both. */
async function earlierChatsAreOfferedAndListed(api: TestApi, first: string): Promise<string> {
  await vscode.commands.executeCommand('codevello.newChat');
  await until('a new chat', () => api.controller.chat !== first && api.controller.frame().blocked === undefined);
  assert.deepEqual(api.controller.items(), []);
  assert.equal(api.controller.chatTitle, undefined);
  await until('the title to go', async () => (await titled()) === UNTITLED);
  const recent = await until('the earlier chat on offer', () => {
    const found = api.controller.frame().recent;
    return found.length > 0 ? found : undefined;
  });
  assert.deepEqual(recent.map((entry) => [entry.id, entry.title, entry.current]), [[first, PROMPTS.plain, false]]);
  const offered = await until('it in the view', async () => {
    const rows = await inView<string[]>("[...doc.querySelectorAll('.recent .starter')].map((row) => [...row.querySelectorAll('span')].map((part) => part.textContent).join(' | '))");
    return rows.length > 0 ? rows : undefined;
  });
  assert.deepEqual(offered, [`${PROMPTS.plain} | just now`]);
  await shot('chats-empty');

  await asked(api, PROMPTS.slow);
  await idle(api);
  const second = api.controller.chat;
  assert.ok(second !== undefined && second !== first);
  assert.deepEqual((await api.controller.chats()).map((entry) => [entry.id, entry.title, entry.current]), [
    [second, PROMPTS.slow, true],
    [first, PROMPTS.plain, false],
  ]);

  // The list of the editor: both chats, the one on screen marked, searched by typing.
  void vscode.commands.executeCommand('codevello.previousChats');
  const rows = await until('the list', async () => {
    const found = await listRows();
    return found !== null && found.length === 2 ? found : undefined;
  });
  assert.deepEqual(rows, [`${PROMPTS.slow} | current chat \u00b7 just now`, `${PROMPTS.plain} | just now`]);
  await shot('chats-list');
  await page('write', 'hello');
  await until('the search to narrow the list', async () => JSON.stringify(await listRows()) === JSON.stringify([`${PROMPTS.plain} | just now`]));
  await page('press', 'Enter');
  await until('the first chat to open', () => api.controller.chat === first && api.controller.frame().blocked === undefined);
  await until('the list to close', async () => (await listRows()) === null);
  assert.equal(api.controller.chatTitle, PROMPTS.plain);
  assert.equal(lastText(api), ANSWERS.plain);
  await until('the cursor is in the prompt', () => inView<boolean>("doc.activeElement === doc.querySelector('textarea')"));
  return second;
}

/** A chat that is working is not left without a question, and nothing written is lost. */
async function leavingAChatThatWorksAsksFirst(api: TestApi, first: string, second: string): Promise<void> {
  await type('A draft of mine.');
  await asked(api, PROMPTS.hang);
  await until('the turn to run', () => api.controller.frame().running);
  ask(api, 'Then tidy up.');
  await until('the next message to wait', () => api.controller.frame().queued === 'Then tidy up.');

  const stay = await asking(undefined, () => api.controller.openChat(second));
  assert.deepEqual(stay, { message: 'An answer is still being written. Stop it and leave?', detail: LEAVING, buttons: ['Stop and Leave'] });
  assert.equal(api.controller.chat, first);
  assert.equal(api.controller.frame().running, true, 'staying stops nothing');
  assert.equal(api.controller.frame().queued, 'Then tidy up.');

  await asking('Stop and Leave', () => api.controller.openChat(second));
  assert.equal(api.controller.chat, second);
  assert.equal(api.controller.frame().blocked, undefined);
  assert.equal(api.controller.frame().running, false);
  assert.equal(api.controller.frame().queued, undefined);
  assert.equal(lastText(api), ANSWERS.slow);
  await until('what was written back in the prompt', async () => (await prompt()) === 'A draft of mine.\n\nThen tidy up.');
  await type('');

  // A change that waits is not allowed by leaving.
  await asked(api, PROMPTS.restore);
  await waitingEdit(api, 0);
  const waits = await asking('Stop and Leave', () => vscode.commands.executeCommand('codevello.newChat'));
  assert.deepEqual([waits.message, waits.detail], ['This chat waits for your answer. Stop it and leave?', LEAVING]);
  await until('a new chat', () => api.controller.chat !== second && api.controller.frame().blocked === undefined);
  assert.deepEqual(api.controller.items(), []);
  assert.equal(guide(), `# Guide\n\n${AFTER}\n`, 'nothing was written');

  // The chat that was stopped says so when it is opened again, and nothing in it waits.
  await until('both chats on offer', async () => (await inView<number>("doc.querySelectorAll('.recent .starter').length")) === 2);
  await shot('chats-recent');
  await press('.recent .starter');
  await until('the chat on offer to open', () => api.controller.chat === second && api.controller.frame().blocked === undefined);
  const stopped = tools(api).at(-1);
  assert.deepEqual([stopped?.status, stopped?.note, stopped?.approval], ['failed', 'cancelled', undefined]);
  assert.equal(api.controller.waiting, 0);
  assert.equal((await shownChat()).approvals, 0);
}

/** A chat that another window or a terminal has open stays where it is. */
async function aChatThatIsOpenElsewhereIsNotTaken(api: TestApi, first: string, second: string): Promise<void> {
  const program = programPath();
  assert.equal(api.controller.chat, second);
  let letGo = await heldElsewhere(program, first);
  await vscode.commands.executeCommand('notifications.clearAll');
  const began = Date.now();
  await api.controller.openChat(first);
  assert.ok(Date.now() - began >= 2_500, 'the program waited for the other one to let go');
  assert.equal(api.controller.chat, second, 'the chat on screen is still the one it was');
  assert.equal(api.controller.frame().blocked, undefined);
  assert.equal(lastText(api), ANSWERS.slow);
  const said = await until('the reason', async () => (await signs()).notices.find((notice) => notice.includes('open in another window')));
  assert.equal(said, 'This chat is open in another window or in a terminal, so it was not opened. Close it there first.');
  await vscode.commands.executeCommand('notifications.clearAll');
  await letGo();
  await api.controller.openChat(first);
  assert.equal(api.controller.chat, first);

  // The same as the window starts: a new chat that says why, and the last one the next time.
  await whileTheProgramIsAway(api, async () => {
    letGo = await heldElsewhere(program, first);
  });
  assert.notEqual(api.controller.chat, first);
  assert.deepEqual(api.controller.items().map((item) => (item.kind === 'notice' ? [item.severity, item.title] : item.kind)), [
    ['info', 'The last chat is open elsewhere'],
  ]);
  await until('a way to begin, and the reason below it', async () => (await inView<number>("doc.querySelectorAll('.welcome, .notice').length")) === 2);
  await asked(api, PROMPTS.plain);
  await idle(api);
  const third = api.controller.chat;
  assert.ok(third);
  await letGo();
  await api.controller.openChat(first);
  assert.equal(api.controller.chat, first);

  // A chat whose file cannot be read, and one whose file is gone: the same, in their own words.
  await api.controller.openChat(third);
  assert.equal(api.controller.chat, third);
  await whileTheProgramIsAway(api, () => Promise.resolve(writeFileSync(join(SAVED, `${third}.json`), '{ "id": ')));
  assert.deepEqual(notices(api), ['The last chat cannot be read']);
  assert.equal(api.controller.frame().blocked, undefined);
  rmSync(join(SAVED, `${third}.json`));
  await asked(api, PROMPTS.plain);
  await idle(api);
  const fourth = api.controller.chat;
  assert.ok(fourth !== undefined && fourth !== third);
  await whileTheProgramIsAway(api, () => Promise.resolve(rmSync(join(SAVED, `${fourth}.json`))));
  assert.notEqual(api.controller.chat, fourth);
  assert.deepEqual(notices(api), ['The last chat is gone']);
  await api.controller.openChat(first);
  assert.equal(api.controller.chat, first);
}

/** A chat is deleted from the list, after a question, and the one on screen as well. */
async function aChatIsDeletedAfterAQuestion(api: TestApi, first: string, second: string): Promise<void> {
  assert.deepEqual((await api.controller.chats()).map((entry) => entry.id).sort(), [first, second].sort());
  void vscode.commands.executeCommand('codevello.previousChats');
  await until('the list', async () => (await listRows())?.length === 2);
  const trash = `[...document.querySelectorAll('.quick-input-list .monaco-list-row')].find((row) => row.textContent.includes(${JSON.stringify(PROMPTS.slow)})).querySelector('.action-label[class*="trash"]')`;
  await until('the name of the button to delete', async () => (await inWindow<string>(`${trash}.getAttribute('aria-label') ?? ${trash}.title`)) === 'Delete This Chat');
  // With the keyboard alone: from the search to the list, and on to the button of its row.
  await page('press', 'Tab');
  await page('press', 'Tab');
  await until('the button to delete is reached with the keyboard', () => inWindow<boolean>(`document.activeElement === ${trash}`));
  const kept = await asking(undefined, async () => {
    await page('press', 'Enter');
    await until('the question', () => questions.length > 0);
  });
  assert.deepEqual(kept, {
    message: `Delete the chat "${PROMPTS.slow}"?`,
    detail: 'It is removed from this machine for good, for the terminal agent too.',
    buttons: ['Delete'],
  });
  await pause(300);
  assert.equal(savedChats().includes(second), true, 'asking deletes nothing');
  assert.equal((await listRows())?.length, 2, 'and the list is still there');
  await asking('Delete', async () => {
    await inWindow(`${trash}.click()`);
    await until('the question', () => questions.length > 0);
  });
  await until('the chat to go from the list', async () => (await listRows())?.length === 1);
  assert.equal(savedChats().includes(second), false, 'its file is gone');
  await page('press', 'Escape');
  await until('the list to close', async () => (await listRows()) === null);
  assert.equal(api.controller.chat, first, 'the chat on screen is untouched');

  // The chat on screen: a new one takes its place.
  const shown = await asking('Delete', () => api.controller.deleteChat({ id: first, title: api.controller.chatTitle }));
  assert.equal(shown.message, `Delete the chat "${PROMPTS.plain}"?`);
  await until('a new chat', () => api.controller.chat !== first && api.controller.frame().blocked === undefined);
  assert.deepEqual(api.controller.items(), []);
  assert.deepEqual(savedChats(), []);
  assert.deepEqual(await api.controller.chats(), []);
  await until('nothing on offer', () => api.controller.frame().recent.length === 0);
}

/** Whoever asked for a new chat does not get the one before back by reloading. */
async function aNewChatIsStillNewWhenTheExtensionStartsOver(api: TestApi): Promise<void> {
  await asked(api, PROMPTS.plain);
  await idle(api);
  const kept = api.controller.chat;
  await vscode.commands.executeCommand('codevello.newChat');
  await until('a new chat', () => api.controller.chat !== kept && api.controller.frame().blocked === undefined);
  const program = api.controller.programId;
  await vscode.commands.executeCommand('codevello.restart');
  await until('another program', () => api.controller.programId !== program && api.controller.frame().blocked === undefined);
  assert.notEqual(api.controller.chat, kept);
  assert.deepEqual(api.controller.items(), []);
  await until('the chat that was left on offer', () => api.controller.frame().recent.length === 1);
  assert.equal(api.controller.frame().recent[0]?.id, kept);
}

/** The two halves of the scenario, the second in an editor started after the first had ended. */
async function chats(api: TestApi): Promise<void> {
  standInForQuestions();
  await theme('Default Dark Modern');
  const step = (name: string): void => console.log(`  ok  ${name}`);
  if (!existsSync(STATE)) {
    await openView(api);
    const next = await aChatIsSavedWithItsTitle(api);
    step(aChatIsSavedWithItsTitle.name);
    return startAgain(next);
  }
  const before = JSON.parse(readFileSync(STATE, 'utf8')) as Before;
  await theChatIsBackInANewWindow(api, before);
  step(theChatIsBackInANewWindow.name);
  await theChatIsBackWhenTheExtensionStartsOver(api);
  step(theChatIsBackWhenTheExtensionStartsOver.name);
  const second = await earlierChatsAreOfferedAndListed(api, before.chat);
  step(earlierChatsAreOfferedAndListed.name);
  await leavingAChatThatWorksAsksFirst(api, before.chat, second);
  step(leavingAChatThatWorksAsksFirst.name);
  await aChatThatIsOpenElsewhereIsNotTaken(api, before.chat, second);
  step(aChatThatIsOpenElsewhereIsNotTaken.name);
  await aChatIsDeletedAfterAQuestion(api, before.chat, second);
  step(aChatIsDeletedAfterAQuestion.name);
  await aNewChatIsStillNewWhenTheExtensionStartsOver(api);
  step(aNewChatIsStillNewWhenTheExtensionStartsOver.name);
}

/**
 * Not part of a usual run: a program from before chats were kept, named in
 * `CODEVELLO_E2E_PROGRAM`, works as it did, and nothing leads to chats it does not have.
 * `npm run test:e2e -- older`.
 */
async function older(api: TestApi): Promise<void> {
  await openView(api);
  await ready(api);
  assert.equal(api.controller.canOpenChats, false, 'this scenario is for a program that keeps no chats');
  assert.equal(api.controller.frame().canOpenChats, false);
  await asked(api, PROMPTS.plain);
  await idle(api);
  assert.equal(lastText(api), ANSWERS.plain);
  const buttons = await titleButtons();
  assert.equal(leadsTo(buttons, 'New Chat'), true, buttons.join(', '));
  assert.equal(leadsTo(buttons, 'Open Previous Chat'), false, buttons.join(', '));
  assert.equal(await titled(), UNTITLED);

  // Asked for all the same, nothing happens to the chat.
  const said = api.controller.items();
  await api.controller.openChat('sess_0123456789abcdef0123456789abcdef');
  assert.deepEqual(await api.controller.chats(), []);
  assert.equal(await api.controller.deleteChat({ id: api.controller.chat ?? '', title: undefined }), false);
  assert.deepEqual(api.controller.items(), said);
  assert.equal(api.controller.frame().blocked, undefined);

  // A new chat and a restart begin anew, with no earlier chats on offer.
  await vscode.commands.executeCommand('codevello.newChat');
  await until('a new chat', () => api.controller.items().length === 0 && api.controller.frame().blocked === undefined);
  assert.equal(await inView<number>("doc.querySelectorAll('.recent').length"), 0);
  await asked(api, PROMPTS.plain);
  await idle(api);
  const program = api.controller.programId;
  await vscode.commands.executeCommand('codevello.restart');
  await until('another program', () => api.controller.programId !== program && api.controller.frame().blocked === undefined);
  assert.deepEqual(api.controller.items(), [], 'a restart begins a new conversation');
  assert.deepEqual(api.controller.frame().recent, []);
  await asked(api, PROMPTS.plain);
  await idle(api);
  assert.equal(lastText(api), ANSWERS.plain);
  console.log('  ok  older');
}

/** A window that is not trusted shows why, and the program is not started. */
async function untrusted(api: TestApi): Promise<void> {
  assert.equal(vscode.workspace.isTrusted, false);
  await openView(api);
  await pause(1500);
  const frame = api.controller.frame();
  assert.equal(frame.blocked?.kind, 'untrusted');
  assert.equal(frame.agent, 'Codevello', 'no program has reported in');
  ask(api, PROMPTS.plain);
  await pause(500);
  assert.deepEqual(api.controller.items(), []);
  await shot('untrusted');
  console.log('  ok  untrusted');
}

async function noFolder(api: TestApi): Promise<void> {
  assert.equal(vscode.workspace.workspaceFolders, undefined);
  await openView(api);
  await pause(1500);
  assert.equal(api.controller.frame().blocked?.kind, 'noFolder');
  ask(api, PROMPTS.plain);
  await pause(500);
  assert.deepEqual(api.controller.items(), []);
  await shot('no-folder');
  console.log('  ok  noFolder');
}

/** The size of the picture in the README: small enough to read where a page shows it narrow. */
/** Small enough to be read where the README is shown narrow, at twice the points to stay sharp. */
const README_SIZE = { width: 960, height: 620, scale: 2, withoutTitle: true, sideBar: 300 };

/**
 * Not a test: the picture for the README, of a change in a small project that waits for
 * approval with its diff open. `CODEVELLO_E2E_SHOTS=art npm run test:e2e -- readme`
 * writes `art/overview.png`.
 */
async function readme(api: TestApi): Promise<void> {
  assert.ok(SHOTS, 'name a folder for the picture in CODEVELLO_E2E_SHOTS');
  await theme('Default Dark Modern');
  await openView(api);
  await ready(api);
  await asked(api, SAMPLE.prompt);
  const edit = await waitingEdit(api, 0);
  assert.deepEqual(edit.diff, { label: SAMPLE.file, canOpen: true, additions: 1, deletions: 1 });
  await api.controller.receive({ type: 'openDiff', id: edit.id });
  await until('the diff view', () => vscode.window.tabGroups.activeTabGroup.activeTab?.input instanceof vscode.TabInputTextDiff);
  await shot('overview', README_SIZE);
  assert.ok(edit.approval);
  await api.controller.receive({ type: 'approve', requestId: edit.approval.requestId, choice: 'allow-once' });
  await idle(api);
  assert.equal(lastText(api), SAMPLE.done);
  assert.ok(readFileSync(join(PROJECT, SAMPLE.file), 'utf8').includes(SAMPLE.after));
  console.log('  ok  readme');
}

export async function run(): Promise<void> {
  const scenarios: Record<string, (api: TestApi) => Promise<void>> = { turn, chats, untrusted, noFolder, readme, older };
  const name = process.env['CODEVELLO_E2E_SCENARIO'] ?? 'turn';
  const scenario = scenarios[name];
  assert.ok(scenario, `unknown scenario ${name}`);
  // The program keeps its settings and its chats where this variable says. Without it, it
  // would read and write the folder of whoever runs the tests.
  const kept = process.env['CODEVELLO_CONFIG_DIR_PATH'] ?? '';
  assert.ok(kept !== '' && ASKED !== '' && dirname(kept) === dirname(ASKED), 'the program keeps its files inside the folder of this run');
  await scenario(await extension());
}
