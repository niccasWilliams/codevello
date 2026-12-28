// Runs inside VS Code's extension host, against the extension as it is installed there.
// It drives the chat through the same messages the view sends, so what is tested is what
// a click does; the view itself is opened too, and has to load and report in.

import assert from 'node:assert/strict';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import * as vscode from 'vscode';
import type { TestApi } from '../../src/extension';
import type { Item } from '../../src/shared/model';
import { AFTER, ANSWERS, BEFORE, GUIDE, MODEL, PROMPTS, SAMPLE, STREAM_OPENING } from './model';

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
async function page<T = null>(kind: 'picture' | 'click' | 'press' | 'read' | 'look', what: string, name = `ask-${++asks}`): Promise<T> {
  const done = join(ASKED, `${name}.done`);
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
async function shot(name: string, size?: { width: number; height: number; scale: number; withoutTitle?: boolean }): Promise<void> {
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
  assert.equal(await inView<string>("doc.querySelector('.queued-text').textContent"), 'allow-once\n\nYes, go ahead.');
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
  assert.equal(await inView<boolean>("doc.activeElement === doc.querySelector('textarea')"), true, 'the cursor is in the prompt');
  assert.equal(await inView<string>("doc.querySelector('.chip .count').textContent"), '2 problems');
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
  assert.deepEqual(api.controller.items(), [], 'a restart begins a new conversation');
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
const README_SIZE = { width: 960, height: 620, scale: 2, withoutTitle: true };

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
  const scenarios: Record<string, (api: TestApi) => Promise<void>> = { turn, untrusted, noFolder, readme };
  const name = process.env['CODEVELLO_E2E_SCENARIO'] ?? 'turn';
  const scenario = scenarios[name];
  assert.ok(scenario, `unknown scenario ${name}`);
  await scenario(await extension());
}
