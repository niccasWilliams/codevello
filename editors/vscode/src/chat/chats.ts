// The chats of a window: which are open, where each is shown, and the one program they
// all talk to.
//
// Several chats run side by side. Looking at another one changes what is shown and nothing
// else: an answer goes on, commands in the background stay, an approval waits. A chat ends
// when it is closed, and it is asked first if something still goes on in it. What is here
// decides nothing about a conversation; how many chats may be open or answer at once is
// the program's call.

import * as vscode from 'vscode';
import { type ChatLimits, commandNames, EXTENSION_PREFIX, record, refusal, sameFile, text, toolContent } from '../agent/protocol';
import { ConnectionClosed, ErrorCode, RpcError } from '../agent/rpc';
import { type ChatEntry, refused, shownTitle } from '../shared/chats';
import type { FromView, ToView } from '../shared/messages';
import type { Frame, Item, SettingsSection } from '../shared/model';
import { type ChatSummary, closingQuestion, described, type KeptChat, keptChats, MAX_KEPT_DRAFT_CHARS, MAX_NAME_CHARS, type Place, worthKeeping } from '../shared/openChats';
import type { Problem } from '../shared/problems';
import { withoutSigns } from '../shared/untrusted';
import type { ActionRequest } from '../shared/workbench';
import type { WorkbenchPart } from '../shared/workbenchMessages';
import { Agent, type AgentHost, type Ended, type Told } from './agent';
import { ChatController, type Host } from './controller';
import type { DiffDocuments } from './diffs';

/** A program that ends again this soon after it was started again is not started a third time. */
const REVIVE_PAUSE_MS = 60_000;
/** Where the window keeps its open chats: their names, places and unsent prompts, never what was said. */
const OPEN_CHATS = 'codevello.openChats';
/** Where a window of before kept the one chat of each folder. */
const LAST_CHATS = 'codevello.lastChats';
/** How long the window waits for more changes before it writes down what is open. */
const KEEP_MS = 400;

/** What the chats need of the window around them. */
export interface ChatsHost extends AgentHost {
  showLog(): void;
  confirm(message: string, detail: string, action: string): Promise<boolean>;
  warn(message: string): void;
  previousChats(): void;
  settings(section?: SettingsSection): void;
  preview(action: ActionRequest): boolean;
  workbench(part: WorkbenchPart | undefined, act: 'next' | 'close' | undefined): void;
}

/** The places a chat is shown in: the view in the side bar, and tabs of the editor. */
export interface Surfaces {
  /** The side bar shows this chat from here on, or says that none is there. */
  side(chat: ChatController | undefined): void;
  /** Opens a tab for a chat, or closes the one it has. */
  tab(chat: ChatController, open: boolean): void;
  /** Brings the place of a chat to the front, without the focus, and tells its page something that must not be lost. */
  reveal(chat: ChatController, message: ToView): Promise<void>;
  /** Gives the place of a chat the focus, for a page that cannot take it: its window is not in front. */
  raise(chat: ChatController): void;
  /** Whether the page of a chat is in front of the user right now. */
  inSight(chat: ChatController): boolean;
  /** Whether the tab of a chat is what the editor's commands act on, once it had a moment to get there. */
  inFront(chat: ChatController): Promise<boolean>;
}

/** What the page of a chat is told when it comes to the front. */
type Shown = Extract<ToView, { type: 'focus' | 'compose' }>;

/** How long a list waits for a page to take the focus. One that is not there by then gets none. */
const ARRIVAL_MS = 1000;

/** How long the window may take to learn that a page has the focus. The editor itself looks every 250 ms. */
const SETTLED_MS = 250;

/** A chat that begins with a task: what the workbench hands over when it asks for one. */
export interface ChatTask {
  /** What the chat is called while it is open. Among the earlier chats it has the name the program gives it. */
  readonly title?: string;
  readonly prompt: string;
  /** Files that go with the first message. */
  readonly attachments?: readonly vscode.Uri[];
  /**
   * `true` sends the message at once: the press that asked for the chat was the user's
   * word. Otherwise it waits in the prompt, to be read, changed and sent.
   */
  readonly send?: boolean;
  /** The folder to work in; by default the one of the chat the user last looked at. */
  readonly folder?: vscode.WorkspaceFolder;
  readonly place?: Place;
}

/** What became of a chat that was to begin with a task. */
export interface Opened {
  /** What the chat is called here. */
  readonly key: string;
  /** Its message was sent; otherwise it waits in the prompt. */
  readonly sent: boolean;
}

function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function projectFolders(): vscode.WorkspaceFolder[] {
  return (vscode.workspace.workspaceFolders ?? []).filter((folder) => folder.uri.scheme === 'file');
}

function workspaceFolder(): vscode.WorkspaceFolder | undefined {
  const folders = projectFolders();
  const active = vscode.window.activeTextEditor?.document.uri;
  const ofEditor = active === undefined ? undefined : vscode.workspace.getWorkspaceFolder(active);
  return folders.find((folder) => folder === ofEditor) ?? folders[0];
}

export class Chats implements vscode.Disposable {
  private readonly agent: Agent;
  private open: ChatController[] = [];
  /** The chat the side bar shows. None while every chat is in a tab. */
  private sideChat: ChatController | undefined;
  /** The chat the user last looked at or wrote in: what a command without a chat is about. */
  private last: ChatController;
  private surfaces: Surfaces | undefined;
  private nextKey = 1;
  /** When each chat was last brought to the front, to know which one comes next. */
  private readonly used = new Map<ChatController, number>();
  private clock = 0;
  /** Commands the program named for a session nobody here knows yet. */
  private readonly early = new Map<string, string[]>();
  /** The chat the user went to last, until its page has the focus or a list was opened. */
  private going: { readonly chat: ChatController; readonly ask: number; readonly there: Promise<void>; readonly arrived: () => void; over: boolean } | undefined;
  private wentTo = 0;
  /** How many lists were opened, to see whether one was since. */
  private lists = 0;
  /** The saved chats that are being opened, by their session. */
  private readonly coming = new Map<string, Promise<void>>();
  /** The chats that were open in the program when it went. */
  private awake = new Set<ChatController>();
  private revivedAt = 0;
  private asked = false;
  private keepTimer: NodeJS.Timeout | undefined;
  private kept = '';
  private readonly changed = new vscode.EventEmitter<void>();
  /** Fires after every change of any chat and of what is open; tests wait on it. */
  readonly onDidChange = this.changed.event;
  readonly onDidTell: vscode.Event<Told>;

  constructor(
    private readonly host: ChatsHost,
    private readonly diffs: DiffDocuments,
    private readonly memory: vscode.Memento,
  ) {
    this.agent = new Agent(host, {
      asks: (method, params) => this.asks(method, params),
      tells: (method, params) => this.tells(method, params),
      gone: () => this.gone(),
      ended: (ended) => this.ended(ended),
      changed: () => this.refreshAll(),
    });
    this.onDidTell = this.agent.onDidTell;
    this.last = this.restore();
  }

  // ----- what is open -----

  private readonly chatHost: Host = {
    log: (line) => this.host.log(line),
    showLog: () => this.host.showLog(),
    confirm: (message, detail, action) => this.host.confirm(message, detail, action),
    warn: (message) => this.host.warn(message),
    previousChats: () => this.host.previousChats(),
    settings: (section) => this.host.settings(section),
    preview: (action) => this.host.preview(action),
    workbench: (part, act) => this.host.workbench(part, act),
    newChat: (folder) => void this.newChat(folder),
    openChat: (id) => void this.openChat(id),
    restart: () => void this.start(),
    wanted: () => {
      if (!this.asked) {
        void this.start();
      }
    },
    arrange: (what, chat) => {
      if (what === 'openChats') {
        void this.pick();
      } else {
        void (what === 'toTab' ? this.toTab(chat) : this.toSide(chat));
      }
    },
    changed: () => this.noteChange(),
    count: () => this.open.length,
    titleOf: (session) => {
      const chat = this.open.find((candidate) => candidate.chat === session);
      return chat?.summary(false).title;
    },
    early: (session) => {
      const commands = this.early.get(session);
      this.early.delete(session);
      return commands;
    },
  };

  private create(folder: vscode.WorkspaceFolder | undefined, kept: Partial<KeptChat> = {}): ChatController {
    const key = kept.key ?? `c${this.nextKey++}`;
    const chat = new ChatController(key, this.agent, this.chatHost, this.diffs, folder, kept);
    this.open.push(chat);
    return chat;
  }

  /** The chats the window kept, as they were: asleep until somebody looks at one. */
  private restore(): ChatController {
    const folders = projectFolders();
    const kept = keptChats(this.memory.get<unknown>(OPEN_CHATS));
    for (const chat of kept.chats) {
      const folder = folders.find((candidate) => candidate.uri.toString() === chat.folder);
      if (folder !== undefined) {
        this.create(folder, chat);
      }
    }
    const numbers = this.open.map((chat) => Number(/^c(\d+)$/.exec(chat.key)?.[1] ?? 0));
    this.nextKey = Math.max(0, ...numbers) + 1;
    if (this.open.length === 0) {
      const folder = workspaceFolder();
      const before = this.memory.get<Record<string, unknown>>(LAST_CHATS);
      const session = folder === undefined ? undefined : text(record(before)[folder.uri.toString()]);
      this.create(folder, session === undefined ? {} : { session });
    }
    const inSide = this.open.filter((chat) => chat.place === 'side');
    this.sideChat = inSide.find((chat) => chat.key === kept.shown) ?? inSide[0];
    return this.sideChat ?? this.open[0] ?? this.create(workspaceFolder());
  }

  /**
   * Writes down what is open, a moment after something changed: a prompt is written key by
   * key. Later changes do not put it off, or an answer that goes on would do so to its end.
   */
  private keep(): void {
    this.keepTimer ??= setTimeout(() => this.keepNow(), KEEP_MS);
  }

  private keepNow(): void {
    clearTimeout(this.keepTimer);
    this.keepTimer = undefined;
    const chats = this.open.flatMap((chat): KeptChat[] => {
      if (chat.folder === undefined) {
        return [];
      }
      const [session, title, name, draft] = [chat.savedChat, chat.chatTitle, chat.givenName, chat.draft];
      const entry: KeptChat = {
        key: chat.key,
        folder: chat.folder.uri.toString(),
        place: chat.place,
        ...(session === undefined ? {} : { session }),
        ...(title === undefined ? {} : { title }),
        ...(name === undefined ? {} : { name }),
        ...(draft.trim() === '' ? {} : { draft: draft.slice(0, MAX_KEPT_DRAFT_CHARS) }),
        // Of one that is cut the page may still have the whole: then that is the later word.
        ...(chat.draftAt === 0 ? {} : { draftAt: draft.length > MAX_KEPT_DRAFT_CHARS ? chat.draftAt - 1 : chat.draftAt }),
      };
      // An empty chat is worth a place only where it is the one in sight.
      return worthKeeping(entry) || chat === this.sideChat || chat.place === 'tab' ? [entry] : [];
    });
    const state = { chats, ...(this.sideChat === undefined ? {} : { shown: this.sideChat.key }) };
    const written = JSON.stringify(state);
    if (written !== this.kept) {
      this.kept = written;
      void this.memory.update(OPEN_CHATS, state);
    }
  }

  private noteChange(): void {
    this.changed.fire();
    this.keep();
  }

  private refreshAll(): void {
    for (const chat of this.open) {
      chat.refresh();
    }
    this.noteChange();
  }

  /** The places chats are shown in, which need the chats to exist first. */
  use(surfaces: Surfaces): void {
    this.surfaces = surfaces;
  }

  /** The chat the user last looked at. */
  get current(): ChatController {
    return this.last;
  }

  /** The chat the side bar shows, if it shows one. */
  get side(): ChatController | undefined {
    return this.sideChat;
  }

  byKey(key: string): ChatController | undefined {
    return this.open.find((chat) => chat.key === key);
  }

  /** Every open chat in a few facts, in the order they were opened: a row keeps its place. */
  list(): ChatSummary[] {
    return this.open.map((chat) => chat.summary(chat === this.last));
  }

  /** How many chats are open. */
  get count(): number {
    return this.open.length;
  }

  /** Whether the folders of the open chats differ, so that a chat is named with its project. */
  get severalProjects(): boolean {
    return new Set(this.open.map((chat) => chat.folder?.uri.toString())).size > 1;
  }

  /** The user looks at this chat or does something in it. */
  touched(chat: ChatController): void {
    this.used.set(chat, ++this.clock);
    if (this.last !== chat && this.open.includes(chat)) {
      this.last = chat;
      this.noteChange();
    }
  }

  /** The chat of the side bar that was looked at last, other than `but`. */
  private nextInSide(but?: ChatController): ChatController | undefined {
    return this.open
      .filter((chat) => chat.place === 'side' && chat !== but)
      .sort((a, b) => (this.used.get(b) ?? 0) - (this.used.get(a) ?? 0))[0];
  }

  // ----- the program -----

  /** Whether the program was asked for in this window; before that, nothing is restarted. */
  get wasStarted(): boolean {
    return this.asked;
  }

  /**
   * Starts the program, again if it runs, and opens in it the chats that are in sight. The
   * others are opened when somebody looks at them: a window with many chats starts as fast
   * as one with a single chat. `revived` is said in the chats that were open when the
   * program ended by itself.
   */
  async start(revived?: string): Promise<void> {
    this.asked = true;
    this.settleFolders();
    if (this.last.folder === undefined) {
      this.agent.stop();
      return this.refreshAll();
    }
    if (!(await this.agent.start())) {
      return;
    }
    this.tellFolders();
    const awake = this.awake;
    this.awake = new Set();
    for (const chat of awake) {
      if (revived !== undefined) {
        chat.revived(revived);
      }
    }
    await this.wakeInSight();
  }

  private async wakeInSight(): Promise<void> {
    await Promise.all(this.open.filter((chat) => chat.attachedToView || chat === this.last).map((chat) => chat.wake()));
  }

  /**
   * Folders came to the workspace or left it. The program works in any folder a chat names,
   * so it goes on with every chat whose folder is still there.
   */
  async foldersChanged(): Promise<void> {
    if (!this.asked) {
      return;
    }
    if (!this.agent.greeted) {
      return this.start();
    }
    this.settleFolders();
    if (this.last.folder === undefined) {
      this.agent.stop();
    } else {
      this.tellFolders();
    }
    this.refreshAll();
    await this.wakeInSight();
  }

  /**
   * Tells the program which folders are open here: a chat in one may read in the others
   * without a question. Sent before a chat is opened, so that it holds from the first message.
   */
  private tellFolders(): void {
    if (this.agent.offers('folders')) {
      const folders = projectFolders().map((folder) => folder.uri.fsPath);
      this.agent.request(`${EXTENSION_PREFIX}folders/set`, { folders }).catch((error: unknown) => this.host.log(`the open folders were not taken over: ${describe(error)}`));
    }
  }

  /** Lets go of chats whose folder left the workspace, and sees to it that there is a chat to show. */
  private settleFolders(): void {
    const folders = projectFolders();
    for (const chat of [...this.open]) {
      if (chat.folder === undefined ? folders.length > 0 : !folders.includes(chat.folder)) {
        this.forget(chat);
      }
    }
    if (this.open.length === 0) {
      this.sideChat = this.create(workspaceFolder());
      this.last = this.sideChat;
      this.surfaces?.side(this.sideChat);
    }
  }

  private route(session: string | undefined): ChatController | undefined {
    return session === undefined ? undefined : this.open.find((chat) => chat.owns(session));
  }

  private asks(method: string, params: unknown): Promise<unknown> {
    const chat = this.route(text(record(params)['sessionId']));
    if (chat === undefined) {
      // Asked for a chat that is not open here, it is nobody's to answer.
      return Promise.reject(new RpcError(ErrorCode.MethodNotFound, `Method not found: ${method}`));
    }
    if (method === 'session/request_permission') {
      this.tellOthers(chat, record(record(params)['toolCall']));
    }
    return chat.asks(method, params);
  }

  /**
   * A chat asks to change a file another chat waits to change too. The program says so to
   * the one that asks; the approval that was open already learns it here.
   */
  private tellOthers(asking: ChatController, call: Record<string, unknown>): void {
    const path = toolContent(call['content']).diff?.path;
    const waiting = sameFile(call).filter((other) => other.state === 'waiting');
    if (path === undefined || waiting.length === 0) {
      return;
    }
    const title = asking.summary(false).title;
    for (const other of waiting) {
      this.open.find((chat) => chat !== asking && chat.owns(other.sessionId))?.alsoAsked(path, { title, state: 'waiting' });
    }
  }

  private tells(method: string, params: unknown): void {
    const message = record(params);
    const session = text(message['sessionId']);
    const ofChat = method === 'session/update' || method === `${EXTENSION_PREFIX}messages/changed` || method === `${EXTENSION_PREFIX}commands/changed`;
    if (!ofChat) {
      if (method.startsWith(EXTENSION_PREFIX)) {
        this.agent.tell(method.slice(EXTENSION_PREFIX.length), params);
      }
      return;
    }
    const chat = this.route(session);
    if (chat !== undefined) {
      return chat.tells(method, params);
    }
    const update = record(message['update']);
    if (session !== undefined && update['sessionUpdate'] === 'available_commands_update') {
      // The program names the commands of a session right behind the answer that opened
      // it. Both may arrive together, and then this is read before the answer is taken up.
      this.early.set(session, commandNames(update));
      if (this.early.size > 16) {
        this.early.delete(this.early.keys().next().value ?? '');
      }
    }
  }

  private gone(): void {
    this.early.clear();
    for (const chat of this.open) {
      if (chat.programGone()) {
        this.awake.add(chat);
      }
    }
    this.noteChange();
  }

  private ended(ended: Ended): void {
    if (!ended.keepsChats) {
      return this.agent.failed('Codevello stopped unexpectedly', `The program ended with ${ended.how}. The conversation is lost; restart to begin a new one.`, ended.log);
    }
    // The chats are saved, so the program is started again and tells them again. Once: one
    // that keeps ending is shown as what it is.
    if (Date.now() - this.revivedAt > REVIVE_PAUSE_MS) {
      this.revivedAt = Date.now();
      this.host.log(`the program ended unexpectedly (${ended.how}); starting it again`);
      void this.start(`The program ended unexpectedly (${ended.how}).`);
      return;
    }
    const next = this.last.savedChat === undefined ? 'Restart to begin a new chat.' : 'Restart to open the chat again.';
    this.agent.failed('Codevello stopped unexpectedly', `The program ended with ${ended.how}, for the second time in a minute. ${next}`, ended.log);
  }

  dispose(): void {
    // With the program goes what it had not read yet: that is back in the prompts by the time they are kept.
    this.agent.dispose();
    this.keepNow();
    for (const chat of this.open) {
      chat.dispose();
    }
    this.changed.dispose();
  }

  // ----- several chats -----

  /** The program runs several chats at once. An older one has the chat on screen and no other. */
  get several(): boolean {
    return this.agent.offers('chats');
  }

  /** How many chats the program holds open and lets answer at once, if it says. */
  get limits(): ChatLimits | undefined {
    return this.agent.info?.chats;
  }

  /** Why no further chat can be opened right now, in the program's own numbers. */
  private full(): string | undefined {
    const limit = this.agent.info?.chats?.maxOpen;
    const inProgram = this.open.filter((chat) => chat.chat !== undefined || chat.opening).length;
    return limit !== undefined && inProgram >= limit ? `${limit} chats are open, which is the limit. Close one to open another.` : undefined;
  }

  /**
   * A new chat beside the others, which go on. One that is still empty is the new chat
   * already. With a program that holds one chat, it takes the place of the chat on screen.
   */
  async newChat(folder?: vscode.WorkspaceFolder): Promise<void> {
    const from = this.last;
    const target = folder ?? from.folder ?? workspaceFolder();
    if (!this.agent.greeted) {
      // Nothing runs: the chat that could not be had makes way, and the program is asked for again.
      const fresh = this.replace(from, target);
      await this.show(fresh);
      return this.start();
    }
    if (!this.several && from.folder === target) {
      return from.startOver();
    }
    if (from.blank && from.folder === target && from.place === 'side') {
      return this.show(from);
    }
    const full = this.several ? this.full() : undefined;
    if (full !== undefined) {
      return this.host.warn(full);
    }
    const chat = this.several ? this.create(target) : this.replace(from, target);
    const shown = this.show(chat);
    await chat.wake();
    await shown;
  }

  /** Puts a chat that was never used in the place of another, which is closed. */
  private replace(old: ChatController, folder: vscode.WorkspaceFolder | undefined): ChatController {
    // What was written and not sent is the user's, whichever chat it is sent in. The key stays
    // as well: a letter that is on its way from the page finds the chat by it.
    const fresh = this.create(folder, { key: old.key, draft: old.draft, draftAt: old.draftAt });
    this.forget(old, fresh);
    return fresh;
  }

  /**
   * Shows a saved chat: the open one it is, or opened beside the others. Where the program
   * refuses, the user is told why and the chat on screen is the one it was. Asked for a
   * second time while it is being opened, it is opened once.
   */
  openChat(id: string): Promise<void> {
    if (!this.canOpenChats) {
      return Promise.resolve();
    }
    const opening = this.coming.get(id) ?? this.openSaved(id).finally(() => this.coming.delete(id));
    this.coming.set(id, opening);
    return opening;
  }

  private async openSaved(id: string): Promise<void> {
    const open = this.open.find((chat) => chat.is(id));
    if (open !== undefined) {
      const shown = this.show(open);
      // One that was asleep since the window started is told again first.
      await open.wake();
      return shown;
    }
    const { last: from, lists } = this;
    if (!this.several || from.blank) {
      await from.become(id);
      return this.showLate(from, lists);
    }
    const full = this.full();
    if (full !== undefined) {
      return this.host.warn(full);
    }
    const chat = this.create(from.folder);
    if (await chat.become(id)) {
      return this.showLate(chat, lists);
    }
    if (this.open.includes(chat)) {
      this.forget(chat);
      // Refused: on with the one that was there.
      return this.showLate(this.last, lists);
    }
  }

  /**
   * Deletes a saved chat for good, after asking. Says whether it is gone. In place of the
   * chat on screen a new one is opened.
   */
  async deleteChat(chat: Pick<ChatEntry, 'id' | 'title'>): Promise<boolean> {
    if (!this.agent.greeted || this.agent.info?.canDeleteSessions !== true) {
      return false;
    }
    const life = this.agent.life;
    const sure = await this.host.confirm(`Delete the chat "${shownTitle(chat.title)}"?`, 'It is removed from this machine for good, for the terminal agent too.', 'Delete');
    if (!sure || life !== this.agent.life) {
      return false;
    }
    const open = this.open.find((candidate) => candidate.is(chat.id));
    if (open?.chat === chat.id) {
      await open.halt();
    }
    try {
      await this.agent.request('session/delete', { sessionId: chat.id });
    } catch (error) {
      const why = refusal(error);
      if (error instanceof ConnectionClosed) {
        return false;
      }
      if (why !== 'unknown') {
        this.host.warn(refused('deleted', why, describe(error)));
        return false;
      }
    }
    if (life !== this.agent.life) {
      return true;
    }
    if (open === undefined) {
      void this.last.lookForRecent();
    } else if (open === this.last || this.open.length === 1) {
      // The program closed it with the deletion.
      await open.fresh(false);
    } else {
      this.forget(open);
    }
    return true;
  }

  /**
   * Closes a chat: its answer and its commands end, and it stays saved. Asks first if
   * something still goes on in it. Says whether it is closed.
   */
  async close(chat: ChatController = this.last): Promise<boolean> {
    const question = closingQuestion(chat.summary(false));
    if (question !== undefined && !(await this.host.confirm(question.message, question.detail, 'Close Chat'))) {
      return false;
    }
    if (this.open.includes(chat)) {
      this.forget(chat);
    }
    return true;
  }

  /** Takes a chat out of the window. `instead` is the one to show in its place, if there is one already. */
  private forget(chat: ChatController, instead?: ChatController): void {
    chat.end();
    this.surfaces?.tab(chat, false);
    this.open = this.open.filter((candidate) => candidate !== chat);
    this.used.delete(chat);
    this.awake.delete(chat);
    chat.dispose();
    if (this.open.length === 0) {
      instead = this.create(projectFolders().find((folder) => folder === chat.folder) ?? workspaceFolder());
    }
    if (this.sideChat === chat) {
      this.sideChat = instead?.place === 'side' ? instead : this.nextInSide();
      this.surfaces?.side(this.sideChat);
    }
    if (this.last === chat) {
      this.last = instead ?? this.sideChat ?? this.open[0] ?? this.last;
    }
    this.noteChange();
  }

  /** Brings a chat to the front, where it is, with the cursor in its prompt. */
  async show(chat: ChatController, message: Shown = { type: 'focus' }): Promise<void> {
    const ask = ++this.wentTo;
    let arrived = (): void => undefined;
    const there = new Promise<void>((done) => (arrived = done));
    // Before anybody hears of the change: the list of the chats waits for the end of it.
    this.going = { chat, ask, there, arrived, over: false };
    this.put(chat);
    await this.surfaces?.reveal(chat, { ...message, ask });
  }

  /** Makes a chat the one that is looked at, and leaves the focus where it is. */
  private put(chat: ChatController): void {
    this.touched(chat);
    if (chat.place === 'side' && this.sideChat !== chat) {
      this.sideChat = chat;
      this.surfaces?.side(chat);
      this.noteChange();
    }
  }

  // ----- where the user went last: to a chat, or to a list -----
  //
  // The focus comes to a page in several steps between processes, so a page cannot tell
  // whether it is late. It is decided here: a chat that was asked for takes the focus, a list
  // opens only once that is done, and what has not begun by then does not begin any more.

  /**
   * A page took the focus. Its word can be here before the window around it knows: a list that
   * opened in between would lose the focus and close, so the news gets a moment to get there.
   * A page whose window is not in front has no focus to take. Only the editor can change that.
   */
  arrived(ask: number, focused: boolean): void {
    const going = this.going;
    if (going?.ask === ask) {
      if (!focused) {
        this.surfaces?.raise(going.chat);
      }
      setTimeout(() => {
        going.over = true;
        going.arrived();
      }, SETTLED_MS);
    }
  }

  /** The message as it holds now: a chat the user left for a list since does not take the focus. */
  stillWanted(message: ToView): ToView {
    if ((message.type !== 'focus' && message.type !== 'compose') || message.ask === undefined || message.ask === this.going?.ask) {
      return message;
    }
    return { ...message, ask: undefined };
  }

  /** Whether a page is about to take the focus. */
  get underWay(): boolean {
    return this.going?.over === false;
  }

  /** Waits until the page that was asked for last has the focus, or will not get it any more. */
  async settled(): Promise<void> {
    const going = this.going;
    if (going === undefined || going.over) {
      return;
    }
    let timer: ReturnType<typeof setTimeout> | undefined;
    await Promise.race([going.there, new Promise((done) => (timer = setTimeout(done, ARRIVAL_MS)))]);
    clearTimeout(timer);
    going.over = true;
  }

  /** To be waited for before a list of this extension opens. */
  async toList(): Promise<void> {
    this.lists += 1;
    const going = this.going;
    await this.settled();
    if (this.going === going) {
      this.going = undefined;
    }
  }

  /** Shows a chat that took its time. Whoever opened a list meanwhile keeps the list. */
  private showLate(chat: ChatController, lists: number): Promise<void> {
    if (lists === this.lists) {
      return this.show(chat);
    }
    this.put(chat);
    return Promise.resolve();
  }

  /** Moves a chat into a tab of the editor. The side bar goes on with the chat that was looked at before. */
  async toTab(chat: ChatController = this.last): Promise<void> {
    if (chat.place !== 'tab') {
      chat.place = 'tab';
      if (this.sideChat === chat) {
        chat.detach();
        this.sideChat = this.nextInSide(chat);
        this.surfaces?.side(this.sideChat);
      }
      this.surfaces?.tab(chat, true);
    }
    await this.show(chat);
    this.noteChange();
  }

  /** Moves a chat from its tab back into the side bar, and shows it there. */
  async toSide(chat: ChatController = this.last): Promise<void> {
    if (chat.place === 'tab') {
      chat.place = 'side';
      chat.detach();
      this.surfaces?.tab(chat, false);
    }
    await this.show(chat);
    this.noteChange();
  }

  /**
   * Moves a chat into a window of its own, with the editor's own way of doing that to a
   * tab: the chat is the same, and so is the program it talks to.
   */
  async toWindow(chat: ChatController = this.last): Promise<void> {
    await this.toTab(chat);
    // The command moves whatever is in front, and that must not be a file of the user's.
    if ((await this.surfaces?.inFront(chat)) === true) {
      await vscode.commands.executeCommand('workbench.action.moveEditorToNewWindow');
    }
  }

  /**
   * The tab of a chat was closed. That ends nothing: the chat is back in the side bar,
   * where it goes on, and it is shown there if nothing else is.
   */
  tabClosed(chat: ChatController): void {
    if (!this.open.includes(chat) || chat.place !== 'tab') {
      return;
    }
    chat.place = 'side';
    chat.detach();
    if (this.sideChat === undefined) {
      this.sideChat = chat;
      this.surfaces?.side(chat);
    }
    this.noteChange();
  }

  /** The editor's list of the open chats, to go to one with the keyboard from anywhere. */
  async pick(): Promise<void> {
    await this.toList();
    const several = this.severalProjects;
    const sign = { waiting: 'bell-dot', running: 'loading~spin', opening: 'loading~spin', idle: 'comment' } as const;
    const rows = this.list().map((chat) => ({
      // The list draws `$(name)` as a sign, which a title must not be able to place there.
      label: `$(${sign[chat.state]}) ${withoutSigns(chat.title)}`,
      description: withoutSigns([chat.current ? 'current chat' : '', described(chat, several)].filter((part) => part !== '').join(' \u00b7 ')),
      key: chat.key,
      state: chat.state,
    }));
    const waiting = rows.find((row) => row.state === 'waiting');
    const picker = vscode.window.createQuickPick<(typeof rows)[number]>();
    picker.title = 'Open Chats';
    picker.placeholder = 'Go to a chat';
    picker.matchOnDescription = true;
    picker.items = rows;
    if (waiting !== undefined) {
      picker.activeItems = [waiting];
    }
    picker.onDidAccept(() => {
      const chat = this.byKey(picker.selectedItems[0]?.key ?? '');
      picker.hide();
      if (chat !== undefined) {
        void this.show(chat);
      }
    });
    picker.onDidHide(() => picker.dispose());
    picker.show();
  }

  /**
   * Opens a chat with a task: a title, a prompt and what goes with it. The message waits
   * in the prompt, or is sent at once where the press that asked for it was the user's
   * word. Returns what the chat is called here and whether the message was sent, or nothing
   * if there is no chat with it.
   */
  async openWith(task: ChatTask): Promise<Opened | undefined> {
    const from = this.last;
    const folder = task.folder ?? from.folder ?? workspaceFolder();
    if (folder === undefined || !vscode.workspace.isTrusted) {
      await this.show(from);
      return undefined;
    }
    let chat = from;
    if (!(from.blank && from.folder === folder) && this.several) {
      const full = this.full();
      if (full !== undefined) {
        this.host.warn(full);
        return undefined;
      }
      chat = this.create(folder, { place: task.place ?? 'side' });
      if (chat.place === 'tab') {
        this.surfaces?.tab(chat, true);
      }
    }
    // Nothing was said in this chat, so the name of the task is its name; a chat that has one keeps it.
    const name = task.title?.replace(/\s+/g, ' ').trim().slice(0, MAX_NAME_CHARS);
    if (chat.blank && name !== undefined && name !== '') {
      chat.call(name);
    }
    const uris = task.attachments ?? [];
    if (task.send !== true) {
      // Kept with the chat, so it is there whenever its page comes up.
      chat.toPrompt(task.prompt);
      await this.show(chat);
      if (uris.length > 0) {
        await chat.receive({ type: 'attachPaths', uris: uris.map((uri) => uri.toString()) });
      }
      return { key: chat.key, sent: false };
    }
    await this.show(chat);
    await chat.wake();
    if (uris.length > 0) {
      await chat.receive({ type: 'attachPaths', uris: uris.map((uri) => uri.toString()) });
    }
    if (!this.open.includes(chat)) {
      return undefined;
    }
    // Where the program opened no chat, the message is in the prompt after this.
    void chat.receive({ type: 'send', text: task.prompt, withFile: false, withSelection: false });
    return { key: chat.key, sent: chat.going.state !== 'idle' };
  }

  /** Puts a request or mentions of files into the prompt of the chat in front. Nothing is sent. */
  compose(draft: { readonly request?: string; readonly mentions?: readonly string[] }): Promise<void> {
    return this.show(this.last, { type: 'compose', ...draft });
  }

  /** Brings the chat the user last looked at to the front. */
  focus(): Promise<void> {
    return this.show(this.last);
  }

  // ----- the chat in front, for what is not about a certain one -----

  frame(): Frame {
    return this.last.frame();
  }

  items(): readonly Item[] {
    return this.last.items();
  }

  receive(message: FromView): Promise<void> {
    return this.last.receive(message);
  }

  /** The chat in front, as the program knows it. */
  get chat(): string | undefined {
    return this.last.chat;
  }

  get chatTitle(): string | undefined {
    return this.last.chatTitle;
  }

  /** How many approvals and questions wait for the user, in all chats. */
  get waiting(): number {
    return this.open.reduce((sum, chat) => sum + chat.waiting, 0);
  }

  get project(): vscode.WorkspaceFolder | undefined {
    return this.last.folder ?? workspaceFolder();
  }

  /** Whether a chat can be had here at all; if not, the view says what is missing. */
  get usable(): boolean {
    return vscode.workspace.isTrusted && this.project !== undefined;
  }

  get greeted(): boolean {
    return this.agent.greeted;
  }

  /** The program runs and the chat in front is open, so its own methods can be called. */
  get live(): boolean {
    return this.agent.greeted && this.last.live;
  }

  get programId(): number | undefined {
    return this.agent.programId;
  }

  /** Whether the program keeps chats. An older one has a single chat per start. */
  get canOpenChats(): boolean {
    return this.agent.info?.canOpenSessions === true;
  }

  offers(extension: string): boolean {
    return this.agent.offers(extension);
  }

  /** What the program said of itself, for the page about it. */
  get about(): { name: string; version: string; extensions: readonly string[] } | undefined {
    const info = this.agent.info;
    return info === undefined ? undefined : { name: info.name, version: info.version, extensions: Object.keys(info.extensions) };
  }

  /** The saved chats of the project in front, newest first. */
  chats(pages?: number): Promise<ChatEntry[]> {
    return this.last.chats(pages);
  }

  stop(): void {
    this.last.stop();
  }

  choose(category: string, value: string): Promise<void> {
    return this.last.choose(category, value);
  }

  hand(found: readonly Problem[]): void {
    this.last.hand(found);
  }

  problemsOf(uri: vscode.Uri, diagnostics: readonly vscode.Diagnostic[]): Problem[] {
    return this.last.problemsOf(uri, diagnostics);
  }

  problemsOfProject(): Problem[] {
    return this.last.problemsOfProject();
  }

  mentionable(uris: readonly vscode.Uri[]): string[] {
    return this.last.mentionable(uris);
  }

  /** The active editor, its selection or its problems changed: every chat in a view shows them. */
  editorChanged(): void {
    for (const chat of this.open) {
      if (chat.attachedToView) {
        chat.editorChanged();
      }
    }
  }

  /** A setting the views show changed. */
  settingsChanged(): void {
    this.refreshAll();
  }

  /** A file was saved, reverted or closed: a change that waited for that goes on, in whichever chat. */
  async documentsChanged(): Promise<void> {
    await Promise.all(this.open.map((chat) => chat.documentsChanged()));
  }

  /** `chat/item`, as a diff under review names the change it shows. */
  private reviewed(reference: string): { chat: ChatController; item: string } | undefined {
    const cut = reference.indexOf('/');
    const chat = cut < 0 ? undefined : this.byKey(reference.slice(0, cut));
    return chat === undefined ? undefined : { chat, item: reference.slice(cut + 1) };
  }

  /** Whether the change a diff shows still waits for its approval. */
  waitsFor(reference: string): boolean {
    const found = this.reviewed(reference);
    return found?.chat.waitsFor(found.item) === true;
  }

  /** Answers the approval a diff shows, in the chat that asked and no other. */
  decide(reference: string, role: 'once' | 'deny'): void {
    const found = this.reviewed(reference);
    found?.chat.decide(found.item, role);
  }

  /**
   * Calls one of the program's own methods and returns its answer. Where the method is
   * about a chat, it is about the one in front.
   */
  call(method: string, params: Record<string, unknown>, withSession = true, calledOff?: AbortSignal): Promise<unknown> {
    const session = withSession ? this.last.chat : undefined;
    return this.agent.call(method, { ...params, ...(session === undefined ? {} : { sessionId: session }) }, calledOff);
  }
}
