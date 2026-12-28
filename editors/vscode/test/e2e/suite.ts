// Runs inside VS Code's extension host, against the extension as it is installed there.
// It drives the chat through the same messages the view sends, so what is tested is what
// a click does; the view itself is opened too, and has to load and report in.

import assert from 'node:assert/strict';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import * as vscode from 'vscode';
import type { TestApi } from '../../src/extension';
import type { Item } from '../../src/shared/model';
import { AFTER, ANSWERS, BEFORE, GUIDE, MODEL, PROMPTS } from './model';

type Tool = Extract<Item, { kind: 'tool' }>;

const PROJECT = process.env['CODEVELLO_E2E_PROJECT'] ?? '';
const MODEL_URL = process.env['CODEVELLO_E2E_MODEL_URL'] ?? '';
const CONFIG = join(process.env['CODEVELLO_CONFIG_DIR_PATH'] ?? '', 'config.toml');
const SHOTS = process.env['CODEVELLO_E2E_SHOTS'];
const WAIT_MS = 60_000;

const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

/** Waits until `probe` returns something, and says what was missing if it never does. */
async function until<T>(what: string, probe: () => T | undefined | false, timeout = WAIT_MS): Promise<T> {
  const end = Date.now() + timeout;
  for (;;) {
    const found = probe();
    if (found !== undefined && found !== false) {
      return found;
    }
    if (Date.now() > end) {
      throw new Error(`timed out waiting for ${what}`);
    }
    await pause(50);
  }
}

/** Asks the launcher for a picture of the window; a run without pictures skips this. */
async function shot(name: string): Promise<void> {
  if (SHOTS === undefined) {
    return;
  }
  await pause(900);
  const request = join(SHOTS, `${name}.request`);
  writeFileSync(request, '');
  await until(`the picture ${name}`, () => !existsSync(request), 20_000).catch(() => undefined);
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
  assert.deepEqual([tab.original.scheme, tab.modified.scheme], ['codevello-diff', 'codevello-diff']);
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
    allowingOnceWritesTheFile,
    stoppingEndsATurnAndTheChatGoesOn,
    theOpenFileIsOfferedAsContext,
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

export async function run(): Promise<void> {
  const scenarios: Record<string, (api: TestApi) => Promise<void>> = { turn, untrusted, noFolder };
  const name = process.env['CODEVELLO_E2E_SCENARIO'] ?? 'turn';
  const scenario = scenarios[name];
  assert.ok(scenario, `unknown scenario ${name}`);
  await scenario(await extension());
}
