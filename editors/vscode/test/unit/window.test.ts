// The chats of a window with a program behind them: what happens when things come at a
// moment nobody chose. The editor and the program are stand-ins; everything between is real.

import { editor, folder, type Folder, type Panel } from '../standin/editor';
import { type Call, type Order, programIn } from '../standin/program';
import assert from 'node:assert/strict';
import type { ChildProcess } from 'node:child_process';
import { subscribe, unsubscribe } from 'node:diagnostics_channel';
import { mkdirSync, mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { type TestContext, test } from 'node:test';
import type * as vscode from 'vscode';
import { Chats, type Surfaces } from '../../src/chat/chats';
import type { ChatController } from '../../src/chat/controller';
import type { DiffDocuments } from '../../src/chat/diffs';
import { ChatTabs, TAB_TYPE } from '../../src/chat/tabs';
import type { ToView } from '../../src/shared/messages';
import type { KeptChats } from '../../src/shared/openChats';

const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

async function until<T>(what: string, probe: () => T | undefined | false | Promise<T | undefined | false>): Promise<T> {
  const end = Date.now() + 10_000;
  for (;;) {
    const found = await probe();
    if (found !== undefined && found !== false) {
      return found;
    }
    assert.ok(Date.now() < end, `timed out waiting for ${what}`);
    await pause(5);
  }
}

/** Follows every program that is started from here on, and waits until the last one has ended. */
function programs(): { ended(): Promise<void> } {
  const running: Promise<void>[] = [];
  const started = (message: unknown): void => {
    const { process: child } = message as { process: ChildProcess };
    running.push(new Promise((done) => child.once('exit', () => done())));
  };
  subscribe('child_process', started);
  return {
    ended: async () => {
      unsubscribe('child_process', started);
      await Promise.all(running);
    },
  };
}

const KEPT = 'codevello.openChats';

/** A window on these folders, with what it kept from before. */
function open(context: TestContext, kept?: (folder: Folder) => KeptChats, refused?: Readonly<Record<string, string>>) {
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), 'codevello-window-')));
  const at = (name: string): string => {
    mkdirSync(join(root, name), { recursive: true });
    return join(root, name);
  };
  const [shop, storefront] = [folder(at('shop')), folder(at('storefront'), 1)] as const;
  editor.folders = [shop];
  editor.settings = { 'codevello.executablePath': programIn(at('storage'), refused) };
  editor.panels = [];
  const started = programs();
  const memory = new Map<string, unknown>(kept === undefined ? [] : [[KEPT, kept(shop)]]);
  const warned: string[] = [];
  const pages = new Map<ChatController, ToView[]>();
  const chats = new Chats(
    {
      extensionDir: root,
      storageDir: at('storage'),
      version: '0.0.0',
      log: () => undefined,
      showLog: () => undefined,
      confirm: () => Promise.resolve(true),
      warn: (message) => void warned.push(message),
      previousChats: () => undefined,
      settings: () => undefined,
      preview: () => false,
      workbench: () => undefined,
    },
    {} as unknown as DiffDocuments,
    { get: (key: string) => memory.get(key), update: (key: string, value: unknown) => Promise.resolve(void memory.set(key, value)), keys: () => [...memory.keys()] } as vscode.Memento,
  );
  const surfaces: Surfaces = {
    side: () => undefined,
    tab: () => undefined,
    reveal: () => Promise.resolve(),
    inSight: () => true,
    inFront: () => Promise.resolve(true),
  };
  chats.use(surfaces);
  let closed = false;
  const close = (): void => {
    if (!closed) {
      closed = true;
      chats.dispose();
    }
  };
  context.after(async () => {
    close();
    // The program works in this folder, and Windows removes no folder somebody works in.
    await started.ended();
    rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  });
  const order = (asked: Order): Promise<unknown> => chats.call(asked.method, asked.params, false);
  const calls = async (method: string): Promise<Call[]> => ((await order({ method: 'test/calls', params: {} })) as { calls: Call[] }).calls.filter((call) => call.method === method);
  /** Shows a chat on a page, and gives what that page is told. */
  const page = (chat: ChatController): ToView[] => {
    const told: ToView[] = [];
    pages.set(chat, told);
    chat.attach((message) => void told.push(message));
    return told;
  };
  const inMemory = (): KeptChats => (memory.get(KEPT) as KeptChats | undefined) ?? { chats: [] };
  return { chats, shop, storefront, warned, order, calls, page, close, inMemory };
}

type Window = ReturnType<typeof open>;

async function ready(window: Window): Promise<ChatController> {
  window.page(window.chats.current);
  await until('a chat', () => window.chats.current.chat !== undefined);
  return window.chats.current;
}

const send = (chat: ChatController, text: string): void => void chat.receive({ type: 'send', text, withFile: false, withSelection: false });
const problem = { severity: 'error', message: 'Type error', file: 'a.ts', line: 1, column: 1 } as const;

test('a chat that is closed while the program opens it is closed there too', async (context) => {
  const window = open(context);
  await ready(window);
  send(window.chats.current, 'Go on.');
  await window.order({ method: 'test/hold', params: { what: 'session/new' } });
  void window.chats.newChat();
  await until('the request', async () => (await window.calls('session/new')).length === 2);
  await window.chats.close();
  await window.order({ method: 'test/release', params: { what: 'session/new' } });
  await until('the chat nobody has to be closed', async () => (await window.calls('session/close')).some((call) => call.params['sessionId'] === 's2'));
});

test('a chat that is closed while it is loaded holds no place in the program, and no new one takes it', async (context) => {
  const window = open(context, (shop) => ({
    chats: [
      { key: 'c1', folder: shop.uri.toString(), place: 'side', session: 'one', title: 'One' },
      { key: 'c2', folder: shop.uri.toString(), place: 'side', session: 'two', title: 'Two' },
    ],
    shown: 'c1',
  }));
  await ready(window);
  await window.order({ method: 'test/hold', params: { what: 'session/load' } });
  const two = window.chats.byKey('c2');
  assert.ok(two);
  const waking = two.wake();
  await until('the request', async () => (await window.calls('session/load')).length === 2);
  await window.chats.close(two);
  await waking;
  assert.deepEqual((await window.calls('session/close')).map((call) => call.params['sessionId']), ['two']);
  await two.wake();
  assert.equal((await window.calls('session/new')).length, 0);
  assert.equal((await window.calls('session/load')).length, 2);
});

test('the task of a chat that is closed before it was open is not sent', async (context) => {
  const window = open(context);
  await ready(window);
  send(window.chats.current, 'Go on.');
  await window.order({ method: 'test/hold', params: { what: 'session/new' } });
  const opened = window.chats.openWith({ title: 'Add lint', prompt: 'Do: add lint', send: true });
  await until('the request', async () => (await window.calls('session/new')).length === 2);
  await window.chats.close();
  await window.order({ method: 'test/release', params: { what: 'session/new' } });
  assert.equal(await opened, undefined, 'nothing works on it, and that is said');
  await pause(50);
  assert.deepEqual((await window.calls('session/prompt')).map((call) => call.params['sessionId']), ['s1']);
});

test('a task the program opens no chat for waits in the prompt, and is not said to be at work', async (context) => {
  const window = open(context);
  await ready(window);
  send(window.chats.current, 'Go on.');
  await window.order({ method: 'test/refuse', params: { what: 'session/new', reason: 'storage' } });
  const opened = await window.chats.openWith({ title: 'Add lint', prompt: 'Do: add lint', send: true });
  assert.ok(opened !== undefined);
  assert.equal(opened.sent, false);
  assert.equal(window.chats.byKey(opened.key)?.draft, 'Do: add lint');
});

test('a task is sent as it was read: nothing that waited at the prompt goes along', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  chat.hand([problem]);
  const opened = await window.chats.openWith({ title: 'Add lint', prompt: 'Do: add lint', send: true });
  assert.equal(opened?.sent, true);
  const [prompt] = await until('the task', async () => {
    const found = await window.calls('session/prompt');
    return found.length > 0 ? found : undefined;
  });
  assert.deepEqual(prompt?.params['prompt'], [{ type: 'text', text: 'Do: add lint' }]);
});

test('a chat that was open elsewhere when the window came back can be opened once it is free', async (context) => {
  const window = open(context, (shop) => ({ chats: [{ key: 'c1', folder: shop.uri.toString(), place: 'side', session: 'before', title: 'Fix the build' }] }), { 'session/load': 'in_use' });
  await ready(window);
  assert.equal(window.chats.chat, 's1', 'a new chat stands in for it');
  await window.order({ method: 'test/refuse', params: { what: 'session/load' } });
  await window.chats.openChat('before');
  assert.equal(window.chats.chat, 'before');
});

test('a chat asked for twice is opened once', async (context) => {
  const window = open(context);
  await ready(window);
  send(window.chats.current, 'Go on.');
  await window.order({ method: 'test/hold', params: { what: 'session/load' } });
  const both = [window.chats.openChat('before'), window.chats.openChat('before')];
  await until('the request', async () => (await window.calls('session/load')).length > 0);
  await pause(50);
  await window.order({ method: 'test/release', params: { what: 'session/load' } });
  await Promise.all(both);
  assert.equal((await window.calls('session/load')).length, 1);
  assert.equal(window.chats.count, 2);
  assert.equal(window.chats.chat, 'before');
});

test('a chat the program has no room for stays the chat it was', async (context) => {
  const window = open(context, (shop) => ({
    chats: [
      { key: 'c1', folder: shop.uri.toString(), place: 'side', session: 'one', title: 'One' },
      { key: 'c2', folder: shop.uri.toString(), place: 'side', session: 'two', title: 'Two' },
    ],
    shown: 'c1',
  }));
  await ready(window);
  await window.order({ method: 'test/refuse', params: { what: 'session/load', reason: 'too_many_chats' } });
  await window.order({ method: 'test/refuse', params: { what: 'session/new', reason: 'too_many_chats' } });
  const two = window.chats.byKey('c2');
  assert.ok(two);
  await two.wake();
  assert.equal(two.savedChat, 'two');
  await window.order({ method: 'test/refuse', params: { what: 'session/load' } });
  await two.receive({ type: 'command', name: 'restart' });
  assert.equal(two.chat, 'two', 'once there is room, it is opened');
});

test('what is open is written down while an answer is written, too', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  send(chat, 'Go on.');
  const writing = setInterval(() => void window.order({ method: 'test/tell', params: { sessionId: 's1', update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'word ' } } } }), 40);
  // Not in a hook: one that fails takes those after it along, and this would run for ever.
  await pause(1200).finally(() => clearInterval(writing));
  assert.equal(window.inMemory().chats[0]?.session, 's1');
});

test('a message nobody read is kept when the window goes', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  send(chat, 'Go on.');
  send(chat, 'And use the port 5433.');
  assert.equal(chat.frame().waiting?.length, 1);
  window.close();
  assert.equal(window.inMemory().chats[0]?.draft, 'And use the port 5433.');
});

test('a long prompt comes back whole when its page does', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  const long = 'x'.repeat(150_000);
  await chat.receive({ type: 'draft', text: long });
  const told = window.page(chat);
  await chat.receive({ type: 'ready' });
  const drawn = told.findLast((message) => message.type === 'reset');
  assert.equal(drawn?.type === 'reset' ? drawn.draft?.length : undefined, long.length);
});

test('a new chat asked for before the program is there takes along what was written', async (context) => {
  const window = open(context);
  await window.chats.current.receive({ type: 'draft', text: 'Half a question' });
  await window.chats.newChat();
  assert.equal(window.chats.count, 1);
  assert.equal(window.chats.current.draft, 'Half a question');
});

test('a folder that is added ends no answer, and one that leaves takes its chats along', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  send(chat, 'Go on.');
  const program = window.chats.programId;
  editor.folders = [window.shop, window.storefront];
  await window.chats.foldersChanged();
  assert.equal(window.chats.programId, program);
  assert.equal(chat.frame().running, true);
  await window.chats.newChat(window.storefront as unknown as vscode.WorkspaceFolder);
  assert.equal(window.chats.count, 2);
  editor.folders = [window.storefront];
  await window.chats.foldersChanged();
  assert.deepEqual(window.chats.list().map((one) => one.project), ['storefront']);
  assert.equal((await window.calls('session/close')).length, 1);
});

test('a window that goes leaves its chats in their tabs, for the next one to find', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  const tabs = new ChatTabs(window.shop.uri as unknown as vscode.Uri, window.chats, () => undefined);
  window.chats.use({ side: () => undefined, tab: (one, there) => tabs.set(one, there), reveal: (one, message) => tabs.reveal(one, message), inSight: () => true, inFront: (one) => tabs.inFront(one) });
  await window.chats.toTab(chat);
  const panel = editor.panels.find((one) => one.viewType === TAB_TYPE) as Panel;
  // As the editor does it: what the extension registered goes first, in the order it was registered.
  tabs.dispose();
  window.close();
  assert.equal(window.inMemory().chats[0]?.place, 'tab');
  assert.equal(panel.disposed, false, 'the editor keeps the tab for the window that comes next');
});

test('only the tab of the chat is moved to a window of its own, once it is in front', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  const tabs = new ChatTabs(window.shop.uri as unknown as vscode.Uri, window.chats, () => undefined);
  context.after(() => tabs.dispose());
  window.chats.use({ side: () => undefined, tab: (one, there) => tabs.set(one, there), reveal: (one, message) => tabs.reveal(one, message), inSight: () => true, inFront: (one) => tabs.inFront(one) });
  await window.chats.toTab(chat);
  const panel = editor.panels.find((one) => one.viewType === TAB_TYPE) as Panel;
  const moves = (): number => editor.commands.filter(([name]) => name === 'workbench.action.moveEditorToNewWindow').length;
  // The editor says a moment later that the tab came to the front; until then a file is there.
  panel.active = false;
  panel.reveal = () => undefined;
  const moving = window.chats.toWindow(chat);
  await pause(20);
  assert.equal(moves(), 0);
  panel.active = true;
  panel.moved.fire();
  await moving;
  assert.equal(moves(), 1);
});

test('a list opens once the page has the focus, and a chat that has not taken it by then does not any more', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  const told: ToView[] = [];
  window.chats.use({ side: () => undefined, tab: () => undefined, reveal: (_, message) => Promise.resolve(void told.push(message)), inSight: () => true, inFront: () => Promise.resolve(true) });
  await window.chats.show(chat);
  const asked = told[0];
  assert.ok(asked?.type === 'focus' && asked.ask !== undefined);
  assert.equal(window.chats.stillWanted(asked), asked);
  let opened = false;
  const list = window.chats.toList().then(() => (opened = true));
  window.chats.arrived(asked.ask - 1);
  await pause(20);
  assert.equal(opened, false, 'the page has yet to take the focus, and would take it from the list');
  window.chats.arrived(asked.ask);
  await pause(100);
  assert.equal(opened, false, 'the window around the page may not know yet');
  await list;
  assert.deepEqual(window.chats.stillWanted(asked), { type: 'focus', ask: undefined });
});

test('a chat that took its time to open leaves the focus to the list that was opened meanwhile', async (context) => {
  const window = open(context);
  await ready(window);
  send(window.chats.current, 'Go on.');
  const told: ToView[] = [];
  window.chats.use({ side: () => undefined, tab: () => undefined, reveal: (_, message) => Promise.resolve(void told.push(message)), inSight: () => true, inFront: () => Promise.resolve(true) });
  await window.order({ method: 'test/hold', params: { what: 'session/load' } });
  const opening = window.chats.openChat('before');
  await until('the request', async () => (await window.calls('session/load')).length > 0);
  await window.chats.toList();
  await window.order({ method: 'test/release', params: { what: 'session/load' } });
  await opening;
  assert.equal(window.chats.chat, 'before');
  assert.deepEqual(told, []);
});
