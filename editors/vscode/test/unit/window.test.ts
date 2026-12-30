// The chats of a window with a program behind them: what happens when things come at a
// moment nobody chose. The editor and the program are stand-ins; everything between is real.

import { editor, folder, type Folder, Panel } from '../standin/editor';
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
import { ChatList } from '../../src/chat/list';
import { ChatPage } from '../../src/chat/page';
import { ChatTabs, TAB_TYPE } from '../../src/chat/tabs';
import { MAX_PROMPT_CHARS, type ToView } from '../../src/shared/messages';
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
function open(context: TestContext, kept?: (folder: Folder) => KeptChats, refused?: Readonly<Record<string, string>>, offered?: readonly string[]) {
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), 'codevello-window-')));
  const at = (name: string): string => {
    mkdirSync(join(root, name), { recursive: true });
    return join(root, name);
  };
  const [shop, storefront] = [folder(at('shop')), folder(at('storefront'), 1)] as const;
  editor.folders = [shop];
  editor.settings = { 'codevello.executablePath': programIn(at('storage'), refused, offered) };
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
    raise: () => undefined,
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
  const word = { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'word ' } };
  // One that is still under way when the window closes is answered by nobody.
  const writing = setInterval(() => void window.order({ method: 'test/tell', params: { sessionId: 's1', update: word } }).catch(() => undefined), 40);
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

test('a message that is too large for the program is back in the prompt with all it carried', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  for (const name of ['one.log', 'two.log']) {
    await chat.receive({ type: 'attachFile', name, text: 'x'.repeat(5_000_000) });
  }
  send(chat, 'What went wrong?');
  await until('the message to come back', () => chat.draft === 'What went wrong?');
  assert.deepEqual(chat.frame().attachments?.map((one) => one.name), ['one.log', 'two.log']);
  assert.equal(chat.items().some((item) => item.kind === 'user'), false, 'it was not said in the chat');
  assert.equal(chat.frame().running, false);
});

test('a prompt as long as one may be is kept whole over a restart of the window', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  await chat.receive({ type: 'draft', text: 'x'.repeat(MAX_PROMPT_CHARS), at: 1 });
  window.close();
  assert.equal(window.inMemory().chats[0]?.draft?.length, MAX_PROMPT_CHARS);
});

test('a long prompt comes back whole when its page does', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  const long = 'x'.repeat(150_000);
  await chat.receive({ type: 'draft', text: long, at: 1 });
  const told = window.page(chat);
  await chat.receive({ type: 'ready' });
  const drawn = told.findLast((message) => message.type === 'reset');
  assert.equal(drawn?.type === 'reset' ? drawn.draft?.length : undefined, long.length);
});

/** A page of the side bar, which shows one chat after another. */
function sideBar(window: Window, chat: ChatController) {
  const panel = new Panel('side', '');
  const page = new ChatPage(panel.webview as unknown as vscode.Webview, window.shop.uri as unknown as vscode.Uri, window.chats, () => undefined);
  page.show(chat);
  panel.said.fire({ type: 'ready' });
  const drawn = (): ToView[] => (panel.posted as ToView[]).filter((message) => message.type === 'reset');
  return { page, panel, drawn, says: (message: Record<string, unknown>): void => panel.said.fire(message) };
}

const kept = (key: string, more: Partial<KeptChats['chats'][number]> = {}) => (at: Folder): KeptChats['chats'][number] => ({ key, folder: at.uri.toString(), place: 'side', session: `s-${key}`, ...more });

test('a page is never told of another chat without what waits in its prompt', async (context) => {
  const window = open(context, (at) => ({ chats: [kept('c1', { draft: 'One' })(at), kept('c2', { draft: 'Two' })(at)], shown: 'c1' }));
  const [one, two] = [window.chats.byKey('c1'), window.chats.byKey('c2')] as [ChatController, ChatController];
  const side = sideBar(window, one);
  await until('the first chat', () => one.chat !== undefined);
  // It is asleep, so it is opened in the program as soon as it is shown.
  side.page.show(two);
  await until('the second chat', () => two.chat !== undefined);
  const drafts = side.drawn().map((message) => (message.type === 'reset' ? [message.frame.chat, message.draft] : []));
  assert.ok(drafts.length > 2);
  for (const [chat, draft] of drafts) {
    assert.equal(draft, chat === 'c1' ? 'One' : 'Two');
  }
});

test('an earlier word of a page that comes late does not replace a later one', async (context) => {
  const window = open(context);
  const chat = window.chats.current;
  await chat.receive({ type: 'draft', text: 'Whole', at: 9 });
  await chat.receive({ type: 'draft', text: 'Wh', at: 8 });
  assert.equal(chat.draft, 'Whole');
  window.close();
  assert.deepEqual([window.inMemory().chats[0]?.draft, window.inMemory().chats[0]?.draftAt], ['Whole', 9]);
});

test('a letter on its way when a new chat takes the place of the old one gets there', async (context) => {
  const window = open(context);
  const { key } = window.chats.current;
  const side = sideBar(window, window.chats.current);
  side.says({ type: 'draft', text: 'Half a questio', at: 1, chat: key });
  await window.chats.newChat();
  side.says({ type: 'draft', text: 'Half a question', at: 2, chat: key });
  assert.equal(window.chats.current.draft, 'Half a question');
});

test('a letter on its way when a chat moves to a tab is in the tab', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  const side = sideBar(window, chat);
  side.page.show(undefined);
  const told = window.page(chat);
  side.says({ type: 'draft', text: 'Half a question', at: 3, chat: chat.key });
  const drawn = told.findLast((message) => message.type === 'reset');
  assert.deepEqual(drawn?.type === 'reset' ? [drawn.draft, drawn.heard] : [], ['Half a question', 3]);
});

test('what is written while a message waits is still there when that message is sent', async (context) => {
  // A program that takes no message while it answers: the next one waits in the window.
  const window = open(context, undefined, undefined, []);
  const chat = await ready(window);
  send(chat, 'Go on.');
  await chat.receive({ type: 'draft', text: '', at: 1 });
  send(chat, 'And then this.');
  await chat.receive({ type: 'draft', text: 'The next thought', at: 2 });
  assert.equal(chat.frame().queued, 'And then this.');
  await window.order({ method: 'test/end', params: {} });
  await until('the message to be sent', () => chat.frame().queued === undefined);
  assert.equal(chat.draft, 'The next thought');
});

test('a message sent just as the page got another chat waits in the prompt it came from', (context) => {
  const window = open(context, (at) => ({ chats: [kept('c1')(at), kept('c2')(at)], shown: 'c1' }));
  const [one, two] = [window.chats.byKey('c1'), window.chats.byKey('c2')] as [ChatController, ChatController];
  const side = sideBar(window, one);
  side.page.show(two);
  side.says({ type: 'draft', text: '', at: 2, chat: 'c1' });
  side.says({ type: 'send', text: 'Raise the timeout.', withFile: false, withSelection: false, chat: 'c1' });
  assert.deepEqual([one.draft, two.draft], ['Raise the timeout.', '']);
  // Nor do words that were written before it came back push it out again.
  side.says({ type: 'draft', text: 'And', at: 3, chat: 'c1' });
  assert.equal(one.draft, 'And\n\nRaise the timeout.');
  // A page that wrote something the window has not heard yet is told what came back as well.
  side.page.show(one);
  const drawn = side.drawn().at(-1);
  assert.deepEqual(drawn?.type === 'reset' ? drawn.returned : [], ['Raise the timeout.']);
});

test('a new chat asked for before the program is there takes along what was written', async (context) => {
  const window = open(context);
  await window.chats.current.receive({ type: 'draft', text: 'Half a question', at: 1 });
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

test('the program learns which folders are open, before the first chat and whenever that changes', async (context) => {
  const window = open(context, undefined, undefined, ['folders']);
  await ready(window);
  const told = async (): Promise<unknown[]> => (await window.calls('_codevello/folders/set')).map((call) => call.params);
  const [shop, storefront] = [window.shop.uri.fsPath, window.storefront.uri.fsPath];
  assert.deepEqual(await told(), [{ folders: [shop] }]);
  editor.folders = [window.shop, window.storefront];
  await window.chats.foldersChanged();
  assert.deepEqual((await told()).at(-1), { folders: [shop, storefront] });
  editor.folders = [window.shop];
  await window.chats.foldersChanged();
  assert.deepEqual((await told()).at(-1), { folders: [shop] });
});

test('a program that knows nothing of open folders is not told', async (context) => {
  const window = open(context, undefined, undefined, []);
  await ready(window);
  assert.deepEqual(await window.calls('_codevello/folders/set'), []);
});

test('a window that goes leaves its chats in their tabs, for the next one to find', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  const tabs = new ChatTabs(window.shop.uri as unknown as vscode.Uri, window.chats, () => undefined);
  window.chats.use({ side: () => undefined, tab: (one, there) => tabs.set(one, there), reveal: (one, message) => tabs.reveal(one, message), raise: (one) => tabs.raise(one), inSight: () => true, inFront: (one) => tabs.inFront(one) });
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
  window.chats.use({ side: () => undefined, tab: (one, there) => tabs.set(one, there), reveal: (one, message) => tabs.reveal(one, message), raise: (one) => tabs.raise(one), inSight: () => true, inFront: (one) => tabs.inFront(one) });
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
  window.chats.use({ side: () => undefined, tab: () => undefined, reveal: (_, message) => Promise.resolve(void told.push(message)), raise: () => undefined, inSight: () => true, inFront: () => Promise.resolve(true) });
  await window.chats.show(chat);
  const asked = told[0];
  assert.ok(asked?.type === 'focus' && asked.ask !== undefined);
  assert.equal(window.chats.stillWanted(asked), asked);
  let opened = false;
  const list = window.chats.toList().then(() => (opened = true));
  window.chats.arrived(asked.ask - 1, true);
  await pause(20);
  assert.equal(opened, false, 'the page has yet to take the focus, and would take it from the list');
  window.chats.arrived(asked.ask, true);
  await pause(100);
  assert.equal(opened, false, 'the window around the page may not know yet');
  await list;
  assert.deepEqual(window.chats.stillWanted(asked), { type: 'focus', ask: undefined });
});

test('the editor gives a chat the focus only if its page could not take it, and nobody went elsewhere since', async (context) => {
  const window = open(context);
  const chat = await ready(window);
  const asks: number[] = [];
  const raised: ChatController[] = [];
  const reveal = (_: ChatController, message: ToView): Promise<void> => Promise.resolve(void asks.push(message.type === 'focus' ? (message.ask ?? 0) : 0));
  window.chats.use({ side: () => undefined, tab: () => undefined, reveal, raise: (one) => void raised.push(one), inSight: () => true, inFront: () => Promise.resolve(true) });
  await window.chats.show(chat);
  await window.chats.show(chat);
  const [older = 0, last = 0] = asks;
  window.chats.arrived(older, false);
  window.chats.arrived(last, true);
  assert.deepEqual(raised, [], 'it has the focus, or was asked for again since');
  window.chats.arrived(last, false);
  assert.deepEqual(raised, [chat]);
  await window.chats.toList();
  window.chats.arrived(last, false);
  assert.deepEqual(raised, [chat], 'a list was opened since');
});

test('the list of the chats is drawn anew once the page has the focus, since the editor would give it back to the list', async (context) => {
  const window = open(context);
  const first = await ready(window);
  send(first, 'Go on.');
  await window.chats.newChat();
  assert.notEqual(window.chats.current, first);
  const list = new ChatList(window.chats);
  context.after(() => list.dispose());
  await window.chats.settled();
  await until('both chats', () => window.chats.current.chat !== undefined);
  await pause(50);
  let draws = 0;
  list.onDidChangeTreeData(() => (draws += 1));
  let ask = 0;
  const reveal = (_: ChatController, message: ToView): Promise<void> => Promise.resolve(void (ask = message.type === 'focus' ? (message.ask ?? 0) : 0));
  window.chats.use({ side: () => undefined, tab: () => undefined, reveal, raise: () => undefined, inSight: () => true, inFront: () => Promise.resolve(true) });
  await window.chats.show(first);
  assert.equal(window.chats.current, first);
  await pause(50);
  assert.equal(draws, 0, 'the page has yet to take the focus');
  window.chats.arrived(ask, true);
  await pause(50);
  assert.equal(draws, 0, 'the window around the page may not know yet');
  await until('the list to say which chat is in front', () => draws === 1);
});

test('a chat that took its time to open leaves the focus to the list that was opened meanwhile', async (context) => {
  const window = open(context);
  await ready(window);
  send(window.chats.current, 'Go on.');
  const told: ToView[] = [];
  window.chats.use({ side: () => undefined, tab: () => undefined, reveal: (_, message) => Promise.resolve(void told.push(message)), raise: () => undefined, inSight: () => true, inFront: () => Promise.resolve(true) });
  await window.order({ method: 'test/hold', params: { what: 'session/load' } });
  const opening = window.chats.openChat('before');
  await until('the request', async () => (await window.calls('session/load')).length > 0);
  await window.chats.toList();
  await window.order({ method: 'test/release', params: { what: 'session/load' } });
  await opening;
  assert.equal(window.chats.chat, 'before');
  assert.deepEqual(told, []);
});

// ----- a window that closes while the program still owes it an answer -----

const OFFERED = ['messages', 'commands', 'fileSearch', 'modelRefresh', 'modelDiscovery', 'context', 'connectionEditing', 'retry'];
const OPTIONS = [{ id: 'model', type: 'select', category: 'model', currentValue: 'a', options: [{ value: 'a' }, { value: 'b' }] }];
const CHANGED = { sessionUpdate: 'tool_call', toolCallId: 'call-1', title: 'Change guide.md', kind: 'edit', status: 'completed', _meta: { 'codevello/change': { path: 'guide.md', additions: 1, deletions: 1, id: 'c1', undone: false } } };

const changesOf = (chat: ChatController): string => chat.items().find((item) => item.kind === 'changes')?.id ?? '';

/** What the user does that leaves the program owing an answer, by the request it is owed to. */
const OWED: Readonly<Record<string, (window: Window, chat: ChatController) => unknown>> = {
  'session/new': (window) => window.chats.newChat(),
  'session/load': (window) => window.chats.openChat('other'),
  'session/list': (_, chat) => chat.lookForRecent(),
  'session/delete': (window) => window.chats.deleteChat({ id: 'other', title: 'Other' }),
  'session/close': (window) => window.chats.close(),
  'session/prompt': (_, chat) => {
    send(chat, 'Go on.');
    // The second one waits for the program to read it, as a request of its own.
    send(chat, 'And use the port 5433.');
  },
  'session/set_config_option': (_, chat) => chat.receive({ type: 'setModel', value: 'b' }),
  '_codevello/messages/withdraw': (_, chat) => {
    send(chat, 'Go on.');
    send(chat, 'And use the port 5433.');
    return chat.receive({ type: 'withdraw', id: chat.frame().waiting?.[0]?.id ?? '' });
  },
  '_codevello/commands/list': (window) => window.chats.newChat(),
  '_codevello/commands/output': (_, chat) => chat.receive({ type: 'commandOutput', id: 'one' }),
  '_codevello/commands/stop': (_, chat) => chat.receive({ type: 'stopCommand', id: 'one' }),
  '_codevello/changes/get': (_, chat) => chat.receive({ type: 'viewChanges', id: changesOf(chat) }),
  '_codevello/changes/undo': (_, chat) => chat.receive({ type: 'undoChanges', id: changesOf(chat) }),
  '_codevello/files/search': (_, chat) => chat.receive({ type: 'searchFiles', seq: 1, query: 'guide' }),
  '_codevello/models/refresh': (_, chat) => chat.receive({ type: 'refreshModels' }),
  '_codevello/models/seen': (_, chat) => chat.receive({ type: 'modelsSeen', values: ['b'] }),
  '_codevello/context/get': (_, chat) => chat.receive({ type: 'getContext', seq: 1 }),
  '_codevello/connections/save': async (_, chat) => {
    await chat.receive({ type: 'getContext', seq: 1 });
    await chat.receive({ type: 'setWindow', seq: 2, tokens: 32_000 });
  },
};

/** Closes the window, and gives what nobody caught by then. */
async function closed(window: Window): Promise<unknown[]> {
  const uncaught: unknown[] = [];
  const note = (error: unknown): void => void uncaught.push(error);
  const others = process.listeners('unhandledRejection');
  process.removeAllListeners('unhandledRejection');
  process.on('unhandledRejection', note);
  window.close();
  await pause(30);
  process.off('unhandledRejection', note);
  others.forEach((listener) => process.on('unhandledRejection', listener));
  return uncaught;
}

test('a window that closes before the program said what it is leaves no failure behind', async (context) => {
  const window = open(context);
  window.page(window.chats.current);
  assert.deepEqual(await closed(window), []);
});

for (const [method, act] of Object.entries(OWED)) {
  test(`a window that closes while the program owes an answer to ${method} leaves no failure behind`, async (context) => {
    const window = open(context, undefined, undefined, OFFERED);
    await ready(window);
    // A chat that was told again, with a change that can be looked at and taken back.
    await window.order({ method: 'test/hold', params: { what: 'session/load' } });
    const opening = window.chats.openChat('before');
    await until('the request', async () => (await window.calls('session/load')).length > 0);
    await window.order({ method: 'test/tell', params: { sessionId: 'before', update: CHANGED } });
    await window.order({ method: 'test/release', params: { what: 'session/load' } });
    await opening;
    const chat = window.chats.current;
    await window.order({ method: 'test/tell', params: { sessionId: 'before', update: { sessionUpdate: 'config_option_update', configOptions: OPTIONS } } });
    await until('the options', () => chat.frame().model !== undefined);
    const before = (await window.calls(method)).length;

    await window.order({ method: 'test/hold', params: { what: method } });
    // As the page and the editor do it: nobody looks after what comes of it.
    void act(window, chat);
    await until('the request that is owed an answer', async () => (await window.calls(method)).length > before);
    assert.deepEqual(await closed(window), []);
  });
}
