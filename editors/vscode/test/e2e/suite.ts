// Runs inside VS Code's extension host, against the extension as it is installed there.
// It drives the chat through the same messages the view sends, so what is tested is what
// a click does; the view itself is opened too, and has to load and report in.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import * as vscode from 'vscode';
import type { TestApi } from '../../src/extension';
import type { Item } from '../../src/shared/model';
import { cursorInPrompt, inView, page, pause, type, until } from './asking';
import { elsewhere, type Tools as ElsewhereTools } from './elsewhere';
import { gitlab } from './gitlab';
import { workbench } from './workbench';
import { pyproject } from './pyproject';
import { world } from './world';
import { StandIn, type StandInOptions } from '../standin/workbench';
import { handOver } from './handOver';
import { AFTER, ANSWERS, BEFORE, COMMAND, FOLDER, GUIDE, MODEL, MODELS, NOTES, PROMPTS, QUESTION, ROUTES, SAMPLE, STATUS, STREAM_OPENING, WATCH } from './model';

type Tool = Extract<Item, { kind: 'tool' }>;

const PROJECT = process.env['CODEVELLO_E2E_PROJECT'] ?? '';
const MODEL_URL = process.env['CODEVELLO_E2E_MODEL_URL'] ?? '';
const CONFIG = join(process.env['CODEVELLO_CONFIG_DIR_PATH'] ?? '', 'config.toml');
const SHOTS = process.env['CODEVELLO_E2E_SHOTS'];
const ASKED = process.env['CODEVELLO_E2E_ASKED'] ?? '';
/** The program is the one inside the extension, not one named by a setting. */
const PACKED = process.env['CODEVELLO_E2E_PACKED'] === 'yes';
/** The Node.js that runs the launcher, for a small program of the run's own. */
const NODE = process.env['CODEVELLO_E2E_NODE'] ?? 'node';

/** What an expression yields in the editor's window around the view. */
const inWindow = <T>(expression: string): Promise<T> => page<T>('look', expression);
const press = (selector: string): Promise<null> => page('click', selector);
/** The same in the settings, which are a page of their own in a tab. */
const inSettings = <T>(expression: string): Promise<T> => page<T>('readSettings', expression);
const prompt = (): Promise<string> => inView<string>("doc.querySelector('textarea').value");

/** Asks the launcher for a picture of the window; a run without pictures skips this. */
async function shot(name: string, size?: { width: number; height: number; scale: number; withoutTitle?: boolean; sideBar?: number; say?: string }): Promise<void> {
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
  assert.equal(frame.folder, FOLDER);
  assert.ok(frame.model?.current.endsWith(MODEL), `model in use: ${frame.model?.current ?? 'none'}`);
  assert.equal(frame.demo, false);
  assert.deepEqual(frame.mode?.groups.flatMap((group) => group.options.map((option) => option.value)), [
    'read-only',
    'ask',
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

/** The lines of a change as the view draws them: each with its sign and its number, and what is set off in them. */
interface ShownLines {
  readonly lines: string[];
  readonly marks: string[];
  /** A line too long for the view moves in its block: the chat itself is no wider than its room. */
  readonly pageIsWider: boolean;
}

const shownLines = (within: string): Promise<ShownLines | null> =>
  inView<ShownLines | null>(
    `(() => { const block = doc.querySelector(${JSON.stringify(`${within} .diff`)}); const scroller = doc.querySelector('.scroller'); return block === null ? null : {
      lines: [...block.querySelectorAll('.diff-row')].map((row) => row.querySelector('.diff-sign > span').textContent + row.querySelector('.diff-no').textContent + ' ' + row.querySelector('.diff-code').textContent),
      marks: [...block.querySelectorAll('.diff-mark')].map((mark) => mark.textContent),
      pageIsWider: scroller.scrollWidth > scroller.clientWidth }; })()`,
  );

/** Back to where the chat goes on, after a step further up was looked at. */
const toTheEnd = (): Promise<boolean> => inView<boolean>("(() => { const room = doc.querySelector('.scroller'); room.scrollTop = room.scrollHeight; return true; })()");

/** The change of the guide, as its lines read in the chat. */
const GUIDE_LINES: ShownLines = { lines: ['1 # Guide', '2 ', `\u22123 ${BEFORE}`, `+3 ${AFTER}`], marks: ['30', '60'], pageIsWider: false };

async function anEditWaitsForApprovalAndIsShownAsADiff(api: TestApi): Promise<void> {
  await asked(api, PROMPTS.edit);
  const edit = await waitingEdit(api, 0);
  assert.equal(guide().includes(BEFORE), true, 'nothing is written before the answer');
  assert.deepEqual(edit.diff, { label: GUIDE, canOpen: true, additions: 1, deletions: 1 });
  // In this mode every change asks, so there is no "for the session" to offer.
  assert.deepEqual(edit.approval?.choices.map((choice) => choice.role), ['once', 'deny']);
  // The change is in sight where it is asked for, and so are its answers below it.
  const lines = await until('the lines of the change in its approval', async () => (await shownLines('.item.approval')) ?? undefined);
  assert.deepEqual(lines, GUIDE_LINES);
  const answers = await inView<{ below: boolean; inSight: boolean }>(
    "(() => { const card = doc.querySelector('.item.approval'); const [lines, choices, room] = [card.querySelector('.diff'), card.querySelector('.choices'), doc.querySelector('.scroller')].map((part) => part.getBoundingClientRect()); return { below: choices.top >= lines.bottom, inSight: choices.bottom <= room.bottom && lines.top >= room.top }; })()",
  );
  assert.deepEqual(answers, { below: true, inSight: true });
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
 * A message sent while an answer runs waits in sight until the turn reads it. It answers
 * nothing the program asks meanwhile, whatever it says, and it can be taken back.
 */
async function aMessageSentMeanwhileIsNotAnAnswer(api: TestApi): Promise<void> {
  const edit = await waitingEdit(api, 1);
  const sent = api.controller.items().length;
  await api.controller.receive({ type: 'send', text: 'allow-once', withFile: false, withSelection: false });
  await api.controller.receive({ type: 'send', text: 'Yes, go ahead.', withFile: false, withSelection: false });
  const waiting = (): string[] => (api.controller.frame().waiting ?? []).map((message) => message.text);
  await until('both to wait', () => JSON.stringify(waiting()) === JSON.stringify(['allow-once', 'Yes, go ahead.']));
  await pause(500);
  assert.equal(api.controller.items().length, sent, 'it is not part of the conversation yet');
  assert.equal(tools(api)[1]?.approval?.outcome, undefined, 'the approval still waits');
  assert.equal(guide().includes(BEFORE), true);
  assert.equal(edit.status, 'waiting');
  const rows = (): Promise<string[]> => inView<string[]>("[...doc.querySelectorAll('.queued-text')].map((row) => row.textContent)");
  await until('the messages that wait', async () => JSON.stringify(await rows()) === JSON.stringify(['allow-once', 'Yes, go ahead.']));
  await shot('dark-queued');

  await press('.queued-row button');
  await until('the first to be taken back', () => JSON.stringify(waiting()) === JSON.stringify(['Yes, go ahead.']));
  await until('one message left above the prompt', async () => (await rows()).length === 1);
  await press('.queued-row button');
  await until('nothing to wait', () => waiting().length === 0);
  await until('their texts back in the prompt', async () => (await prompt()) === 'allow-once\n\nYes, go ahead.');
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
  await until('the diff that asked to close with the answer in the chat', () => reviewTabs().length === 0);
  await until('nothing to wait', async () => (await signs()).status.length === 0);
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

  // By now it has been in front for a moment. How long that takes is the machine's affair:
  // it is asked until the answer counts.
  await until('the answer at the diff to count', async () => {
    await answer('codevello.denyChange', tab.modified);
    return tools(api)[2]?.approval?.outcome === 'denied';
  });
  await idle(api);
  assert.equal(guide(), `# Guide\n\n${AFTER}\n`);
  await until('the diff to close', () => reviewTabs().length === 0);
  await until('the sign that something waits to go', async () => (await signs()).status.length === 0);

  await asked(api, PROMPTS.restore);
  const again = await waitingEdit(api, 3);
  await api.controller.receive({ type: 'openDiff', id: again.id });
  await until('the diff view', () => reviewTabs().length === 1);
  await until('the answer at the diff to count', async () => {
    await answer('codevello.allowChange');
    return tools(api)[3]?.approval?.outcome === 'allowed';
  });
  await idle(api);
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
  // The step opens to the lines it changed, and closes again.
  const head = '.row.tool[data-status="done"] > .row-line > button.row-head';
  assert.equal(await shownLines('.row.tool[data-status="done"]'), null, 'closed, a step shows one line');
  await press(head);
  const lines = await until('the lines of the change in its step', async () => (await shownLines('.row.tool[data-status="done"]')) ?? undefined);
  assert.deepEqual(lines, GUIDE_LINES);
  await shot('dark-done-lines');
  await press(head);
  await until('the step to close', async () => (await shownLines('.row.tool[data-status="done"]')) === null);
  await toTheEnd();
}

/** The lists above the prompt, as they read: each entry with what stands beside its name. */
const menuRows = (): Promise<string[] | null> =>
  inView<string[] | null>(
    "(() => { const menu = doc.querySelector('.menu'); return menu === null ? null : [...menu.querySelectorAll('[role=\"option\"]')].map((row) => [row.querySelector('.menu-name')?.textContent ?? '', row.querySelector('.menu-meta')?.textContent ?? '', row.getAttribute('aria-selected')].join(' | ')); })()",
  );

/**
 * The changes of an answer stand below it as one line, and open together in one view of
 * the editor, file below file. A single one opens alone. Looking changes nothing.
 */
async function theChangesOfAnAnswerOpenInOneView(api: TestApi): Promise<void> {
  const changes = api.controller.items().findLast((item) => item.kind === 'changes');
  assert.deepEqual(changes?.kind === 'changes' ? changes.files.map((file) => [file.label, file.additions, file.deletions, file.canOpen]) : [], [[GUIDE, 1, 1, true]]);
  const shown = await until('the line below the answer', async () => {
    const line = await inView<{ sum: string; stats: string; buttons: string[] } | null>(
      "(() => { const line = [...doc.querySelectorAll('.item.changes')].at(-1); return line === undefined ? null : { sum: line.querySelector('.changes-sum strong').textContent, stats: line.querySelector('.stats').getAttribute('aria-label'), buttons: [...line.querySelectorAll('button')].map((entry) => entry.textContent) }; })()",
    );
    return line ?? undefined;
  });
  assert.equal(shown.sum, '1 file changed');
  assert.equal(shown.stats, '1 line added, 1 removed');
  assert.deepEqual(shown.buttons.slice(0, 2), ['Undo', 'View Changes']);

  await press('.item.changes:last-of-type [data-focus="view"]');
  // The editor counts the files itself, behind the title it was given.
  await until('all changes in one view', () => vscode.window.tabGroups.activeTabGroup.activeTab?.label === 'Changes of this answer (1 file)');
  assert.equal(guide(), `# Guide\n\n${AFTER}\n`, 'looking at the changes changes nothing');
  await shot('dark-view-changes');
  // The editor fills such a view in after it opened it; closed before that, it complains.
  await until('the changed file in that view', () => vscode.window.visibleTextEditors.some((editor) => editor.document.uri.scheme === 'codevello-diff' && editor.document.getText().includes(AFTER)));
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');

  await press('.item.changes:last-of-type button.changed');
  const one = await until('the diff of the one file', () => {
    const input = vscode.window.tabGroups.activeTabGroup.activeTab?.input;
    return input instanceof vscode.TabInputTextDiff ? input : undefined;
  });
  // A change that was made is only looked at: its diff is not the kind that can be answered.
  assert.notEqual(one.modified.scheme, 'codevello-review');
  // Closed only once the editor shows it: closed while it still opens, the editor complains.
  const after = await until('its new side in the editor', () => vscode.window.visibleTextEditors.find((editor) => editor.document.uri.toString() === one.modified.toString()));
  assert.equal(after.document.getText().includes(AFTER), true);
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
}

/**
 * The mode that runs changes and commands without asking is never one press away: by
 * pointer, by keyboard and asked for from outside the view, the warning of the program is
 * shown first and has to be agreed to. Afterwards the view says for as long as it holds
 * that it is on, and one press ends it without a question.
 */
async function theModeAutoAsksBeforeItIsSwitchedOn(api: TestApi): Promise<void> {
  standInForQuestions();
  const mode = (): string | undefined => api.controller.frame().mode?.current;
  const auto = api.controller.frame().mode?.groups.flatMap((group) => group.options).find((option) => option.value === 'auto');
  assert.ok(auto?.warning !== undefined && auto.warning !== '', 'the program warns about this mode');
  assert.equal(mode(), 'ask');
  const asksFirst = async (how: string, what: () => PromiseLike<unknown>): Promise<Question> => {
    const asked = await asking(undefined, async () => {
      await what();
      await until(`the question, asked ${how}`, () => questions.length > 0);
    });
    await pause(300);
    assert.equal(mode(), 'ask', `declined ${how}, the mode stays`);
    assert.equal(asked.detail, auto.warning, 'the warning is the program\'s, word for word');
    return asked;
  };

  // By pointer: the list names every mode with what it means, and the last one is auto.
  await press('[data-picker="mode"]');
  const rows = await until('the list of modes', async () => (await menuRows()) ?? undefined);
  assert.equal(rows.length, 3);
  assert.equal(rows.filter((row) => row.endsWith('| true')).length, 1, 'the mode in use is marked');
  await shot('dark-modes');
  const question = await asksFirst('by pointer', () => press('.menu [role="option"]:last-of-type'));
  assert.match(question.message, /^Turn on the mode ".+" for this chat\?$/);
  assert.equal(question.buttons.length, 1);
  await until('the list to close', async () => (await menuRows()) === null);

  // By keyboard: the list opens under the focus, End goes to the last entry, Enter takes it.
  await inView("doc.querySelector('[data-picker=\"mode\"]').focus()");
  await page('press', 'Enter');
  await until('the list of modes', async () => (await menuRows()) ?? undefined);
  await asksFirst('by keyboard', async () => {
    await page('press', 'End');
    await page('press', 'Enter');
  });
  await page('press', 'Escape');
  await until('the list to close', async () => (await menuRows()) === null);

  // Asked for without the list, as a command or another part of the editor would.
  await asksFirst('from outside the view', () => api.controller.receive({ type: 'setMode', value: 'auto' }));
  await asksFirst('through the controller', () => api.controller.choose('mode', 'auto'));

  // Agreed to, it is on, and the view says so above the prompt for as long as it is.
  const agree = question.buttons[0];
  await asking(agree, async () => {
    await press('[data-picker="mode"]');
    await until('the list of modes', async () => (await menuRows()) ?? undefined);
    await press('.menu [role="option"]:last-of-type');
    await until('the mode to change', () => mode() === 'auto');
  });
  const strip = await until('the note above the prompt', async () => (await inView<string | null>("doc.querySelector('[data-strip=\"mode\"] strong')?.textContent ?? null")) ?? undefined);
  assert.match(strip, / mode is on$/);
  await shot('dark-auto-on');

  // Leaving it needs no question.
  questions.length = 0;
  await press('[data-strip="mode"] button');
  await until('the mode to go back', () => mode() === 'ask');
  assert.deepEqual(questions, []);
  await until('the note above the prompt to go', () => inView<boolean>("doc.querySelector('[data-strip=\"mode\"]') === null"));
}

/** The model is chosen from a list that can be searched and names what each one holds. */
async function theModelIsChosenFromAListThatCanBeSearched(api: TestApi): Promise<void> {
  await press('[data-picker="model"]');
  const rows = await until('the list of models', async () => (await menuRows()) ?? undefined);
  // Every model the endpoint lists, each with the size of its context window, the one in use marked.
  // The one in use comes first, the others by name. The demo is not among them: a model is set up.
  const others = MODELS.filter((model) => model !== MODEL).sort();
  assert.deepEqual(rows, [`${MODEL} | 128k | true`, ...others.map((model) => `${model} | 128k | false`)]);
  await shot('dark-models');
  // A list this long is searched by typing; the cursor is in its field already.
  await page('write', 'chat');
  await until('the search to narrow the list', async () => JSON.stringify(await menuRows()) === JSON.stringify(['chat-large | 128k | false', 'chat-small | 128k | false']));
  await page('write', '-no-such');
  await until('the search to find nothing', async () => (await inView<string>("doc.querySelector('.menu').textContent")).includes('Nothing matches.'));
  await page('press', 'Escape');
  await until('the list to close', async () => (await menuRows()) === null);
  assert.ok(api.controller.frame().model?.current.endsWith(MODEL), 'looking chooses nothing');
}

/**
 * The mark beside the prompt says how full the context is. Pressed, it shows what takes
 * the room, as the program counts it, and the way to make room.
 */
async function theContextIndicatorShowsWhatTakesTheRoom(api: TestApi): Promise<void> {
  const usage = api.controller.frame().usage;
  assert.ok(usage !== undefined && usage.used > 0);
  await press('button.usage');
  const shown = await until('what takes the room', async () => {
    const found = await inView<{ amount: string; parts: string[]; actions: string[] } | null>(
      "(() => { const box = doc.querySelector('.context'); if (box === null || box.querySelector('.context-parts') === null) { return null; } return { amount: box.querySelector('.context-amount').textContent, parts: [...box.querySelectorAll('.context-label')].map((entry) => entry.textContent), actions: [...box.querySelectorAll('button')].map((entry) => entry.textContent) }; })()",
    );
    return found ?? undefined;
  });
  assert.match(shown.amount, /of 128k tokens/, 'the window is the one the endpoint names');
  assert.ok(shown.parts.length >= 3, shown.parts.join(', '));
  assert.deepEqual(shown.actions, ['Save', 'Compact conversation']);
  await shot('dark-context');
  // The length is set where it is shown, and given back to what the endpoint says of it.
  const amount = (): Promise<string> => inView<string>("doc.querySelector('.context-amount')?.textContent ?? ''");
  await inView<boolean>("(() => { const input = doc.querySelector('.window-field input'); input.value = '64000'; input.dispatchEvent(new win.Event('input')); return true; })()");
  await press('.window-field button.quiet');
  await until('the length that was set', async () => /of 64k tokens/.test(await amount()), 15_000);
  await shot('dark-context-set');
  await press('.window-field button.link');
  await until('the length of the endpoint again', async () => /of 128k tokens/.test(await amount()), 15_000);
  await page('press', 'Escape');
  await until('it to close', () => inView<boolean>("doc.querySelector('.context') === null"));
  await until('the focus to be back where it was', () => inView<boolean>("doc.activeElement === doc.querySelector('button.usage')"));
}

/**
 * Two answers hold for more than one step: this exact command, and commands that begin
 * like it. Each asks twice, and for itself. A press on the one after a press on the other
 * allows nothing.
 */
async function eachLastingAnswerAsksTwiceForItself(api: TestApi): Promise<void> {
  const at = tools(api).length;
  await asked(api, PROMPTS.status);
  const call = await waitingEdit(api, at);
  assert.equal(call.approval?.body.trim(), STATUS);
  const lasting = call.approval?.choices.filter((choice) => choice.role === 'session').map((choice) => choice.id) ?? [];
  assert.deepEqual(lasting, ['allow-session', 'allow-alike']);
  const armed = (): Promise<string[]> => inView<string[]>("[...doc.querySelectorAll('.item.approval .choices.later button.armed')].map((entry) => entry.dataset.choice)");
  const waits = (): boolean => tools(api)[at]?.approval?.outcome === undefined && tools(api)[at]?.status === 'waiting';
  // The buttons act only once they were in sight for a moment.
  await until('the buttons to act', () => inView<boolean>("doc.querySelector('.item.approval [data-choice=\"allow-session\"]')?.disabled === false"));
  await shot('dark-approval-command');

  await press('.item.approval [data-choice="allow-session"]');
  await until('the first to ask again', async () => JSON.stringify(await armed()) === JSON.stringify(['allow-session']));
  await press('.item.approval [data-choice="allow-alike"]');
  await until('the second to ask again, too', async () => (await armed()).includes('allow-alike'));
  await pause(400);
  assert.equal(waits(), true, 'one press on each allowed nothing');
  assert.equal(api.controller.frame().running, true);

  // The second press on the same one is the answer.
  await press('.item.approval [data-choice="allow-alike"]');
  await until('the answer', () => tools(api)[at]?.approval?.outcome === 'allowed-session');
  await idle(api);
  assert.equal(lastText(api), ANSWERS.status);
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
    // The page is a moment behind: until then the answer before this one is the last it shows.
    await until('the page to write it', () => inView<boolean>(`doc.querySelector('button.stop') !== null && ([...doc.querySelectorAll('.item.answer .prose')].at(-1)?.closest('.item').matches(':has(~ .item.notice)') === false)`));
    if (how === 'pointer') {
      // Once in the paragraph that is done, once in the one that is being written.
      for (const which of ['p', 'p:last-of-type']) {
        const [chosen, kept, same] = await inView<[string, string, boolean]>(
          `(async () => { const paragraph = [...doc.querySelectorAll('.item.answer .prose')].at(-1).querySelector('${which}');
            // Whoever selects by hand presses first, which takes the cursor out of the prompt for good.
            win.dispatchEvent(new win.PointerEvent('pointerdown')); doc.activeElement?.blur();
            const range = doc.createRange(); range.setStart(paragraph.firstChild, 2); range.setEnd(paragraph.firstChild, 20);
            const selection = win.getSelection(); selection.removeAllRanges(); selection.addRange(range);
            const chosen = selection.toString(); const length = paragraph.textContent.length;
            // The one being written is waited for until it has grown, however slowly; the one that is done gets a moment to stay as it is.
            const grown = () => paragraph.textContent.length > length + 40;
            for (let tries = 0; tries < ${which === 'p' ? 6 : 200} && !grown(); tries += 1) { await new Promise((done) => setTimeout(done, 50)); }
            return [chosen, win.getSelection().toString(), paragraph.isConnected && grown() === ${which !== 'p'}]; })()`,
        );
        assert.equal(chosen.length, 18);
        assert.equal(kept, chosen, `the selection in ${which} is still there after more pieces arrived`);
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

/**
 * A message sent while a turn runs waits in sight. The turn reads it before its next step;
 * where no step follows it begins the next turn; taken back or after a stop it is in the
 * prompt again, beside what was written there meanwhile.
 */
async function aMessageSentDuringATurnIsReadByItOrBeginsTheNext(api: TestApi): Promise<void> {
  const users = (): string[] => api.controller.items().flatMap((item) => (item.kind === 'user' ? [item.text] : []));
  const waiting = (): string[] => (api.controller.frame().waiting ?? []).map((message) => message.text);
  assert.equal(api.controller.frame().canAdd, true, 'this program takes messages while a turn runs');

  // No step follows: the message begins the next turn, and nothing is said twice. It is sent
  // once the model is asked; before that the turn would read it with its first request.
  await asked(api, PROMPTS.slow);
  await pause(400);
  ask(api, PROMPTS.plain);
  await until('the message to wait', () => waiting().includes(PROMPTS.plain));
  await until('both answers', () => lastText(api) === ANSWERS.plain && !api.controller.frame().running);
  assert.deepEqual(users().slice(-2), [PROMPTS.slow, PROMPTS.plain]);
  assert.deepEqual(waiting(), []);
  assert.equal(api.controller.items().findLast((item) => item.kind === 'assistant' && item.text === ANSWERS.slow) !== undefined, true);

  // A step follows: the turn reads the message before it, at that place in the conversation.
  const at = tools(api).length;
  const added = 'And tell me what the guide says.';
  await asked(api, PROMPTS.command);
  const call = await waitingEdit(api, at);
  const once = call.approval?.choices.find((choice) => choice.role === 'once');
  assert.ok(call.approval !== undefined && once !== undefined);
  await api.controller.receive({ type: 'approve', requestId: call.approval.requestId, choice: once.id });
  await until('the command to run', () => tools(api)[at]?.status === 'running', 30_000);
  assert.equal(await inView<string>("doc.querySelector('.enter-hint').textContent"), 'Enter adds this to the running work');
  await type(added);
  await press('button.send.add');
  await until('the message to wait', () => waiting().includes(added));
  await until('it above the prompt', async () => (await inView<number>("doc.querySelectorAll('.queued-row').length")) === 1);
  assert.equal(await prompt(), '', 'sent, it is no longer in the prompt');
  await shot('dark-waiting');
  await until('the turn to read it', () => users().at(-1) === added, 30_000);
  assert.deepEqual(waiting(), []);
  await idle(api);
  const read = api.controller.items().findLast((item) => item.kind === 'user');
  assert.ok(read?.kind === 'user' && read.between === true, 'it began no turn of its own');
  assert.equal(tools(api)[at]?.status, 'done');
  assert.equal(lastText(api), ANSWERS.plain, 'the model answered what was added');

  // Taken back in the view, it is in the prompt again and the turn goes on.
  await asked(api, PROMPTS.hang);
  // As above: sent before the model is asked, it would be read with the first request.
  await pause(400);
  await type('Then tidy up.');
  await press('button.send.add');
  await until('the message to wait', () => waiting().includes('Then tidy up.'));
  await until('it above the prompt', async () => (await inView<number>("doc.querySelectorAll('.queued-row').length")) === 1);
  await press('.queued-row button');
  await until('its text back in the prompt', async () => (await prompt()) === 'Then tidy up.');
  await until('nothing to wait', () => waiting().length === 0);
  assert.equal(api.controller.frame().running, true);

  // After a stop, what waited comes back beside what was written meanwhile, and is not sent.
  await type('');
  ask(api, 'Then tidy up.');
  await until('the message to wait', () => waiting().includes('Then tidy up.'));
  await type('Something else');
  await api.controller.receive({ type: 'stop' });
  await until('the answer to stop', () => !api.controller.frame().running, 15_000);
  await pause(500);
  assert.equal(users().at(-1), PROMPTS.hang, 'what waited is not sent by itself');
  assert.deepEqual(waiting(), []);
  await until('both texts in the prompt', async () => {
    const written = await prompt();
    return written.includes('Something else') && written.includes('Then tidy up.');
  });
  await type('');
}

/**
 * A command the model leaves running is listed above the prompt after the turn: what runs,
 * what it printed, all of it on demand, and one press stops it.
 */
async function aCommandInTheBackgroundIsListedAndStoppedFromTheChat(api: TestApi): Promise<void> {
  const commands = (): NonNullable<ReturnType<TestApi['controller']['frame']>['background']> => api.controller.frame().background ?? [];
  const at = tools(api).length;
  await asked(api, PROMPTS.background);
  const call = await waitingEdit(api, at);
  const once = call.approval?.choices.find((choice) => choice.role === 'once');
  assert.ok(call.approval !== undefined && once !== undefined);
  assert.equal(call.approval.body.trim(), WATCH);
  await api.controller.receive({ type: 'approve', requestId: call.approval.requestId, choice: once.id });
  await until('the answer', () => lastText(api) === ANSWERS.watching && !api.controller.frame().running, 30_000);
  const listed = await until('the command in the list', () => commands().find((command) => command.state === 'running' && command.lastLine === 'watching'), 15_000);
  assert.equal(listed.command, WATCH);
  assert.equal(commands().length, 1);
  // A chat that cannot be opened leaves this one on screen, with what runs in it.
  await api.controller.openChat('no-such-chat');
  await until('the command to be listed still', () => commands().some((command) => command.state === 'running'), 5_000);

  const line = (): Promise<string> => inView<string>("doc.querySelector('.background-head')?.textContent ?? ''");
  await until('the line above the prompt', async () => (await line()) === '1 command running');
  await press('.background-head');
  await until('the list', async () => (await inView<number>("doc.querySelectorAll('.commands .command.running').length")) === 1);
  await press('.command .link');
  await until('all it printed', async () => (await inView<string>("doc.querySelector('.command-output')?.textContent ?? ''")).includes('watching'));
  await shot('dark-background');
  await press('.command.running button.quiet');
  await until('the command to stop', () => commands()[0]?.state === 'stoppedByUser', 15_000);
  await until('the line to say so', async () => (await line()) === '1 command ended');
}

/**
 * A screenshot pasted into the prompt is scaled down in the view, shown before it is sent,
 * goes to the model with the message and stays in the conversation.
 */
async function aPastedImageIsScaledShownAndSent(api: TestApi): Promise<void> {
  const limits = api.controller.frame().attach;
  assert.ok(limits !== undefined, 'this program takes images');
  await inView<boolean>(
    "(() => { const canvas = doc.createElement('canvas'); canvas.width = 3000; canvas.height = 1500; const pen = canvas.getContext('2d'); pen.fillStyle = '#2b5797'; pen.fillRect(0, 0, 3000, 1500); pen.fillStyle = '#fff'; pen.fillRect(200, 200, 900, 300); canvas.toBlob((blob) => { const data = new win.DataTransfer(); data.items.add(new win.File([blob], 'screenshot.png', { type: 'image/png' })); doc.querySelector('textarea').dispatchEvent(new win.ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true })); }, 'image/png'); return true; })()",
  );
  const attached = await until('the image above the prompt', () => api.controller.frame().attachments?.[0], 15_000);
  assert.equal(attached.kind, 'image');
  assert.equal(attached.name, 'screenshot.png');
  assert.deepEqual([attached.width, attached.height], [limits.images.suggestedSide, limits.images.suggestedSide / 2], 'scaled down to what the model takes');
  await until('its preview, which the policy of the view lets through', () => inView<boolean>("(doc.querySelector('.tray .attachment-thumb')?.naturalWidth ?? 0) > 0"));
  await shot('dark-attached');

  const before = api.controller.items().length;
  await type(PROMPTS.picture);
  await press('button.send');
  await until('the prompt to appear', () => api.controller.items().length > before);
  await idle(api);
  const sent = api.controller.items().findLast((item) => item.kind === 'user');
  assert.ok(sent?.kind === 'user' && sent.pictures?.length === 1, 'the image stays with the message');
  assert.equal(lastText(api), ANSWERS.pictures(1), 'the model got it');
  assert.equal(api.controller.frame().attachments, undefined, 'nothing is left above the prompt');
  await until('the image in the conversation', () => inView<boolean>("(doc.querySelector('.item.user .picture img')?.naturalWidth ?? 0) > 0"));
  await press('.item.user button.picture');
  await until('it larger', () => inView<boolean>("doc.querySelector('.lightbox img') !== null"));
  await shot('dark-picture');
  await page('press', 'Escape');
  await until('it to close', () => inView<boolean>("doc.querySelector('.lightbox') === null"));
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

/** A huge log pasted into the prompt: nothing of it goes away by itself, and the way on stands beside it. */
async function aPromptThatIsTooLongStaysAndSaysSo(api: TestApi): Promise<void> {
  const [key, said] = [api.controller.current.key, api.controller.items().length];
  const state = (): Promise<{ length: number; line: string; disabled: boolean }> =>
    inView("({ length: doc.querySelector('textarea').value.length, line: doc.querySelector('[data-strip=\"long\"]')?.textContent ?? '', disabled: doc.querySelector('.send').disabled })");
  await inView(
    `(() => { const input = doc.querySelector('textarea'); const log = 'line of a log\\n'.repeat(20000); input.value = 'What went wrong here? '; input.dispatchEvent(new win.Event('input'));
      const data = new win.DataTransfer(); data.setData('text/plain', log); input.dispatchEvent(new win.ClipboardEvent('paste', { clipboardData: data }));
      input.value += log; input.dispatchEvent(new win.Event('input')); return true; })()`,
  );
  const long = await state();
  assert.equal(long.length, 280_022);
  assert.match(long.line, /280,022 .*200,000/);
  assert.equal(long.disabled, true);
  await shot('prompt-too-long');
  await inView("doc.querySelector('textarea').dispatchEvent(new win.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))");
  await inView("doc.querySelector('.send').click()");
  // Another chat and back: the page still has it, and still says so.
  const other = api.controller.list().find((chat) => chat.key !== key)?.key;
  await vscode.commands.executeCommand('codevello.showChat', other);
  await until('the other chat without the line', async () => (await state()).line === '');
  await vscode.commands.executeCommand('codevello.showChat', key);
  await until('the long prompt to be back', async () => (await state()).length === 280_022 && (await state()).line !== '');
  assert.equal(api.controller.items().length, said, 'nothing was sent');
  // What was pasted goes along as a file, and the question stays.
  await inView("doc.querySelector('[data-strip=\"long\"] button').click()");
  await until('the text to be attached', () => api.controller.frame().attachments?.length === 1);
  await until('the question alone in the prompt', async () => (await prompt()) === 'What went wrong here? ');
  const { line, disabled } = await state();
  assert.deepEqual([line, disabled], ['', false]);
  await inView("doc.querySelector('.tray .attachment-remove').click()");
  await until('nothing to be attached', () => api.controller.frame().attachments === undefined);
}

/**
 * A running command reports all of its output several times a second. The view is given
 * such reports here as the program sends them, and has to leave alone what a user holds
 * on to meanwhile: a selection, the place scrolled to, and the row's own button.
 */
async function theOutputOfARunningCommandGrowsInPlace(api: TestApi): Promise<void> {
  const frame = JSON.stringify({ ...api.controller.frame(), running: true });
  // Nothing in it goes by the clock: each report is waited for, and the place is scrolled
  // to only once the output is high enough to have one, however slow the machine draws.
  const kept = await inView<{ problem: string | null; selected: string; set: number; place: number; height: number; room: number; lines: number; sameRow: boolean }>(
    `(async () => { const wait = (ms) => new Promise((done) => setTimeout(done, ms));
      const until = async (probe) => { for (let tries = 0; tries < 400; tries += 1) { const found = probe(); if (found) { return found; } await wait(25); } return null; };
      const frame = () => new Promise((done) => win.requestAnimationFrame(() => done()));
      const lines = (count) => Array.from({ length: count }, (_, index) => 'line ' + (index + 1)).join('\\n');
      const report = (count) => win.postMessage({ type: 'changes', changes: [{ type: 'patch', id: 'x1', patch: { detail: lines(count) } }] }, '*');
      const failed = (problem) => ({ problem, selected: '', set: -1, place: -1, height: -1, room: -1, lines: -1, sameRow: false });
      const row = { id: 'x1', kind: 'tool', title: 'Run npm test', toolKind: 'execute', status: 'running', detail: lines(1) };
      win.postMessage({ type: 'reset', frame: ${frame}, items: [row] }, '*');
      const closed = await until(() => { const head = doc.querySelector('.row.tool button.row-head'); return head !== null && head.closest('.row').textContent.includes('Run npm test') ? head : null; });
      if (closed === null) { return failed('the row did not appear'); }
      closed.click();
      const body = await until(() => doc.querySelector('pre.row-body'));
      if (body === null) { return failed('the row did not open'); }
      const head = doc.querySelector('.row.tool button.row-head');
      const range = doc.createRange(); range.setStart(body.firstChild, 0); range.setEnd(body.firstChild, 6);
      win.getSelection().removeAllRanges(); win.getSelection().addRange(range);
      const drawn = () => body.textContent.split('\\n').length;
      let set = -1;
      for (let count = 2; count <= 160; count += 1) {
        report(count);
        if ((await until(() => !body.isConnected || drawn() >= count)) === null) { return failed('report ' + count + ' was not drawn'); }
        if (!body.isConnected) { return failed('the row was drawn again at report ' + count); }
        if (set < 0 && body.scrollHeight - body.clientHeight > 200) { body.scrollTop = 40; await frame(); await frame(); set = body.scrollTop; }
      }
      await frame();
      const result = { problem: null, selected: win.getSelection().toString(), set, place: body.scrollTop, height: body.scrollHeight, room: body.scrollHeight - body.clientHeight,
        lines: drawn(), sameRow: head.isConnected && body.isConnected };
      // It goes on reporting while the pointer is pressed on the row below.
      win.grow = (async () => { for (let count = 161; count <= 220; count += 1) { report(count); await wait(20); } })();
      return result; })()`,
  );
  assert.equal(kept.problem, null);
  assert.equal(kept.selected, 'line 1', 'the selection is still there');
  assert.equal(kept.set, 40, `the output could be scrolled once it had room, ${kept.room} of ${kept.height}`);
  assert.equal(kept.place, 40, `the place scrolled to is kept, of ${kept.height}`);
  assert.equal(kept.lines, 160);
  assert.equal(kept.sameRow, true, 'the row was not drawn again');
  // The pointer, held down over several reports, still folds the row.
  await press('.row.tool button.row-head');
  await until('the row to fold', () => inView<boolean>("doc.querySelector('pre.row-body') === null"));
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

/**
 * An item that was out of sight gets its real height only when it is drawn. A view at the end
 * stays there, or an approval would be out of sight, where its buttons do not act. A row that
 * is opened by hand stays where it is instead.
 */
async function theEndStaysInSightWhenAnItemGrows(): Promise<void> {
  const distance = (): Promise<number> => inView<number>("(() => { const at = doc.querySelector('.scroller'); return at.scrollHeight - at.scrollTop - at.clientHeight; })()");
  const away = (): Promise<boolean> => inView<boolean>("!doc.querySelector('.to-end').hidden");
  // Without the browser making up for it: when it moves the view, that is reported and hides
  // that nobody was told of the item. It does so only sometimes.
  const height = (value: string): Promise<[string, number, number]> =>
    inView<[string, number, number]>(
      `(() => { const at = doc.querySelector('.scroller'); const item = doc.querySelector('.transcript').lastElementChild; const before = at.scrollHeight; at.style.overflowAnchor = '${value === '' ? '' : 'none'}'; item.style.minHeight = '${value}'; return [item.className, before, at.scrollHeight]; })()`,
    );
  const rows = (rule: string): Promise<null> => inView<null>(`(() => { const sheet = new win.CSSStyleSheet(); sheet.replaceSync('${rule}'); doc.adoptedStyleSheets = [sheet]; return null; })()`);
  await inView<null>("(() => { const at = doc.querySelector('.scroller'); at.scrollTop = at.scrollHeight; return null; })()");
  await until('the end', async () => (await distance()) < 4 && !(await away()));
  const grown = await height('2000px');
  assert.ok(grown[2] > grown[1] + 1000, `the item grew: ${JSON.stringify(grown)}`);
  await until('the end after something grew', async () => (await distance()) < 4);
  assert.equal(await away(), false);
  await height('');
  await until('the end after it shrank', async () => (await distance()) < 4 && !(await away()));

  // Opened, the last row is far longer than the view.
  await rows('.row-body { min-height: 1500px; max-height: none; }');
  const last = "[...doc.querySelectorAll('.row.tool button.row-head')].at(-1)";
  const open = (): Promise<string> => inView<string>(`${last}.getAttribute('aria-expanded')`);
  if ((await open()) === 'true') {
    await inView<null>(`(${last}.click(), null)`);
  }
  await until('the end with the row closed', async () => (await open()) === 'false' && (await distance()) < 4);
  await inView<null>(`(${last}.click(), null)`);
  await until('the row to be open and the way back to the end', async () => (await open()) === 'true' && (await away()));
  await pause(300);
  assert.ok((await distance()) > 1000, 'the row that was opened stays in sight');
  await inView<null>(`(${last}.click(), null)`);
  await until('the end once it is closed', async () => (await distance()) < 4 && !(await away()));
  await rows('');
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
  await until('the search path of a terminal', () => existsSync(out) && readFileSync(out, 'utf8') !== '');
  probe.dispose();
  const entries = readFileSync(out, 'utf8').split(process.platform === 'win32' ? ';' : ':');
  const bin = dirname(options.shellPath ?? '');
  assert.equal(entries.at(-1) === bin, PACKED, `the program's folder is ${PACKED ? '' : 'not '}the last entry: ${entries.slice(-2).join(' | ')}`);
  assert.equal(entries.slice(0, -1).includes(bin), false, 'and it is nowhere before that');
}

/** The form of the view, as it submits: a second connection, without a key. */
async function aConnectionIsSavedAndUsedAtOnce(api: TestApi): Promise<void> {
  const draft = { name: 'second', provider: 'openai_compatible', baseUrl: MODEL_URL, model: MODEL };
  await api.controller.call('connections/save', { connection: draft, models: [MODEL] });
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
  // The view said that it starts before that, and must not stay at it.
  await until('the explanation in the view', async () => (await inView<string>("doc.querySelector('.before').textContent")).includes(failed.title), 10_000);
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
    theChangesOfAnAnswerOpenInOneView,
    theContextIndicatorShowsWhatTakesTheRoom,
    aWaitingChangeIsSeenEverywhereAndAnsweredAtItsDiff,
    stoppingEndsATurnAndTheChatGoesOn,
    theModeAutoAsksBeforeItIsSwitchedOn,
    theModelIsChosenFromAListThatCanBeSearched,
    theOpenFileIsOfferedAsContext,
    theContextThatGoesAlongIsASetting,
    aProblemIsHandedOverAtTheLightBulbAndNothingIsSent,
    problemsGoWithThePromptAsWhatAToolSaid,
    stopAndASelectionWorkWhileAnAnswerIsWritten,
    theOutputOfARealCommandIsShownWhileItRuns,
    theEndStaysInSightWhenAnItemGrows,
    eachLastingAnswerAsksTwiceForItself,
    theOutputOfARunningCommandGrowsInPlace,
    aMessageSentDuringATurnIsReadByItOrBeginsTheNext,
    aCommandInTheBackgroundIsListedAndStoppedFromTheChat,
    aPastedImageIsScaledShownAndSent,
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

/** A long message as one is pasted: a log, with the request to say it back. */
const LONG = ['Repeat this log word for word.', ...Array.from({ length: 60 }, (_, index) => `09:${String(index).padStart(2, '0')}:12 WARN request ${4100 + index} took ${900 + index * 7} ms`)].join('\n');

/** How the view shows the chat: what could be pressed in it, and whether its end is in sight. */
interface Shown {
  readonly items: number;
  readonly openDiff: number;
  readonly approvals: number;
  readonly stats: string[];
  /** How many answers offer to open their changes in one view. */
  readonly viewChanges: number;
  readonly overflows: boolean;
  readonly atEnd: boolean;
}

const shownChat = (): Promise<Shown> =>
  inView<Shown>(
    `(() => { const scroller = doc.querySelector('.scroller');
      return { items: Number(doc.querySelector('.transcript').dataset.items ?? -1),
        openDiff: [...doc.querySelectorAll('.transcript button')].filter((entry) => /open diff/i.test(entry.textContent)).length,
        approvals: doc.querySelectorAll('.item.approval, .choices button, .question .options button').length,
        stats: [...doc.querySelectorAll('.stats')].map((entry) => entry.getAttribute('aria-label')),
        viewChanges: doc.querySelectorAll('.item.changes [data-focus="view"]').length,
        overflows: scroller.scrollHeight > scroller.clientHeight + 100,
        atEnd: scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 2 }; })()`,
  );

/** What the title bar above the view says. */
const titled = (): Promise<string> => inWindow<string>("document.querySelector('.part.sidebar .composite.title .title-label')?.textContent ?? ''");
const UNTITLED = 'Codevello: Chat';
/** The name of the chat, which stands above it in the view once it has one. */
const chatTitle = (): Promise<string> =>
  inView<string>("(() => { const title = doc.querySelector('.chat-title'); return title === null || title.hidden ? '' : title.textContent; })()");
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
let standsIn = false;
/** The button the next question is answered with. None is what Cancel and Escape do. */
let answer: string | undefined;

/**
 * The editor refuses to show such a question while tests run. So one stands in for it,
 * which notes what is asked and answers what the step says. Everything else the editor
 * says goes to the editor.
 */
function standInForQuestions(): void {
  if (standsIn) {
    return;
  }
  standsIn = true;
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

/** The same under a name that a step can use beside a chat it calls `asking`. */
const askingFor = asking;

const CLOSING = 'Closing stops it. What was said so far is kept, and the chat can be opened again.';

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
  await until('the title above the chat', async () => (await chatTitle()) === PROMPTS.plain);
  assert.equal(await titled(), UNTITLED, 'the bar above the view keeps its own name');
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
  await until('the title above the chat', async () => (await chatTitle()) === PROMPTS.plain);

  const change = tools(api)[0];
  assert.deepEqual([change?.diff?.label, change?.diff?.canOpen, change?.diff?.additions, change?.diff?.deletions], [GUIDE, true, 1, 1]);
  assert.equal(change?.approval, undefined);
  const shown = await until('the chat in the view', async () => {
    const now = await shownChat();
    return now.items === api.controller.items().length ? now : undefined;
  });
  // The row of the change, and the line below its answer with its one file.
  assert.deepEqual(shown.stats, Array.from({ length: 3 }, () => '1 line added, 1 removed'));
  assert.equal(shown.viewChanges, 1, 'the program kept what the change replaced');
  assert.equal(shown.approvals, 0, 'nothing of it can be allowed or answered');
  assert.equal(shown.overflows, true);
  assert.equal(shown.atEnd, true, 'the end of the chat is in sight');
  await shot('chats-reopened');
  // The lines of a change in a chat that was opened again come from the program when its step is opened.
  await press('.row.tool[data-status="done"] > .row-line > button.row-head');
  assert.deepEqual(await until('the lines of the change that was kept', async () => (await shownLines('.row.tool[data-status="done"]')) ?? undefined), GUIDE_LINES);
  await shot('chats-reopened-lines');
  await press('.row.tool[data-status="done"] > .row-line > button.row-head');
  await until('the step to close', async () => (await shownLines('.row.tool[data-status="done"]')) === null);
  await toTheEnd();
  // The texts come from the program when they are asked for.
  await press('.item.changes [data-focus="view"]');
  await until('all changes in one view', () => vscode.window.tabGroups.activeTabGroup.activeTab?.label === 'Changes of this answer (1 file)');
  await until('the changed file in that view', () => vscode.window.visibleTextEditors.some((editor) => editor.document.uri.scheme === 'codevello-diff' && editor.document.getText().includes(AFTER)));
  await shot('chats-reopened-changes');
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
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
 * A chat is drawn anew with estimated heights, and its rows get their real ones within the same
 * frame. Then it is as high as it was before, and nothing changed for whoever compares. Mostly
 * the browser moves the view along, or says that it was scrolled once the rows are there. On a
 * slow machine it did neither, so here it is kept from both.
 */
async function aChatDrawnAnewInOneFrameShowsItsEnd(api: TestApi): Promise<void> {
  const atEnd = async (): Promise<boolean> => {
    const now = await shownChat();
    return now.items === api.controller.items().length && now.overflows && now.atEnd;
  };
  await inView("(() => { const sheet = new win.CSSStyleSheet(); sheet.replaceSync('.item { content-visibility: visible !important }'); doc.querySelector('.scroller').style.overflowAnchor = 'none'; win.addEventListener('message', (event) => { if (event.data.type === 'reset') { win.again = event.data; } }); win.drawn = sheet; return 1; })()");
  await api.controller.receive({ type: 'ready' });
  await until('the chat to be told again', () => inView<boolean>('win.again !== undefined'));
  await inView('(doc.adoptedStyleSheets = [win.drawn], 1)');
  await until('the end with every row drawn', atEnd);
  await pause(300);
  await inView("(win.addEventListener('scroll', (event) => event.stopImmediatePropagation(), { capture: true, once: true }), 1)");
  await inView("(doc.adoptedStyleSheets = [], win.dispatchEvent(new win.MessageEvent('message', { data: win.again })), win.requestAnimationFrame(() => (doc.adoptedStyleSheets = [win.drawn])), 1)");
  await pause(300);
  assert.equal(await atEnd(), true, 'the end of a chat that was drawn anew');
  await inView("(doc.adoptedStyleSheets = [], doc.querySelector('.scroller').style.overflowAnchor = '', 1)");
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
  await aChatDrawnAnewInOneFrameShowsItsEnd(api);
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
  const opening = api.controller.newChat();
  while (api.controller.chat === first) {
    await Promise.resolve();
  }
  // Sent before the new chat is there: it goes back to the prompt and is not lost.
  await api.controller.receive({ type: 'send', text: 'Too early.', withFile: false, withSelection: false });
  await opening;
  await until('a new chat', () => api.controller.chat !== undefined && api.controller.frame().blocked === undefined);
  await until('the message back in the prompt', async () => (await prompt()) === 'Too early.', 5_000);
  await type('');
  assert.deepEqual(api.controller.items(), []);
  assert.equal(api.controller.chatTitle, undefined);
  await until('the title to go', async () => (await chatTitle()) === '');
  const recent = await until('the earlier chat on offer', () => {
    const found = api.controller.frame().recent;
    return found.length > 0 ? found : undefined;
  });
  assert.deepEqual(recent.map((entry) => [entry.id, entry.title, entry.current]), [[first, PROMPTS.plain, false]]);
  const offered = await until('it in the view', async () => {
    const rows = await inView<string[]>("[...doc.querySelectorAll('.recent .starter')].map((row) => [row.querySelector('.earlier-title').textContent, row.querySelector('.earlier-when').textContent].join(' | '))");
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
  await page('write', 'waiting');
  await until('the search to narrow the list', async () => JSON.stringify(await listRows()) === JSON.stringify([`${PROMPTS.plain} | just now`]));
  await page('press', 'Enter');
  await until('the first chat to open', () => api.controller.chat === first && api.controller.frame().blocked === undefined);
  await until('the list to close', async () => (await listRows()) === null);
  assert.equal(api.controller.chatTitle, PROMPTS.plain);
  assert.equal(lastText(api), ANSWERS.plain);
  await cursorInPrompt('choosing a chat from the list');
  return second;
}

/** The chats that are open, as the list of them says. */
const openChats = (api: TestApi): string[][] => api.controller.list().map((chat) => [chat.title, chat.state]);
const keyOf = (api: TestApi, title: string): string => {
  const chat = api.controller.list().find((candidate) => candidate.title === title);
  assert.ok(chat, `the chat ${title} is open`);
  return chat.key;
};

/**
 * A chat that works goes on while another one is shown, and what is written in each stays
 * with it. Nothing is asked for looking elsewhere. A chat ends when it is closed, and that
 * asks first if something still goes on in it.
 */
async function aChatGoesOnWhileAnotherIsShownAndEndsWhenItIsClosed(api: TestApi, first: string, second: string): Promise<void> {
  await asked(api, PROMPTS.hang);
  await until('the turn to run', () => api.controller.frame().running);
  await type('A draft of mine.');

  questions.length = 0;
  await api.controller.openChat(second);
  assert.equal(api.controller.chat, second);
  assert.deepEqual(questions, [], 'looking at another chat asks nothing');
  assert.equal(api.controller.frame().running, false);
  assert.equal(lastText(api), ANSWERS.slow);
  await until('the prompt of the other chat, which is its own', async () => (await prompt()) === '');
  assert.deepEqual(openChats(api), [[PROMPTS.plain, 'running'], [PROMPTS.slow, 'idle']]);

  await api.controller.openChat(first);
  assert.equal(api.controller.chat, first);
  assert.equal(api.controller.frame().running, true, 'it went on meanwhile');
  await until('what was written in it back in the prompt', async () => (await prompt()) === 'A draft of mine.');
  await api.controller.receive({ type: 'stop' });
  await idle(api);
  await type('');

  // A change that waits goes on waiting when another chat is begun.
  await api.controller.openChat(second);
  await asked(api, PROMPTS.restore);
  await waitingEdit(api, 0);
  await vscode.commands.executeCommand('codevello.newChat');
  await until('a new chat', () => ![first, second, undefined].includes(api.controller.chat) && api.controller.frame().blocked === undefined);
  assert.deepEqual(questions, [], 'and beginning one asks nothing');
  assert.deepEqual(api.controller.items(), []);
  assert.deepEqual(openChats(api), [[PROMPTS.plain, 'idle'], [PROMPTS.slow, 'waiting'], ['New chat', 'idle']]);
  assert.equal(api.controller.waiting, 1);
  const seen = await until('the sign that says which chat waits', async () => {
    const now = await signs();
    return now.status.length > 0 ? now : undefined;
  });
  assert.deepEqual(seen.status, [`Codevello waits for your answer in "${PROMPTS.slow}"`]);
  assert.deepEqual(seen.badge, ['1']);
  await vscode.commands.executeCommand('notifications.clearAll');
  await until('both chats on offer', async () => (await inView<number>("doc.querySelectorAll('.recent .starter').length")) === 2);
  await shot('chats-recent');

  // Closing it asks, because it would end what waits there.
  const key = keyOf(api, PROMPTS.slow);
  const stay = await asking(undefined, () => vscode.commands.executeCommand('codevello.closeChat', key));
  assert.deepEqual(stay, { message: `Close the chat "${PROMPTS.slow}"? It waits for your answer.`, detail: CLOSING, buttons: ['Close Chat'] });
  assert.equal(api.controller.waiting, 1, 'staying ends nothing');
  await asking('Close Chat', () => vscode.commands.executeCommand('codevello.closeChat', key));
  assert.deepEqual(openChats(api), [[PROMPTS.plain, 'idle'], ['New chat', 'idle']]);
  assert.equal(api.controller.waiting, 0);
  assert.equal(guide(), `# Guide\n\n${AFTER}\n`, 'nothing was written');
  await until('the sign that something waits to go', async () => (await signs()).status.length === 0);

  // The chat that was closed says so when it is opened again, and nothing in it waits.
  await press('.recent .starter');
  await until('the chat on offer to open', () => api.controller.chat === second && api.controller.frame().blocked === undefined);
  const stopped = tools(api).at(-1);
  assert.deepEqual([stopped?.status, stopped?.note, stopped?.approval], ['failed', 'cancelled', undefined]);
  assert.equal(api.controller.waiting, 0);
  assert.equal((await shownChat()).approvals, 0);

  // A chat in which nothing goes on is closed without a question, and is free for others then.
  questions.length = 0;
  await vscode.commands.executeCommand('codevello.closeChat', keyOf(api, PROMPTS.plain));
  assert.deepEqual(questions, []);
  assert.deepEqual(openChats(api), [[PROMPTS.slow, 'idle']]);
  assert.equal(api.controller.chat, second);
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

/**
 * Whoever opens a chat can write in it at once, whichever way it was opened. Whoever goes on
 * to a list instead keeps the list: no cursor that comes late takes the focus from it.
 */
async function theCursorIsInThePromptOfAChatThatWasOpened(api: TestApi, first: string, second: string): Promise<void> {
  const { controller } = api;
  const command = vscode.commands.executeCommand;
  await controller.openChat(second);
  await cursorInPrompt('going to an open chat');
  await command('codevello.closeChat');
  await command('codevello.showChat', keyOf(api, PROMPTS.plain));
  await cursorInPrompt('choosing a row of the open chats');
  await controller.openChat(second);
  await cursorInPrompt('opening an earlier chat');
  const startAgain = async (): Promise<void> => {
    const { programId, chat } = controller;
    await command('codevello.restart');
    await until('the program to be back', () => controller.programId !== programId && controller.greeted && controller.chat === chat && controller.frame().blocked === undefined);
  };
  await startAgain();
  await cursorInPrompt('the program was started again');
  // Since the start this one is only known by name, and is told again while it is shown.
  await controller.openChat(first);
  await cursorInPrompt('going to a chat that is still asleep');
  await command('workbench.action.focusActiveEditorGroup');
  await command('codevello.focus');
  await cursorInPrompt('the command for the chat');
  await command('codevello.focus');
  // The editor takes the focus from the page for a moment to give it back.
  await pause(300);
  await cursorInPrompt('the same command in the chat');
  await command('codevello.newChat');
  await cursorInPrompt('beginning a new chat');
  await controller.openWith({ title: 'Failed job unit', prompt: 'The job `unit` failed.' });
  await cursorInPrompt('a request that waits in the prompt');
  await type('');
  await command('codevello.closeChat');
  await controller.openChat(first);
  await command('codevello.chatToTab');
  await command('codevello.chatToSide');
  await cursorInPrompt('the way back from a tab');

  for (let n = 0; n < 12; n += 1) {
    if (n % 3 === 2) {
      await startAgain();
    }
    await controller.openChat(n % 2 === 0 ? second : first);
    void command('codevello.previousChats');
    await until('the list', async () => (await listRows())?.length === 2);
    // Longer than the editor takes to pass the focus on to a page.
    await pause(300);
    assert.equal((await listRows())?.length, 2, `the list is still there, time ${n + 1}`);
    await page('press', 'Escape');
    await until('the list to close', async () => (await listRows()) === null);
  }
  assert.equal(controller.chat, first);
  await controller.focus();
  await cursorInPrompt('all of that');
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
  await aChatGoesOnWhileAnotherIsShownAndEndsWhenItIsClosed(api, before.chat, second);
  step(aChatGoesOnWhileAnotherIsShownAndEndsWhenItIsClosed.name);
  await aChatThatIsOpenElsewhereIsNotTaken(api, before.chat, second);
  step(aChatThatIsOpenElsewhereIsNotTaken.name);
  await theCursorIsInThePromptOfAChatThatWasOpened(api, before.chat, second);
  step(theCursorIsInThePromptOfAChatThatWasOpened.name);
  await aChatIsDeletedAfterAQuestion(api, before.chat, second);
  step(aChatIsDeletedAfterAQuestion.name);
  await aNewChatIsStillNewWhenTheExtensionStartsOver(api);
  step(aNewChatIsStillNewWhenTheExtensionStartsOver.name);
}

// ----- several chats -----

/** The list of open chats in the side bar, row by row, as a screen reader hears each. */
const chatRows = (): Promise<string[]> =>
  inWindow<string[]>("[...document.querySelectorAll('.part.sidebar .pane-body .monaco-list-row')].map((row) => row.getAttribute('aria-label') ?? '')");
/** What the list shows of each: its name and the line beside it. */
const chatLines = (): Promise<string[]> =>
  inWindow<string[]>(
    "[...document.querySelectorAll('.part.sidebar .pane-body .monaco-list-row')].map((row) => [row.querySelector('.label-name')?.textContent ?? '', row.querySelector('.label-description')?.textContent ?? ''].join(' | '))",
  );
/** The tabs of chats in the editor, by what they are called. */
const chatTabs = (): string[] =>
  vscode.window.tabGroups.all
    .flatMap((group) => group.tabs)
    .filter((tab) => tab.input instanceof vscode.TabInputWebview && tab.input.viewType.includes('codevello.chatTab'))
    .map((tab) => tab.label);
const NARROW = { width: 1100, height: 760, scale: 1, withoutTitle: true, sideBar: 300 };
/** A long name as the status bar and a notification show it, and as a row of the list does while its chat is at work. */
const cut = (title: string, most: number): string => (title.length > most ? `${title.slice(0, most - 1).trimEnd()}\u2026` : title);
const inStatus = (title: string): string => cut(title, 40);
const inRow = (title: string): string => cut(title, 22);

/**
 * Three chats at once: one waits for an approval, one for an answer, one works. None is
 * stopped by the others, each is a press away, and an answer reaches the chat it is given
 * in and no other.
 */
/**
 * From the prompt of one chat to another and on writing: with the keyboard in the list above
 * the chat, with the mouse there, and from the editor's list. Each a few times, without a rest
 * in between, because what is at stake is the order in which the focus arrives.
 */
async function everyWayToAnotherChatLeadsIntoItsPrompt(api: TestApi, rows: readonly (string | undefined)[]): Promise<void> {
  const command = vscode.commands.executeCommand;
  const ways = {
    'the keyboard in the list': async (row: number): Promise<void> => {
      await command('codevello.chats.focus');
      await command('list.focusFirst');
      for (let down = 0; down < row; down += 1) {
        await command('list.focusDown');
      }
      await command('list.select');
    },
    'the mouse in the list': async (row: number): Promise<void> => {
      await page('clickWindow', `.sidebar .pane-body .monaco-list-row[data-index="${row}"]`);
    },
    'the list of the editor': async (row: number): Promise<void> => {
      void command('codevello.openChats');
      await until('the open chats to choose from', async () => (await listRows())?.length === rows.length);
      const title = api.controller.list()[row]?.title ?? '';
      await page('write', title.slice(0, 20));
      await until('the one that is meant', async () => (await listRows())?.length === 1);
      await page('press', 'Enter');
    },
  };
  await api.controller.focus();
  await cursorInPrompt('beginning');
  for (let round = 0; round < 3; round += 1) {
    for (const [how, go] of Object.entries(ways)) {
      for (const row of [0, 1, 2]) {
        await go(row);
        await until(`the chat of row ${row} with ${how}`, () => api.controller.chat === rows[row]);
        await cursorInPrompt(`${how} led to row ${row}, time ${round + 1}`);
      }
    }
    // Whoever goes on to the list before the chat has the focus is not thrown out of it.
    await command('codevello.showChat', api.controller.list()[round]?.key);
    void command('codevello.openChats');
    await until('the open chats', async () => (await listRows())?.length === rows.length);
    await pause(300);
    assert.equal((await listRows())?.length, rows.length, `the list is still there, time ${round + 1}`);
    await page('press', 'Escape');
    await until('the list to close', async () => (await listRows()) === null);
  }
}

/**
 * The editor says that it is done with a view before it gives the view the focus, and gives it
 * to the frame around the page. Here that comes late for certain: after the page took the focus.
 */
async function theFocusOfTheEditorComesLateAndTakesNothing(ways: Readonly<Record<string, () => Promise<unknown>>>, elsewhere = 'codevello.chats.focus'): Promise<void> {
  const frames = "[...document.querySelectorAll('iframe.webview')]";
  await inWindow(
    `(() => { for (const frame of ${frames}) { const real = frame.contentWindow;
        Object.defineProperty(frame, 'contentWindow', { configurable: true, get: () => ({ focus: () => setTimeout(() => real.focus(), 150), postMessage: (...all) => real.postMessage(...all) }) }); } return true; })()`,
  );
  for (const [how, go] of Object.entries(ways)) {
    await vscode.commands.executeCommand(elsewhere);
    await until('the focus in the list', () => inWindow<boolean>("document.activeElement.closest('.monaco-list') !== null"));
    // The frame looks four times a second whether it has the focus, and has to know that it does not.
    await pause(300);
    await go();
    await pause(500);
    await cursorInPrompt(`${how}, with an editor that is late`);
  }
  await inWindow(`(() => { for (const frame of ${frames}) { delete frame.contentWindow; } return true; })()`);
}

async function several(api: TestApi): Promise<void> {
  standInForQuestions();
  await theme('Default Dark Modern');
  await openView(api);
  await ready(api);
  const step = (name: string): void => console.log(`  ok  ${name}`);
  const limits = api.controller.limits;
  assert.deepEqual(limits, { maxOpen: 12, maxRunning: 4 }, 'the program says how many chats it runs');

  // One chat asks to change a file. A window with one chat has no list of chats.
  await asked(api, PROMPTS.edit);
  const edit = await waitingEdit(api, 0);
  assert.ok(edit.approval);
  const changing = api.controller.chat;
  assert.deepEqual(await chatRows(), []);

  // A second one asks the user something. The question is shown once, as a question.
  await vscode.commands.executeCommand('codevello.newChat');
  await until('a second chat', () => ![changing, undefined].includes(api.controller.chat) && api.controller.frame().blocked === undefined);
  const asking = api.controller.chat;
  await asked(api, PROMPTS.question);
  const question = await until('the question', () => api.controller.items().find((item) => item.kind === 'question'));
  assert.ok(question.kind === 'question');
  assert.deepEqual(api.controller.items().map((item) => item.kind), ['user', 'question'], 'the call that asked is no step of its own');
  await until('the question in the view', async () => (await inView<number>("doc.querySelectorAll('.item.question').length")) === 1);
  assert.equal(await inView<number>("doc.querySelectorAll('.item.tool').length"), 0);

  // A third one works.
  await vscode.commands.executeCommand('codevello.newChat');
  await until('a third chat', () => ![changing, asking, undefined].includes(api.controller.chat) && api.controller.frame().blocked === undefined);
  const working = api.controller.chat;
  await asked(api, PROMPTS.hang);
  await until('the turn to run', () => api.controller.frame().running);
  assert.deepEqual(questions, [], 'beginning a chat asks nothing, because it ends nothing');
  step('threeChatsAreOpenAndNoneStoppedAnother');

  // One place shows all three: what each is called, what it does, and which ones wait.
  const waitsFor = `Waits for you: ${edit.title}`;
  await until('the three chats in the list', () => JSON.stringify(openChats(api)) === JSON.stringify([[PROMPTS.edit, 'waiting'], [PROMPTS.question, 'waiting'], [PROMPTS.hang, 'running']]));
  // The editor draws its list a moment after it was told, so the rows are waited for.
  const shownAs = async <T>(what: string, read: () => Promise<T>, expected: T): Promise<void> => {
    let found: T | undefined;
    await until(what, async () => JSON.stringify((found = await read())) === JSON.stringify(expected), 15_000).catch(() => undefined);
    assert.deepEqual(found, expected, what);
  };
  await shownAs('the list in the side bar', chatLines, [`${inRow(PROMPTS.edit)} | ${waitsFor}`, `${inRow(PROMPTS.question)} | Waits for you: ${QUESTION.question}`, `${inRow(PROMPTS.hang)} | Waiting for the model`]);
  await shownAs('the list as a screen reader hears it', chatRows, [
    `Chat ${PROMPTS.edit}, ${waitsFor}`,
    `Chat ${PROMPTS.question}, Waits for you: ${QUESTION.question}`,
    `Chat ${PROMPTS.hang}, Waiting for the model, current chat`,
  ]);
  assert.equal(api.controller.waiting, 2);
  const seen = await until('the signs that two wait', async () => {
    const now = await signs();
    return now.status.length > 0 && now.badge.length > 0 ? now : undefined;
  });
  assert.deepEqual(seen.status, ['Codevello: 2 chats wait for your answer']);
  assert.deepEqual(seen.badge, ['2']);
  // Each began to wait in front of the user, so nothing had to be said about it.
  assert.deepEqual(seen.notices.filter((notice) => notice.includes('waits for your answer')), []);
  await shot('several-dark', NARROW);
  step('onePlaceShowsWhatEachChatDoesAndWhoWaits');

  // An answer reaches the chat it is given in. One that names the approval of another chat fits nothing here.
  await api.controller.receive({ type: 'approve', requestId: edit.approval.requestId, choice: 'allow-once' });
  await pause(400);
  assert.equal(guide(), `# Guide\n\n${BEFORE}\n`, 'nothing was written');
  assert.equal(api.controller.waiting, 2);
  assert.equal(api.controller.frame().running, true);

  // A press on a row leads to its chat; the others go on.
  await vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.question));
  assert.equal(api.controller.chat, asking);
  await until('the question in the view', async () => (await inView<number>("doc.querySelectorAll('.item.question .option').length")) === 2);
  assert.equal(api.controller.list().find((chat) => chat.title === PROMPTS.hang)?.state, 'running', 'the chat that works goes on out of sight');
  await shot('several-question', NARROW);
  await pause(1200);
  await press('.item.question .option-row:nth-child(2) .option');
  await until('the answer to be taken', () => api.controller.items().some((item) => item.kind === 'question' && item.answer === 'SQLite'));
  await idle(api);
  assert.equal(lastText(api), ANSWERS.chosen('SQLite'));
  assert.deepEqual(api.controller.items().map((item) => item.kind), ['user', 'question', 'assistant']);
  const answered = await until('the question with its answer, told apart', async () => {
    const found = await inView<string[] | null>(
      "(() => { const done = doc.querySelector('.item.question.done'); return done === null ? null : [done.querySelector('.question-by').textContent, done.querySelector('.question-text').textContent, done.querySelector('.answered-by').textContent, done.querySelector('.answered-text').textContent]; })()",
    );
    return found ?? undefined;
  });
  assert.deepEqual(answered, ['Codevello asked', QUESTION.question, 'Your answer', 'SQLite']);
  assert.equal(await inView<number>("doc.querySelectorAll('.item.tool').length"), 0);
  assert.equal(api.controller.waiting, 1);
  await until('the sign to name the one chat that still waits', async () => JSON.stringify((await signs()).status) === JSON.stringify([`Codevello waits for your answer in "${inStatus(PROMPTS.edit)}"`]));
  await shot('several-answered', NARROW);
  step('anAnswerReachesItsChatAndAQuestionIsShownOnce');

  // What is written in a chat stays with it.
  await type('Use the port 5433.');
  await vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.edit));
  assert.equal(api.controller.chat, changing);
  await until('the prompt of this chat, which is empty', async () => (await prompt()) === '');
  await until('its approval in the view', async () => (await inView<number>("doc.querySelectorAll('.item.approval').length")) === 1);
  for (const [short, long] of [['light', 'Default Light Modern'], ['contrast', 'Default High Contrast'], ['dark', 'Default Dark Modern']] as const) {
    await theme(long);
    await shot(`several-approval-${short}`, NARROW);
  }
  await vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.question));
  await until('what was written there', async () => (await prompt()) === 'Use the port 5433.');
  step('whatIsWrittenStaysWithItsChat');

  await everyWayToAnotherChatLeadsIntoItsPrompt(api, [changing, asking, working]);
  step(everyWayToAnotherChatLeadsIntoItsPrompt.name);
  await theFocusOfTheEditorComesLateAndTakesNothing({
    'going to another chat': () => Promise.resolve(vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.edit))),
    'going to the same chat': () => Promise.resolve(vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.edit))),
    'the mouse in the list': () => page('clickWindow', '.sidebar .pane-body .monaco-list-row[data-index="2"]'),
  });
  step(theFocusOfTheEditorComesLateAndTakesNothing.name);
  assert.equal(api.controller.chat, working);
  // And from anywhere: the list of the editor, with the chat that waits ahead.
  void vscode.commands.executeCommand('codevello.openChats');
  const offered = await until('the open chats to choose from', async () => {
    const found = await listRows();
    return found !== null && found.length === 3 ? found : undefined;
  });
  // Each row begins with the sign of its state, which leaves a space before the name.
  assert.deepEqual(offered.map((row) => row.trim()), [`${PROMPTS.edit} | ${waitsFor}`, `${PROMPTS.question} |`, `${PROMPTS.hang} | current chat \u00b7 Waiting for the model`]);
  // As the window is: to size it for the picture would take the list away, which closes when something else is pressed.
  await shot('several-pick');
  await page('press', 'Enter');
  await until('the chat that waits', () => api.controller.chat === changing);
  await until('the list to close', async () => (await listRows()) === null);
  step('theKeyboardLeadsToEveryChat');

  // A chat moves into a tab of the editor and back. It is never in both places.
  await vscode.commands.executeCommand('codevello.chatToTab', keyOf(api, PROMPTS.edit));
  await until('the tab of the chat', () => chatTabs().length === 1);
  // The editor is told the name after it was asked for the tab.
  await until('the name of the tab', () => chatTabs()[0] === `${cut(PROMPTS.edit, 32)} \u00b7 waits for you`);
  assert.notEqual(api.controller.side?.key, keyOf(api, PROMPTS.edit), 'the side bar shows another chat now');
  assert.equal(api.controller.waiting, 1, 'moving it answered nothing');
  assert.equal(api.controller.list().find((chat) => chat.title === PROMPTS.hang)?.state, 'running');
  await until('the chat in its tab', () => api.tabs.isLoaded(api.controller.current));
  await until('the row to say where the chat is', async () => (await chatLines())[0] === `${inRow(PROMPTS.edit)} | ${waitsFor} \u00b7 in a tab`);
  // With the files in the side bar, the only chat page to look at is that of the tab.
  await vscode.commands.executeCommand('workbench.view.explorer');
  await theFocusOfTheEditorComesLateAndTakesNothing({
    'going to a chat in a tab': () => Promise.resolve(vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.edit))),
  }, 'workbench.files.action.focusFilesExplorer');
  await vscode.commands.executeCommand('codevello.chats.focus');
  // Into a window of its own, with the editor's own means: the same chat, live in that one place.
  await vscode.commands.executeCommand('codevello.chatToWindow', keyOf(api, PROMPTS.edit));
  await pause(1_500);
  assert.equal(chatTabs().length, 1, 'still one tab for it');
  assert.equal(api.controller.byKey(keyOf(api, PROMPTS.edit))?.place, 'tab');
  await until('the chat to be shown there', () => api.tabs.isLoaded(api.controller.byKey(keyOf(api, PROMPTS.edit)) ?? api.controller.current));
  assert.equal(api.controller.waiting, 1, 'and what waits in it still waits');
  await shot('several-tab', { width: 1280, height: 760, scale: 1, withoutTitle: true, sideBar: 300 });
  // With every chat in a tab, the side bar says where they are.
  await vscode.commands.executeCommand('codevello.chatToTab', keyOf(api, PROMPTS.question));
  await vscode.commands.executeCommand('codevello.chatToTab', keyOf(api, PROMPTS.hang));
  await until('three tabs', () => chatTabs().length === 3);
  assert.equal(api.controller.side, undefined);
  await vscode.commands.executeCommand('workbench.action.closeAllEditors');
  // Closing a tab ends nothing: the chats are back in the side bar, as they were.
  await until('the tabs to close', () => chatTabs().length === 0);
  assert.deepEqual(openChats(api), [[PROMPTS.edit, 'waiting'], [PROMPTS.question, 'idle'], [PROMPTS.hang, 'running']]);
  assert.deepEqual(api.controller.list().map((chat) => chat.place), ['side', 'side', 'side']);
  assert.notEqual(api.controller.side, undefined);
  step('aChatMovesIntoATabAndBack');

  // The approval is answered in its own chat, and only that file changes.
  await vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.edit));
  await api.controller.receive({ type: 'approve', requestId: edit.approval.requestId, choice: 'allow-once' });
  await until('the change to be written', () => guide() === `# Guide\n\n${AFTER}\n`);
  await idle(api);
  assert.equal(api.controller.waiting, 0);
  await until('the signs to go', async () => (await signs()).status.length === 0);

  // A chat that begins to wait while another one is in sight says so, by its name.
  await vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.question));
  await until('the other chat in the view', async () => (await inView<number>("doc.querySelectorAll('.item.question.done').length")) === 1);
  void api.controller.byKey(keyOf(api, PROMPTS.edit))?.receive({ type: 'send', text: PROMPTS.restore, withFile: false, withSelection: false });
  const said = await until('the notification', async () => (await signs()).notices.find((notice) => notice.includes('waits for your answer')));
  assert.equal(said, `Codevello waits for your answer in "${inStatus(PROMPTS.edit)}": ${edit.title}`);
  await shot('several-notification', NARROW);
  await inWindow("[...document.querySelectorAll('.notifications-toasts .monaco-button')].find((entry) => entry.textContent.trim() === 'Show').setAttribute('data-e2e', 'show')");
  await page('clickWindow', '[data-e2e="show"]');
  await until('the chat of the notification', () => api.controller.chat === changing);
  await cursorInPrompt('the notification was pressed');
  await vscode.commands.executeCommand('notifications.clearAll');
  const again = await waitingEdit(api, 1);
  assert.ok(again.approval);
  await api.controller.receive({ type: 'approve', requestId: again.approval.requestId, choice: 'deny' });
  await idle(api);
  step('aChatThatWaitsOutOfSightSaysSoByItsName');

  // Two chats ask to change the same file. Each says so before it is answered, and no change is lost.
  const first = keyOf(api, PROMPTS.edit);
  const second = keyOf(api, PROMPTS.question);
  await vscode.commands.executeCommand('codevello.showChat', first);
  await asked(api, PROMPTS.restore);
  const one = await waitingEdit(api, 2);
  await vscode.commands.executeCommand('codevello.showChat', second);
  await asked(api, PROMPTS.restore);
  const two = await waitingEdit(api, 0);
  assert.ok(one.approval && two.approval);
  assert.deepEqual(two.approval.others, [{ title: PROMPTS.edit, state: 'waiting' }], 'the one that asks later names the other');
  const note = await until('the note on the approval', async () => (await inView<string | null>("doc.querySelector('.item.approval .same-file')?.textContent ?? null")) ?? undefined);
  assert.equal(note, `The chat "${PROMPTS.edit}" also waits to change this file. Whichever is allowed first is written. The other is then not written, and its chat reads the file again.`);
  await shot('several-same-file', NARROW);
  // The approval that was open already says it from now on as well.
  const earlier = api.controller.byKey(first)?.items().find((item) => item.id === one.id);
  assert.deepEqual(earlier?.kind === 'tool' ? earlier.approval?.others : undefined, [{ title: PROMPTS.question, state: 'waiting' }]);
  // The first one that is allowed is written.
  await api.controller.receive({ type: 'approve', requestId: two.approval.requestId, choice: 'allow-once' });
  await until('the change to be written', () => guide() === `# Guide\n\n${BEFORE}\n`);
  await idle(api);
  // The other was made from a file that is no longer what it was: allowed, it writes nothing and says so.
  await vscode.commands.executeCommand('codevello.showChat', first);
  await api.controller.receive({ type: 'approve', requestId: one.approval.requestId, choice: 'allow-once' });
  await idle(api);
  const refused = tools(api).find((tool) => tool.id === one.id);
  assert.equal(refused?.status, 'failed', 'the change of the other chat is not written over');
  assert.equal(guide(), `# Guide\n\n${BEFORE}\n`);
  // From here on a change to that file names the chat that changed it.
  await asked(api, PROMPTS.edit);
  const third = await waitingEdit(api, 3);
  assert.deepEqual(third.approval?.others, [{ title: PROMPTS.question, state: 'changed' }]);
  await api.controller.receive({ type: 'approve', requestId: third.approval?.requestId ?? '', choice: 'deny' });
  await idle(api);
  step('twoChatsThatChangeTheSameFileSaySoAndLoseNothing');

  // The workbench names the chats that are at work on the repository, each a press away, and can begin one with a task.
  await vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.hang));
  await vscode.commands.executeCommand('codevello.openWorkbench');
  const atWork = await until('the chats in the workbench', async () => {
    const found = await page<string[] | null>('readWorkbench', "[...doc.querySelectorAll('.wb-chats .wb-chat')].map((entry) => entry.getAttribute('aria-label'))").catch(() => null);
    return found !== null && found.length > 0 ? found : undefined;
  });
  assert.deepEqual(atWork, [`Show the chat ${PROMPTS.hang}: Waiting for the model`]);
  await shot('several-workbench', { width: 1280, height: 760, scale: 1, withoutTitle: true, sideBar: 300 });
  await vscode.commands.executeCommand('codevello.showChat', second);
  await page('clickWorkbench', '.wb-chats .wb-chat');
  await until('the chat the workbench named', () => api.controller.chat === working);
  await vscode.commands.executeCommand('workbench.action.closeAllEditors');
  const task = (await api.controller.openWith({ title: 'Failed job unit', prompt: 'The job `unit` failed. Explain what went wrong and what to change.' }))?.key;
  assert.ok(task !== undefined);
  assert.deepEqual(openChats(api).at(-1), ['Failed job unit', 'idle']);
  assert.deepEqual(api.controller.items(), [], 'nothing is sent');
  await until('the task in the prompt of its chat', async () => (await prompt()).startsWith('The job `unit` failed.'));
  await type('');
  await vscode.commands.executeCommand('codevello.closeChat', task);
  assert.equal(api.controller.list().length, 3);
  step('theWorkbenchNamesTheChatsAtWorkAndBeginsOneWithATask');

  // The extension starts over, as a reload does: the three chats are back, each with what waited in its prompt.
  // (The steps above sent from this chat past its page, which emptied what the window kept for it.)
  await vscode.commands.executeCommand('codevello.showChat', second);
  await until('the chat with the question', async () => api.controller.chat === asking && (await inView<number>("doc.querySelectorAll('.item.question.done').length")) === 1);
  await aPromptThatIsTooLongStaysAndSaysSo(api);
  await type('Use the port 5433.');
  // Drawn by a window that had not heard the last letters yet: they stay, and it is told.
  const late = JSON.stringify({ type: 'reset', frame: api.controller.frame(), items: api.controller.items(), draft: 'Use the port 54', heard: 1 });
  assert.equal(
    await inView<string>(`(async () => { const heard = new Promise((done) => win.addEventListener('message', () => done(), { once: true })); win.postMessage(${late}, '*'); await heard; return doc.querySelector('textarea').value; })()`),
    'Use the port 5433.',
  );
  await vscode.commands.executeCommand('codevello.showChat', first);
  await until('the chat that changes', () => api.controller.chat === changing);
  await until('what was written to reach the window', () => api.controller.byKey(second)?.draft === 'Use the port 5433.');
  const program = api.controller.programId;
  await vscode.commands.executeCommand('codevello.restart');
  await until('another program', () => api.controller.programId !== program && api.controller.frame().blocked === undefined);
  assert.deepEqual(api.controller.list().map((chat) => chat.title), [PROMPTS.edit, PROMPTS.question, PROMPTS.hang]);
  assert.equal(api.controller.chat, changing);
  await vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.question));
  await until('the chat to be told again', () => api.controller.chat === asking && api.controller.frame().blocked === undefined);
  await until('what waited in its prompt', async () => (await prompt()) === 'Use the port 5433.');
  // Opened again, the question is still one item with its answer, and no step beside it.
  assert.deepEqual(api.controller.items().slice(0, 3).map((item) => (item.kind === 'question' ? [item.question, item.answer] : item.kind)), ['user', [QUESTION.question, 'SQLite'], 'assistant']);
  await until('the question in the view, told apart from its answer', async () => (await inView<string | null>("doc.querySelector('.item.question.done .answered-text')?.textContent ?? null")) === 'SQLite');
  assert.equal(await inView<number>("[...doc.querySelectorAll('.item.tool')].filter((entry) => entry.textContent.includes('Ask:')).length"), 0);
  await shot('several-reopened', NARROW);
  step('theChatsAreBackAfterTheExtensionStartsOver');

  // Closing ends a chat: one that works asks first.
  await vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.hang));
  await until('the chat to be told again', () => api.controller.chat === working && api.controller.frame().blocked === undefined);
  await asked(api, PROMPTS.hang);
  await until('the turn to run', () => api.controller.frame().running);
  const key = keyOf(api, PROMPTS.hang);
  const stay = await askingFor(undefined, () => vscode.commands.executeCommand('codevello.closeChat', key));
  assert.deepEqual(stay, { message: `Close the chat "${PROMPTS.hang}"? An answer is still being written.`, detail: CLOSING, buttons: ['Close Chat'] });
  assert.equal(api.controller.list().length, 3);
  await askingFor('Close Chat', () => vscode.commands.executeCommand('codevello.closeChat', key));
  assert.deepEqual(api.controller.list().map((chat) => chat.title), [PROMPTS.edit, PROMPTS.question]);
  step('closingAChatThatWorksAsksFirst');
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

  // A change is made and compared as before, and nothing offers what this program cannot do.
  await asked(api, PROMPTS.review);
  await allowNext(api, 0);
  await until('the request to fail', () => api.controller.items().some((item) => item.kind === 'notice' && item.severity === 'error'));
  await idle(api);
  await until('the line below the answer', async () => (await changesButtons()).includes('View Changes'));
  assert.equal((await changesButtons()).includes('Undo'), false);
  assert.equal(await inView<number>("doc.querySelectorAll('[data-focus=\"retry\"]').length"), 0);
  console.log('  ok  older');
}

// ----- after the change -----

/** Allows the change or command that waits as the `index`-th step of the chat. */
async function allowNext(api: TestApi, index: number): Promise<Tool> {
  const step = await until('an approval', () => tools(api).slice(index).find((tool) => tool.status === 'waiting' && tool.approval?.outcome === undefined && tool.approval?.unsaved === undefined));
  assert.ok(step.approval);
  await api.controller.receive({ type: 'approve', requestId: step.approval.requestId, choice: 'allow-once' });
  return step;
}

/** The buttons of the last list of changed files, as they read. */
const changesButtons = (): Promise<string[]> =>
  inView<string[]>("[...([...doc.querySelectorAll('.item.changes')].at(-1)?.querySelectorAll('.changes-head button') ?? [])].map((entry) => entry.textContent)");

/** A state in the narrow side bar people have, light and dark. */
async function bothShots(name: string): Promise<void> {
  for (const [short, long] of [['light', 'Default Light Modern'], ['dark', 'Default Dark Modern']] as const) {
    await theme(long);
    await shot(`${name}-${short}`, { width: 900, height: 760, scale: 1, withoutTitle: true, sideBar: 300 });
  }
}

/** One press sends a request that failed again: not the message, and not the steps before it. */
async function aFailedRequestIsRepeatedWithAPress(api: TestApi): Promise<void> {
  await asked(api, PROMPTS.review);
  await allowNext(api, 0);
  const kinds = (): string[] => api.controller.items().map((item) => item.kind);
  await until('the request to fail', () => kinds().includes('notice'));
  await idle(api);
  assert.deepEqual(kinds(), ['user', 'tool', 'changes', 'notice']);
  await until('the button to try again', () => inView<boolean>("doc.querySelector('.item.notice.error [data-focus=\"retry\"]')?.textContent === 'Try again'"));
  await bothShots('retry');

  await press('.item.notice.error [data-focus="retry"]');
  await until('the answer', () => lastText(api) !== '');
  await idle(api);
  assert.equal(lastText(api), ANSWERS.repeated(1, 1), 'the model has the message and the step once each');
  assert.deepEqual(kinds(), ['user', 'tool', 'assistant', 'changes']);
  assert.equal(guide(), `# Guide\n\n${AFTER}\n`);
  await until('the error to leave the view', () => inView<boolean>("doc.querySelectorAll('.item.notice').length === 0 && doc.querySelectorAll('.item.changes').length === 1"));
}

const notes = (): string => join(PROJECT, ...NOTES.split('/'));

/**
 * What an answer changed is taken back after a question that says what happens to each
 * file. One that somebody changed since is named and left alone, until it is back at what
 * the agent wrote. What a command did is not promised.
 */
async function theChangesOfAnAnswerAreTakenBack(api: TestApi): Promise<void> {
  writeFileSync(join(PROJECT, GUIDE), `# Guide\n\n${BEFORE}\n`);
  await vscode.commands.executeCommand('codevello.newChat');
  await until('a new chat', () => api.controller.items().length === 0 && api.controller.frame().blocked === undefined);
  await asked(api, PROMPTS.both);
  await allowNext(api, 0);
  await allowNext(api, 1);
  const command = await until('the command', () => tools(api).slice(2).find((tool) => tool.approval?.kind === 'command' && tool.approval.outcome === undefined));
  // Where it runs is said, as it is not the project itself.
  assert.match(command.approval?.title ?? '', / in docs$/);
  await until('the place in the view', async () => (await inView<string | null>("doc.querySelector('.approval-where')?.textContent ?? null")) === 'in docs');
  await bothShots('command-directory');
  await allowNext(api, 2);
  await idle(api);
  assert.equal(lastText(api), ANSWERS.both);
  assert.equal(existsSync(notes()), true);
  await until('the buttons below the answer', async () => JSON.stringify(await changesButtons()) === JSON.stringify(['Undo', 'View Changes']));
  await bothShots('undo');

  const mine = `# Guide\n\n${AFTER}\n\nMine.\n`;
  writeFileSync(join(PROJECT, GUIDE), mine);
  const undo = (button: string | undefined): Promise<Question> =>
    asking(button, async () => {
      await press('.item.changes [data-focus="undo"]');
      await until('the question', () => questions.length > 0);
    });
  const question = await undo(undefined);
  assert.equal(question.message, 'Undo the changes of this answer?');
  assert.deepEqual(question.detail.split('\n\n'), [
    `These files were created by the answer and are deleted:\n${NOTES}`,
    `These files are not touched:\n${GUIDE}: It was changed since.`,
    'The answer also ran commands or tools. What those did is not undone.',
  ]);
  await pause(300);
  assert.equal(existsSync(notes()), true, 'asking takes nothing back');

  await undo('Undo Changes');
  await until('the new file to go', () => !existsSync(notes()));
  assert.equal(guide(), mine, 'what somebody wrote since stays');
  const marked = (): Promise<string[]> => inView<string[]>("[...doc.querySelectorAll('.item.changes .undone')].map((entry) => entry.closest('.changed').querySelector('.path').title)");
  await until('the mark on its row', async () => JSON.stringify(await marked()) === JSON.stringify([NOTES]));
  await bothShots('undone-in-part');

  writeFileSync(join(PROJECT, GUIDE), `# Guide\n\n${AFTER}\n`);
  const rest = await undo('Undo Changes');
  assert.match(rest.detail, new RegExp(`^These files hold again what they held before:\\n${GUIDE}`));
  await until('the guide to be as before', () => guide() === `# Guide\n\n${BEFORE}\n`);
  await until('nothing left to undo', async () => (await marked()).length === 2 && !(await changesButtons()).includes('Undo'));

  // The agent hears of it with the next message.
  await asked(api, PROMPTS.taken);
  await idle(api);
  assert.ok(lastText(api).includes(GUIDE) && lastText(api).includes(NOTES), lastText(api));
}

/**
 * The agent reads what the user has typed and not saved. It changes such a file only once
 * that is saved or discarded, by the button of the question or in the editor itself.
 */
async function whatIsNotSavedIsReadAndNeverPassedOver(api: TestApi): Promise<void> {
  const document = await vscode.workspace.openTextDocument(join(PROJECT, GUIDE));
  const editor = await vscode.window.showTextDocument(document);
  await until('the editor to have the file of the disk', () => document.getText() === guide());
  const write = async (line: string): Promise<void> => {
    assert.equal(await editor.edit((edit) => edit.insert(document.lineAt(document.lineCount - 1).range.end, `${line}\n`)), true);
    await until('the unsaved change', () => document.isDirty);
  };
  await write('Typed and not saved.');
  await asked(api, PROMPTS.read);
  await idle(api);
  assert.match(lastText(api), /Typed and not saved\./);
  assert.doesNotMatch(guide(), /Typed/);

  const waiting = (): Promise<Tool> => until('the question about the file', () => tools(api).find((tool) => tool.status === 'waiting' && tool.approval?.unsaved !== undefined && tool.approval.outcome === undefined));
  await asked(api, PROMPTS.edit);
  const held = await waiting();
  assert.equal(held.approval?.title, `Change ${GUIDE}, which is not saved`);
  await until('the way on in the view', () => inView<boolean>("[...doc.querySelectorAll('.item.approval .choices button:not(:disabled)')].some((entry) => entry.textContent.startsWith('Save and Continue'))"));
  assert.doesNotMatch(guide(), /Typed/, 'nothing is saved or changed while it waits');
  await bothShots('unsaved');
  await press('.item.approval .choices button.primary');
  await until('the change itself to ask', () => tools(api).some((tool) => tool.status === 'waiting' && tool.diff !== undefined));
  assert.match(guide(), /Typed and not saved\./, 'the button saved it');
  assert.ok(guide().includes(BEFORE), 'and changed nothing');
  await allowNext(api, 0);
  await idle(api);
  assert.ok(guide().includes(AFTER) && guide().includes('Typed and not saved.'), guide());

  // Discarded in the editor, the question is answered by that.
  await until('the editor to follow the disk', () => document.getText() === guide() && !document.isDirty);
  await vscode.window.showTextDocument(document);
  await write('Typed and thrown away.');
  await asked(api, PROMPTS.restore);
  await waiting();
  await vscode.window.showTextDocument(document);
  await vscode.commands.executeCommand('workbench.action.files.revert');
  await until('the change itself to ask', () => tools(api).some((tool) => tool.status === 'waiting' && tool.diff !== undefined));
  await allowNext(api, 0);
  await idle(api);
  assert.ok(guide().includes(BEFORE) && !guide().includes('thrown away'), guide());

  // Left alone, it stays as it is, on the disk and in the editor.
  await until('the editor to follow the disk', () => document.getText() === guide() && !document.isDirty);
  await vscode.window.showTextDocument(document);
  await write('Typed and kept.');
  const before = guide();
  await asked(api, PROMPTS.edit);
  const denied = await waiting();
  assert.ok(denied.approval);
  await api.controller.receive({ type: 'approve', requestId: denied.approval.requestId, choice: 'deny' });
  await idle(api);
  assert.equal(guide(), before);
  assert.equal(document.isDirty, true);
  await vscode.commands.executeCommand('workbench.action.files.revert');
}

/** What of a change far inside a long line is in sight, where its lines are drawn in `within`. */
interface LongLine {
  /**
   * What is set off in the lines, and whether each is in sight without moving anything. In a
   * window too low for all of it, what stands above the answers may be out of sight: how large
   * the window of a run is depends on the screen it runs on.
   */
  readonly marks: { text: string; inSight: boolean }[];
  /** The lines could be moved sideways, and how far they are. */
  readonly moves: boolean;
  readonly moved: number;
  /** How many lines of the view each line that changed takes. */
  readonly takes: number[];
  /** What is said of the parts of a line that are left out. */
  readonly asides: string[];
}

const longLine = (within: string): Promise<LongLine | null> =>
  inView<LongLine | null>(
    `(() => { const block = doc.querySelector(${JSON.stringify(`${within} .diff`)}); const lines = block?.querySelector('.diff-scroll'); if (!lines) { return null; }
      const room = lines.getBoundingClientRect(); const page = doc.querySelector('.scroller').getBoundingClientRect(); const left = room.left + lines.querySelector('.diff-gutter').offsetWidth;
      const high = parseFloat(win.getComputedStyle(lines.querySelector('.diff-lines')).lineHeight);
      const item = doc.querySelector(${JSON.stringify(within)}); const last = item.parentElement.lastElementChild.getBoundingClientRect(); const low = last.bottom - item.getBoundingClientRect().top > page.height;
      return { marks: [...block.querySelectorAll('.diff-mark')].map((mark) => { const at = mark.getBoundingClientRect(); return { text: mark.textContent, inSight: at.left >= left && at.right <= room.right && (low || (at.top >= page.top && at.bottom <= page.bottom)) }; }),
        moves: lines.scrollWidth > lines.clientWidth, moved: Math.round(lines.scrollLeft),
        takes: [...block.querySelectorAll('.diff-row:not(.same)')].map((row) => Math.round(row.getBoundingClientRect().height / high)),
        asides: [...block.querySelectorAll('.diff-aside')].map((aside) => aside.textContent) }; })()`,
  );

/**
 * A value far inside a line wider than any view. Where the change waits, both lines are
 * read without moving anything: wrapped, and of so long a line the part with the change.
 * The step that made it opens at the change.
 */
async function aChangeFarInsideALongLineIsInSight(api: TestApi): Promise<void> {
  writeFileSync(join(PROJECT, ROUTES.file), ROUTES.text);
  const before = tools(api).length;
  await asked(api, PROMPTS.long);
  const edit = await waitingEdit(api, before);
  assert.equal(edit.diff?.label, ROUTES.file);
  const readWhereItWaits = async (): Promise<void> => {
    // Which part of the line is shown is known once the lines are laid out.
    const waits = await until('the part with the change where it waits', async () => {
      const seen = await longLine('.item.approval');
      return seen !== null && seen.asides.length > 0 && seen.marks.every((mark) => mark.inSight) ? seen : undefined;
    });
    assert.deepEqual(waits.marks, [{ text: '2', inSight: true }, { text: '5', inSight: true }]);
    assert.equal(waits.moves, false, 'nothing is left to move sideways');
    assert.ok(waits.takes.length === 2 && waits.takes.every((lines) => lines > 1 && lines <= 7), `lines taken: ${waits.takes.join(', ')}`);
    assert.ok(waits.asides.length === 4 && waits.asides.every((aside) => /^[\d,]+ characters before \u2026$|^\u2026 [\d,]+ more characters$/.test(aside)), waits.asides.join(' | '));
    const answers = await inView<boolean>(
      "(() => { const [choices, room] = [doc.querySelector('.item.approval .choices'), doc.querySelector('.scroller')].map((part) => part.getBoundingClientRect()); return choices.top >= room.top && choices.bottom <= room.bottom; })()",
    );
    assert.equal(answers, true, 'the answers are in sight below the lines');
  };
  await readWhereItWaits();
  // The same in the narrowest side bar there is, where a run takes pictures.
  for (const [short, long] of [['light', 'Default Light Modern'], ['dark', 'Default Dark Modern']] as const) {
    await theme(long);
    await shot(`long-line-waits-${short}`, { width: 900, height: 760, scale: 1, withoutTitle: true, sideBar: 280 });
  }
  await readWhereItWaits();
  assert.ok(edit.approval);
  await api.controller.receive({ type: 'approve', requestId: edit.approval.requestId, choice: 'allow-once' });
  await idle(api);
  assert.ok(readFileSync(join(PROJECT, ROUTES.file), 'utf8').includes(ROUTES.after));
  // Opened, the step shows its lines as long as they are, moved to what changed in them.
  const row = `.row.tool[data-status="done"]:has(.row-title[title*="${ROUTES.file}"])`;
  await press(`${row} > .row-line > button.row-head`);
  const opened = await until('the lines of the step', async () => {
    const seen = await longLine(row);
    return seen !== null && seen.marks.length > 0 ? seen : undefined;
  });
  assert.deepEqual(opened.marks, [{ text: '2', inSight: true }, { text: '5', inSight: true }]);
  assert.ok(opened.moves && opened.moved > 0, `moved by ${opened.moved}`);
  assert.deepEqual(opened.takes, [1, 1], 'a step that is read later keeps a line a line');
  await shot('long-line-step');
}

async function changes(api: TestApi): Promise<void> {
  standInForQuestions();
  await openView(api);
  await ready(api);
  for (const step of [aFailedRequestIsRepeatedWithAPress, theChangesOfAnAnswerAreTakenBack, whatIsNotSavedIsReadAndNeverPassedOver, aChangeFarInsideALongLineIsInSight]) {
    await step(api);
    console.log(`  ok  ${step.name}`);
  }
}

// ----- the settings -----

const settingsText = (): Promise<string> => inSettings<string>("doc.querySelector('.stage').innerText");
const saidInSettings = (what: string, text: string): Promise<true> => until(what, async () => (await settingsText()).includes(text));

/**
 * Presses the pointer on the button of the settings that is called `name`, by its text or
 * by what a screen reader calls it. `beside` narrows it to the entry with that heading.
 */
async function pressNamed(name: string, beside?: string): Promise<void> {
  await until(`the button ${name}`, () =>
    inSettings<boolean>(
      `(() => { for (const old of doc.querySelectorAll('[data-e2e]')) { old.removeAttribute('data-e2e'); }
        const called = (entry) => [entry.getAttribute('aria-label'), entry.textContent.trim()].includes(${JSON.stringify(name)});
        const within = ${JSON.stringify(beside ?? null)};
        const places = within === null ? [doc] : [...doc.querySelectorAll('.entry, .setting')].filter((entry) => entry.querySelector('strong')?.textContent === within);
        const found = places.flatMap((place) => [...place.querySelectorAll('button')]).find((entry) => called(entry) && !entry.disabled);
        found?.setAttribute('data-e2e', 'this'); return found !== undefined; })()`,
    ),
  );
  await page('clickSettings', '[data-e2e="this"]');
}

/** Writes into a field of the settings the way typing does, once the field is there. */
const fillIn = (selector: string, text: string): Promise<boolean> =>
  until(`the field ${selector}`, () =>
    inSettings<boolean>(
      `(() => { const field = doc.querySelector(${JSON.stringify(selector)}); if (field === null) { return false; } field.focus(); field.value = ${JSON.stringify(text)};
        field.dispatchEvent(new win.Event('input', { bubbles: true })); return true; })()`,
    ),
  );

/** The connections the page marks as the one in use. */
const inUse = (): Promise<string[]> => inSettings<string[]>("[...doc.querySelectorAll('.entry.in-use strong')].map((entry) => entry.textContent)");

const settingsTabs = (): vscode.Tab[] => vscode.window.tabGroups.all.flatMap((group) => group.tabs).filter((tab) => tab.label === 'Codevello Settings');

async function theGearOpensTheSettingsInATab(api: TestApi): Promise<void> {
  const buttons = await until('the buttons above the view', async () => {
    const found = await titleButtons();
    return leadsTo(found, 'Open Settings') ? found : undefined;
  });
  assert.equal(leadsTo(buttons, 'Set Up'), false, 'one way to the connections, not two');
  assert.equal(api.settings.isOpen, false);
  await vscode.commands.executeCommand('codevello.openSettings');
  await until('the page of the settings', () => page('readSettings', 'true').then(() => true, () => false));
  const tabs = await until('their parts', async () => {
    const found = await inSettings<string[]>("[...doc.querySelectorAll('[role=\"tab\"]')].map((tab) => tab.textContent)");
    return found.length > 0 ? found : undefined;
  });
  assert.deepEqual(tabs, ['Connections', 'MCP Servers', 'Behavior', 'Project context', 'About']);
  await until('the project they are for', async () => (await inSettings<string | null>("doc.querySelector('.settings-head .muted')?.textContent ?? null")) === FOLDER);
  // The connection of this run, marked as the one in use.
  await until('the connection in use', async () => JSON.stringify(await inUse()) === JSON.stringify([SAMPLE.connection]));
  // Asked for again, it is the same tab.
  await vscode.commands.executeCommand('codevello.openSettings');
  await pause(300);
  assert.equal(settingsTabs().length, 1);
  await shot('settings-connections');
}

/**
 * A connection is entered on the page, tested there with what the endpoint really says,
 * and used at once in the chat that is open. No key is asked for or written anywhere.
 */
async function aConnectionIsTestedAndSavedInTheSettings(api: TestApi): Promise<void> {
  await pressNamed('Add Connection');
  await saidInSettings('the form', 'New connection');
  await pressNamed('Company endpoint');
  await fillIn('#connection-name', 'staging');
  await fillIn('#connection-baseUrl', MODEL_URL);

  // Saving asks for what is missing, at the place it is missing.
  await pressNamed('Save');
  await saidInSettings('what is missing', 'Choose a model, or type the name of one.');
  assert.doesNotMatch(readFileSync(CONFIG, 'utf8'), /staging/);

  const tested = (): Promise<[string, string][]> =>
    until('what the endpoint said', async () => {
      const found = await inSettings<[string, string][]>("[...doc.querySelectorAll('.test .status-line')].map((line) => [line.className.split(' ')[1], line.textContent])");
      return found.length > 0 && found.every(([kind]) => kind !== 'busy') ? found : undefined;
    });
  // Before a model is chosen, the test is how its list is loaded: a step, not a failure.
  await pressNamed('Test Connection');
  assert.deepEqual((await tested())[0], ['ok', `The endpoint answers and lists ${MODELS.length} models.`]);
  await until('the cursor where the next step is', () => inSettings<boolean>("doc.activeElement === doc.querySelector('#connection-model')"));
  assert.doesNotMatch(readFileSync(CONFIG, 'utf8'), /staging/, 'a test saves nothing');

  // The models are the ones the endpoint lists, with the size of their window.
  await page('clickSettings', '#connection-model');
  const offered = await until('the models of the endpoint', async () => {
    const found = await inSettings<string[]>("[...doc.querySelectorAll('.menu [role=\"option\"]')].map((row) => [row.querySelector('.menu-name').textContent, row.querySelector('.menu-meta')?.textContent ?? ''].join(' | '))");
    return found.length > 0 ? found : undefined;
  });
  assert.deepEqual(offered, [...MODELS].sort().map((model) => `${model} | 128k`));
  await inSettings(`[...doc.querySelectorAll('.menu [role="option"]')].find((row) => row.querySelector('.menu-name').textContent === ${JSON.stringify(MODEL)}).setAttribute('data-e2e', 'model')`);
  await page('clickSettings', '[data-e2e="model"]');
  await until('the model in the field', async () => (await inSettings<string>("doc.querySelector('#connection-model').textContent")).includes(MODEL));
  // With a model, the test asks it for an answer and says what it found, check by check.
  await pressNamed('Test Connection');
  const checks = await tested();
  assert.deepEqual(checks[0], ['ok', `${MODEL} answers.`]);
  assert.equal(checks.some(([kind]) => kind === 'err'), false, JSON.stringify(checks));
  await shot('settings-connection');

  await pressNamed('Save');
  await until('the new connection in use', () => api.controller.frame().model?.current.startsWith('staging'));
  await saidInSettings('that it is saved', 'staging is saved and in use, in every open chat.');
  const stored = readFileSync(CONFIG, 'utf8');
  assert.match(stored, /\[profiles\.staging\]/);
  assert.doesNotMatch(stored, /api_key\s*=/, 'a configuration file never holds a key');
  await until('the new one marked as in use', async () => JSON.stringify(await inUse()) === JSON.stringify(['staging']));
  await asked(api, PROMPTS.plain);
  await idle(api);
  assert.equal(lastText(api), ANSWERS.plain);
}

interface Setting {
  readonly key: string;
  readonly value: unknown;
  readonly source: string;
}

/** A setting is saved the moment it is changed, says so, and can be put back. */
async function aSettingIsSavedAtOnceAndSaysSo(api: TestApi): Promise<void> {
  const KEY = 'requireDiffConfirmation';
  const read = async (): Promise<Setting> => {
    const answer = (await api.controller.call('settings/get', {})) as { settings: Setting[] };
    const found = answer.settings.find((setting) => setting.key === KEY);
    assert.ok(found);
    return found;
  };
  const before = await read();
  assert.equal(before.source, 'default');
  await page('clickSettings', '#tab-behavior');
  await saidInSettings('the settings', 'Confirm every change');
  await saidInSettings('the switch for reading GitLab in a chat', 'Read GitLab in a chat');
  await shot('settings-behavior');
  await page('clickSettings', `#setting-${KEY}`);
  await until('it to be saved', async () => (await read()).source === 'user');
  assert.equal((await read()).value, before.value !== true);
  await saidInSettings('that it is saved', 'Saved.');
  await until('the switch to show it', async () => (await inSettings<string | null>(`doc.querySelector('#setting-${KEY}')?.getAttribute('aria-checked') ?? null`)) === String(before.value !== true));

  await pressNamed('Reset Confirm every change to the default');
  await until('it to be the default again', async () => (await read()).source === 'default');
  assert.equal((await read()).value, before.value);
}

/** A small MCP server that speaks over its standard input and output, and has two tools. */
const HANDBOOK = `import { createInterface } from 'node:readline';
const tools = [
  { name: 'search_handbook', description: 'Searches the team handbook', inputSchema: { type: 'object', properties: { query: { type: 'string' } }, required: ['query'] }, annotations: { readOnlyHint: true } },
  { name: 'read_page', description: 'Reads one page of the handbook', inputSchema: { type: 'object', properties: { page: { type: 'string' } }, required: ['page'] }, annotations: { readOnlyHint: true } },
];
createInterface({ input: process.stdin }).on('line', (line) => {
  let message;
  try { message = JSON.parse(line); } catch { return; }
  if (message.id === undefined) { return; }
  const say = (body) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: message.id, ...body }) + '\\n');
  if (message.method === 'initialize') {
    say({ result: { protocolVersion: message.params?.protocolVersion ?? '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'handbook', version: '1.0.0' } } });
  } else if (message.method === 'tools/list') {
    say({ result: { tools } });
  } else if (message.method === 'ping') {
    say({ result: {} });
  } else {
    say({ error: { code: -32601, message: 'Method not found' } });
  }
});
`;

/**
 * A server is taken over from pasted JSON. Before the program it names is started, the
 * editor shows the command, its arguments and the file behind it, and without a yes
 * nothing is saved or started. Then it connects, can be switched off, and is deleted
 * after a question.
 */
async function aLocalMcpServerStartsOnlyAfterItsProgramWasShown(api: TestApi): Promise<void> {
  const script = join(PROJECT, '..', 'handbook-server.mjs');
  writeFileSync(script, HANDBOOK);
  const servers = async (): Promise<Record<string, unknown>[]> => ((await api.controller.call('mcp/list', {})) as { servers: Record<string, unknown>[] }).servers;
  assert.deepEqual(await servers(), []);
  await page('clickSettings', '#tab-mcp');
  await saidInSettings('that there is none yet', 'No MCP server yet.');
  await shot('settings-mcp-empty');

  await pressNamed('Paste JSON');
  await saidInSettings('the place to paste', 'Configuration');
  // By its full path: the program looks for a bare name in fewer places than a terminal does.
  const pasted = JSON.stringify({ mcpServers: { handbook: { command: NODE, args: [script] } } }, null, 2);
  await fillIn('.stage textarea', pasted);
  await pressNamed('Preview');
  await saidInSettings('what was found', 'Found 1 server');
  assert.deepEqual(await servers(), [], 'a preview saves nothing');

  // Declined: nothing is saved, nothing is started.
  const question = await asking(undefined, async () => {
    await pressNamed('Import');
    await until('the question', () => questions.length > 0);
  });
  assert.equal(question.message, 'Let the MCP server "handbook" start this program?');
  // The backslashes of a Windows path are shown in quotes.
  const command = [NODE, script].map((part) => (part.includes('\\') ? `'${part}'` : part)).join(' ');
  assert.ok(question.detail.includes(`Command:  ${command}`), question.detail);
  assert.match(question.detail, /^Program file: {2}(\/|[A-Za-z]:\\).*node/m, 'the file behind the command, found on this machine');
  assert.deepEqual(question.buttons, ['Allow This Program']);
  await pause(500);
  assert.deepEqual(await servers(), []);
  await shot('settings-mcp-import');

  // Agreed to: it is saved, started, and its tools are counted.
  await asking('Allow This Program', async () => {
    await pressNamed('Import');
    await until('the server', async () => (await servers()).length === 1);
  });
  await saidInSettings('the server with its tools', '2 tools');
  const [saved] = await servers();
  assert.deepEqual([saved?.['name'], saved?.['transport'], saved?.['enabled']], ['handbook', 'stdio', true]);
  assert.doesNotMatch(readFileSync(CONFIG, 'utf8'), /confirmed/);
  await shot('settings-mcp');

  // Switched off it stays saved and is not connected.
  await pressNamed('handbook is switched on', 'handbook');
  await until('it to be off', async () => (await servers())[0]?.['enabled'] === false);
  await saidInSettings('that it is off', 'Switched off');

  // Deleting asks first.
  await page('clickSettings', '[data-focus="more-handbook"]');
  const sure = await asking(undefined, async () => {
    await pressNamed('Delete', 'handbook');
    await until('the question', () => questions.length > 0);
  });
  assert.equal(sure.message, 'Delete the MCP server "handbook"?');
  await pause(300);
  assert.equal((await servers()).length, 1);
  await asking('Delete', async () => {
    await pressNamed('Delete', 'handbook');
    await until('it to be gone', async () => (await servers()).length === 0);
  });
  await saidInSettings('that there is none again', 'No MCP server yet.');
}

/**
 * An editor started from the desktop may not know the search path of a shell. A program of
 * a version manager is found by its bare name all the same, and the question shows which.
 */
async function aProgramOfAVersionManagerIsFoundByItsName(api: TestApi): Promise<void> {
  const windows = process.platform === 'win32';
  const managed = join(PROJECT, '..', 'managed');
  const programs = windows ? managed : join(managed, 'versions', 'node', 'v99.1.0', 'bin');
  const program = join(programs, windows ? 'node.exe' : 'node');
  mkdirSync(programs, { recursive: true });
  if (windows) {
    copyFileSync(NODE, program);
  } else {
    symlinkSync(NODE, program);
  }
  const again = async (): Promise<void> => {
    const running = api.controller.programId;
    await vscode.commands.executeCommand('codevello.restart');
    await until('another program', () => api.controller.programId !== running && api.controller.frame().blocked === undefined);
  };
  const [name, before] = [windows ? 'NVM_SYMLINK' : 'NVM_DIR', process.env['PATH']];
  const managedBefore = process.env[name];
  // Left empty, a variable names no place, as if it were not there.
  const back = (variable: string, value: string | undefined): void => void (process.env[variable] = value ?? '');
  process.env['PATH'] = PROJECT;
  process.env[name] = managed;
  try {
    await again();
    await page('clickSettings', '#tab-mcp');
    await saidInSettings('that there is no server', 'No MCP server yet.');
    await pressNamed('Paste JSON');
    await saidInSettings('the place to paste', 'Configuration');
    await fillIn('.stage textarea', JSON.stringify({ mcpServers: { handbook: { command: 'node', args: [join(PROJECT, '..', 'handbook-server.mjs')] } } }));
    await pressNamed('Preview');
    await saidInSettings('what was found', 'Found 1 server');
    const question = await asking('Allow This Program', async () => {
      await pressNamed('Import');
      await until('the question', () => questions.length > 0);
    });
    assert.ok(question.detail.includes(program), question.detail);
    await saidInSettings('the server with its tools', '2 tools');
    await api.controller.call('mcp/delete', { name: 'handbook' });
  } finally {
    back('PATH', before);
    back(name, managedBefore);
    await again();
  }
}

/** The files Codevello reads are one press away, and one that is not there yet is made first. */
async function theFilesBehindTheProjectContextOpenInTheEditor(): Promise<void> {
  await page('clickSettings', '#tab-context');
  await saidInSettings('the files', 'Project rules (AGENTS.md)');
  await shot('settings-context');
  // The rules of the project are begun in the editor and are on disk once they are saved.
  const rules = join(PROJECT, 'AGENTS.md');
  assert.equal(existsSync(rules), false);
  await pressNamed('Create and open: Project rules (AGENTS.md)');
  const begun = await until('the rules in the editor', () => {
    const document = vscode.window.activeTextEditor?.document;
    return document?.uri.fsPath === vscode.Uri.file(rules).fsPath ? document : undefined;
  });
  assert.equal(begun.uri.scheme, 'untitled');
  assert.equal(existsSync(rules), false, 'nothing is written before it is saved');
  await vscode.commands.executeCommand('workbench.action.revertAndCloseActiveEditor');
  // The instructions are made by the program, with its own text to start from.
  const instructions = join(dirname(CONFIG), 'instructions.md');
  assert.equal(existsSync(instructions), false);
  await pressNamed('Create and open: Your instructions');
  await until('the instructions in the editor', () => vscode.window.activeTextEditor?.document.uri.fsPath === vscode.Uri.file(instructions).fsPath);
  assert.ok(readFileSync(instructions, 'utf8').length > 100, 'they begin with the built-in text');
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
  await pressNamed('Open: Configuration file');
  await until('the configuration file in the editor', () => vscode.window.activeTextEditor?.document.uri.fsPath === vscode.Uri.file(CONFIG).fsPath);
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
}

async function settings(api: TestApi): Promise<void> {
  standInForQuestions();
  await theme('Default Dark Modern');
  await openView(api);
  await ready(api);
  const steps = [
    theGearOpensTheSettingsInATab,
    aConnectionIsTestedAndSavedInTheSettings,
    aSettingIsSavedAtOnceAndSaysSo,
    aLocalMcpServerStartsOnlyAfterItsProgramWasShown,
    theFilesBehindTheProjectContextOpenInTheEditor,
    aProgramOfAVersionManagerIsFoundByItsName,
  ];
  for (const step of steps) {
    await step(api);
    console.log(`  ok  ${step.name}`);
  }
  await theme('Default Light Modern');
  await page('clickSettings', '#tab-connections');
  await saidInSettings('the connections', 'staging');
  await shot('settings-light');
}

/** A window that is not trusted shows why, and the program is not started. */
async function untrusted(api: TestApi): Promise<void> {
  assert.equal(vscode.workspace.isTrusted, false);
  await openView(api);
  await until('the reason it does not start', () => api.controller.frame().blocked?.kind === 'untrusted');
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
  await until('the reason it does not start', () => api.controller.frame().blocked?.kind === 'noFolder');
  await pause(1500);
  assert.equal(api.controller.frame().blocked?.kind, 'noFolder');
  ask(api, PROMPTS.plain);
  await pause(500);
  assert.deepEqual(api.controller.items(), []);
  await shot('no-folder');
  console.log('  ok  noFolder');
}

/**
 * Small enough to be read where the README is shown narrow, at twice the points to stay
 * sharp, and high enough for the whole request above the change that waits.
 */
const README_SIZE = { width: 960, height: 690, scale: 2, withoutTitle: true, sideBar: 300 };

/** The size of the picture of the workbench: wide enough for the map beside nothing else. */
const README_WIDE = { width: 1280, height: 860, scale: 2, withoutTitle: true };

/**
 * Not a test: the pictures for the README. A change in a small project that waits for
 * approval with its diff open, three chats of which one waits for an answer, and the plan
 * of a merge request laid over the map. `CODEVELLO_E2E_SHOTS=art npm run test:e2e -- readme`
 * writes `art/overview.png`, `art/chats.png`, `art/workbench.png` and `art/plan.png`. The map keeps the shape of
 * the window it is first seen in, so the last one wants a screen of at least 2560 by 1800
 * pixels (`xvfb-run -s "-screen 0 2560x1800x24"`).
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

  // Three chats: the one above is done and moves into a tab, one asks and waits, one works.
  await vscode.commands.executeCommand('workbench.action.closeAllEditors');
  const done = api.controller.chat;
  await vscode.commands.executeCommand('codevello.newChat');
  await until('a second chat', () => ![done, undefined].includes(api.controller.chat) && api.controller.frame().blocked === undefined);
  const asking = api.controller.chat;
  await asked(api, PROMPTS.question);
  await until('the question', () => api.controller.items().find((item) => item.kind === 'question'));
  await vscode.commands.executeCommand('codevello.newChat');
  await until('a third chat', () => ![done, asking, undefined].includes(api.controller.chat) && api.controller.frame().blocked === undefined);
  await asked(api, PROMPTS.hang);
  await until('the turn to run', () => api.controller.frame().running);
  await vscode.commands.executeCommand('codevello.chatToTab', keyOf(api, SAMPLE.prompt));
  await until('the tab of the chat', () => chatTabs().length === 1);
  await until('the chat in its tab', () => api.tabs.isLoaded(api.controller.byKey(keyOf(api, SAMPLE.prompt)) ?? api.controller.current));
  await vscode.commands.executeCommand('codevello.showChat', keyOf(api, PROMPTS.question));
  await until('the question in the view', async () => (await inView<number>("doc.querySelectorAll('.item.question .option').length")) === 2);
  await until('the three chats in the list', async () => (await chatLines()).length === 3);
  // The question itself in sight, above its answers.
  await inView<boolean>("(doc.querySelector('.item.question').scrollIntoView({ block: 'start' }), true)");
  await pause(1200);
  await shot('chats', README_SIZE);

  // The plan of a merge request over the map, from a stand-in that answers as a program with
  // a GitLab server would: an invented landscape, and nothing leaves the machine.
  // The map arranges itself for the room it is first seen in and keeps that shape, so the
  // side bar is closed before it is opened, not for the picture only.
  await vscode.commands.executeCommand('workbench.action.closeAllEditors');
  await vscode.commands.executeCommand('workbench.action.closeSidebar');
  await vscode.commands.executeCommand('codevello.openWorkbench');
  await until('the workbench page', () => api.workbench.isLoaded);
  const drawn = (selector: string): Promise<number> => page<number>('readWorkbench', `doc.querySelectorAll(${JSON.stringify(selector)}).length`);
  api.workbench.useProgram(new StandIn({ now: Date.now() }));
  await until('the invented works', async () => (await page<string>('readWorkbench', "doc.querySelector('.wb-title h1')?.textContent ?? ''")) === 'shop/checkout-service' && (await drawn('.works .wk-job')) >= 8, 60_000);
  // The map as it is opened, before anything is laid over it. The pointer rests where nothing answers to it.
  await page('clickWorkbench', '.wb-title h1');
  const toTheTools = "(() => { const panel = doc.querySelector('.wb-panel'); panel.scrollTop += doc.querySelector('.map-tools').getBoundingClientRect().top - panel.getBoundingClientRect().top - 8; return true; })()";
  await page('readWorkbench', toTheTools);
  await pause(1200);
  await shot('workbench', README_WIDE);
  await page('clickWorkbench', '.map-plan');
  await until('the plans to choose from', async () => (await drawn('.menu .menu-item')) >= 2);
  await page('clickWorkbench', '.menu .menu-item');
  await until('the plan over the map', async () => (await drawn('.map-over .over-fold')) === 1 && (await drawn('.works .wk-plan')) >= 1, 20_000);
  // The stack is pressed where it is, in the page, and not where a pointer would have to find it.
  await page('readWorkbench', "(doc.querySelector('.works .wk-box.kind-stack').click(), true)");
  await until('the stack to be picked', async () => (await drawn('.works .wk-box.sel')) === 1);
  // The pointer rests where nothing answers to it, and the tools of the map are the first line.
  await page('clickWorkbench', '.wb-title h1');
  await page('readWorkbench', toTheTools);
  await pause(1200);
  await shot('plan', README_WIDE);
  console.log('  ok  readme');
}

/**
 * Not a test: pictures of the works for a person to look at, with the side bar open as one
 * works, in a small and a large window, dark and light, for a small repository, the usual
 * one and one with sixty jobs. `CODEVELLO_E2E_SHOTS=<folder> npm run test:e2e -- works`
 * writes them and says for each how small the works were shown and by how much they ran over
 * their frame. The large window wants a screen of at least 1920 by 1080 pixels.
 */
async function works(api: TestApi): Promise<void> {
  assert.ok(SHOTS, 'name a folder for the pictures in CODEVELLO_E2E_SHOTS');
  await openView(api);
  await vscode.commands.executeCommand('workbench.action.closeAllEditors');
  await vscode.commands.executeCommand('codevello.openWorkbench');
  await until('the workbench page', () => api.workbench.isLoaded);
  const drawn = (selector: string): Promise<number> => page<number>('readWorkbench', `doc.querySelectorAll(${JSON.stringify(selector)}).length`);
  const state = "(() => { const scene = doc.querySelector('.scene.fits'); return JSON.stringify({ zoom: Number(win.getComputedStyle(scene).getPropertyValue('--z')), over: [scene.scrollWidth - scene.clientWidth, scene.scrollHeight - scene.clientHeight], frame: [scene.clientWidth, scene.clientHeight], jobs: doc.querySelectorAll('.works .wk-job').length, below: Math.round(scene.getBoundingClientRect().bottom - doc.querySelector('.wb-panel').getBoundingClientRect().bottom) }); })()";
  const repositories: [string, StandInOptions, number][] = [
    ['small', { small: true }, 4],
    ['usual', {}, 5],
    ['large', { jobs: 60 }, 9],
  ];
  for (const [name, options, stages] of repositories) {
    api.workbench.useProgram(new StandIn({ now: Date.now(), ...options }));
    await until(`the works of the ${name} repository`, async () => (await drawn('.works .wk-l-stage')) === stages, 60_000);
    for (const [look, colours] of [['dark', 'Default Dark Modern'], ['light', 'Default Light Modern']] as const) {
      await theme(colours);
      for (const [width, height] of [[1280, 800], [1920, 1080]] as const) {
        // The pointer rests where nothing answers to it.
        await page('clickWorkbench', '.wb-title h1');
        await shot(`works-${name}-${width}x${height}-${look}`, { width, height, scale: 1, withoutTitle: true, sideBar: 300, say: state });
      }
    }
  }
  console.log('  ok  works');
}


/** Where the chat view stands and whether it is drawn, and the buttons of what waits in it. */
const VIEW_STATE = `(async () => {
  const scroller = doc.querySelector('.scroller');
  const end = [...doc.querySelectorAll('.approval-end')].at(-1)?.getBoundingClientRect();
  const drawn = await Promise.race([new Promise((done) => win.requestAnimationFrame(() => done(true))), new Promise((done) => setTimeout(() => done(false), 1000))]);
  return JSON.stringify({
    drawn, visible: doc.visibilityState, focus: doc.hasFocus(), density: win.devicePixelRatio,
    top: scroller?.scrollTop, height: scroller?.scrollHeight, room: scroller?.clientHeight, bottom: scroller?.getBoundingClientRect().bottom,
    end: end === undefined ? null : [end.top, end.bottom], away: doc.querySelector('.to-end')?.hidden === false,
    buttons: [...doc.querySelectorAll('.item.approval button')].map((entry) => [entry.textContent, entry.disabled]),
  });
})()`;

async function inOtherRepositories(api: TestApi): Promise<void> {
  await theme('Default Dark Modern');
  await openView(api);
  await ready(api);
  const behavior = async (): Promise<void> => {
    await vscode.commands.executeCommand('codevello.openSettings');
    await until('the page of the settings', () => page('readSettings', 'true').then(() => true, () => false));
    await page('clickSettings', '#tab-behavior');
    await saidInSettings('the list of folders', 'Always readable');
  };
  const tools: ElsewhereTools = { shot, asked, idle, lastText, behavior, project: PROJECT };
  await elsewhere(api, tools);
}

export async function run(): Promise<void> {
  const scenarios: Record<string, (api: TestApi) => Promise<void>> = { turn, changes, settings, chats, several, elsewhere: inOtherRepositories, untrusted, noFolder, readme, works, older, gitlab: () => gitlab({ until, shot, theme, key: (name) => page('press', name), click: (selector) => page('clickWindow', selector) }), workbench: (api) => workbench(api, { until, shot, theme, key: (name) => page('press', name), project: PROJECT, click: (selector) => page('clickWorkbench', selector), hold: (selector) => page('holdWorkbench', selector), release: () => page('release', ''), read: (expression) => page('readWorkbench', expression), sized: (size, expression) => page('measureWorkbench', JSON.stringify({ size, expression })), readChat: (expression) => page('read', expression) }), pyproject: (api) => pyproject(api, { until, shot, theme, key: (name) => page('press', name), project: PROJECT, click: (selector) => page('clickPyproject', selector), read: (expression) => page('readPyproject', expression), readWorkbench: (expression) => page('readWorkbench', expression) }) };
  // The world of the map, in an editor that can draw it and in one that cannot.
  for (const [name, drawn] of [['world', true], ['worldFlat', false]] as const) {
    scenarios[name] = async (api) => {
      await openView(api);
      await world(api, { until, shot, theme, key: (key) => page('press', key), project: PROJECT, click: (selector) => page('clickWorkbench', selector), hold: (selector) => page('holdWorkbench', selector), release: () => page('release', ''), read: (expression) => page('readWorkbench', expression), readChat: (expression) => page('read', expression) }, drawn, SHOTS !== undefined);
    };
  }
  const name = process.env['CODEVELLO_E2E_SCENARIO'] ?? 'turn';
  const scenario = scenarios[name];
  assert.ok(scenario, `unknown scenario ${name}`);
  // The program keeps its settings and its chats where this variable says. Without it, it
  // would read and write the folder of whoever runs the tests.
  const kept = process.env['CODEVELLO_CONFIG_DIR_PATH'] ?? '';
  assert.ok(kept !== '' && ASKED !== '' && dirname(kept) === dirname(ASKED), 'the program keeps its files inside the folder of this run');
  // The launcher reads this: the editor may stay open after the steps have ended.
  const result = process.env['CODEVELLO_E2E_RESULT'] ?? '';
  assert.ok(result !== '' && dirname(result) === dirname(ASKED), 'the launcher says where the result goes');
  try {
    await scenario(await extension());
  } catch (error) {
    // What was in sight when it failed says more than what was waited for.
    console.log(`  --  the view: ${await inView<string>(VIEW_STATE).catch(String)}`);
    await shot(`failed-${name}`);
    handOver(result, 'failed');
    throw error;
  }
  handOver(result, 'passed');
}
