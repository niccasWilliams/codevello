// One chat: the session of it in the program and what the view in front of it shows.
//
// The controller draws nothing and decides nothing. It passes what the program reports to
// the view and the user's answers back; whether something may happen is the program's call.
// The program itself, which all chats of a window share, is in `agent.ts`, and what is
// there besides this chat in `chats.ts`.

import * as path from 'node:path';
import * as vscode from 'vscode';
import {
  type BackgroundCommand,
  backgroundCommands,
  commandNames,
  contextReport,
  EXTENSION_PREFIX,
  type FileDiff,
  filePaths,
  meta,
  type QuestionForm,
  questionForm,
  reason,
  record,
  type Refusal,
  refusal,
  sameFile,
  type SelectOption,
  selectOptions,
  sessionPage,
  text,
  undoReport,
  type UsageReport,
  usageReport,
} from '../agent/protocol';
import { ConnectionClosed, ErrorCode, RpcError } from '../agent/rpc';
import type { Pending } from '../shared/attachments';
import { type ChatEntry, insteadOfLast, RECENT_CHATS, refused, shownTitle } from '../shared/chats';
import { withRequest } from '../shared/draft';
import { inlineDiff } from '../shared/inlineDiff';
import { Latest } from '../shared/latest';
import type { FromView, HostCommand, ToView } from '../shared/messages';
import type { ApprovalOutcome, AutoContext, Blocked, Change, Frame, SameFile, Select, SettingsSection, WaitingMessage } from '../shared/model';
import type { ChatState, ChatSummary, Place } from '../shared/openChats';
import { type Attached, attached, block, label, type Problem, summary } from '../shared/problems';
import { kept, undoDetail } from '../shared/undo';
import { visible } from '../shared/untrusted';
import type { ActionRequest } from '../shared/workbench';
import type { WorkbenchPart } from '../shared/workbenchMessages';
import { insertInTerminal } from '../terminal';
import type { Agent } from './agent';
import { Attachments, blocks, fileUri, type Held, waiting } from './attachments';
import type { DiffDocuments } from './diffs';
import * as editorContext from './editorContext';
import { readOpenFile, unsaved } from './openFiles';
import { problems } from './problems';
import { Transcript } from './transcript';

const DEMO_CONNECTION = 'demo::';
/** How long a stopped answer gets to end before its chat is left anyway. */
const STOP_TIMEOUT_MS = 5_000;
/** The program lists 50 chats at a time and keeps 200. */
const MAX_LIST_PAGES = 4;

/** Hands a page a message. `false` says that there is no page yet, or no more, to hear it. */
type Post = (message: ToView) => boolean | undefined;

interface Asked {
  readonly kind: 'approval' | 'question';
  resolve(result: unknown): void;
  readonly form?: QuestionForm;
  /** The ids on offer; an answer naming any other is ignored. */
  readonly choices?: ReadonlyMap<string, 'once' | 'session' | 'deny'>;
  /** The file that has to be saved, where that is what the program waits for. */
  readonly unsaved?: string;
}

/** What a chat needs of the window around it. */
export interface Host {
  log(line: string): void;
  showLog(): void;
  /** Asks before something is given up, and says whether the user went on. */
  confirm(message: string, detail: string, action: string): Promise<boolean>;
  /** Says that something asked for outside the chat did not happen. */
  warn(message: string): void;
  /** Shows the list of earlier chats. */
  previousChats(): void;
  /** Shows the settings, at one of their parts. */
  settings(section?: SettingsSection): void;
  /**
   * Shows what a change would do before anything happens: the workbench's preview, where
   * the user confirms or leaves it. Never the change itself.
   */
  preview(action: ActionRequest): boolean;
  /** What the strip above the chat asks for: the workbench, the step it offers, or to be put away. */
  workbench(part: WorkbenchPart | undefined, act: 'next' | 'close' | undefined): void;
  /** Another chat beside this one, in the folder named or in this one's. */
  newChat(folder?: vscode.WorkspaceFolder): void;
  /** Shows a saved chat: the open one it is, or opened for it. */
  openChat(id: string): void;
  /** Starts the program again, for all chats. */
  restart(): void;
  /** The program is asked for by a chat that is in sight. */
  wanted(): void;
  /** Shows the open chats to choose from, or moves this one into a tab or back into the side bar. */
  arrange(what: 'openChats' | 'toTab' | 'toSide', chat: ChatController): void;
  /** Something of this chat changed that is shown outside of it or kept by the window. */
  changed(chat: ChatController): void;
  /** How many chats are open in the window. */
  count(): number;
  /** What an open chat is called, by its session, for naming it in another one. */
  titleOf(session: string): string | undefined;
  /** The commands the program named for a session before the answer that opened it was read. */
  early(session: string): string[] | undefined;
}

/** A saved chat while the program tells it again, before it is the chat on screen. */
interface Loading {
  readonly id: string;
  readonly transcript: Transcript;
  title: string | undefined;
  usage: UsageReport | undefined;
  commands: string[];
}

/** Why the program did not open a saved chat, in its reason and in its words. */
interface Kept {
  readonly why: Refusal;
  readonly said: string;
}

interface Queued {
  readonly text: string;
  readonly withFile: boolean;
  readonly withSelection: boolean;
  readonly attachments: readonly Held[];
  readonly withoutImages: boolean;
}

/** A message sent while a turn ran, until the program says what became of it. */
interface Sent {
  readonly id: string;
  readonly text: string;
  readonly attachments: readonly Held[];
  /** What the conversation shows as sent with it. */
  readonly labels: readonly string[];
  /** It is in the conversation: the running turn read it, or it began the next one. */
  shown: boolean;
  /** The turn it began, which runs until its request is answered. */
  turn?: Turn;
}

/**
 * A turn whose answer is awaited. `over` says that its end was taken care of already: the
 * next turn began before the answer to this one was looked at.
 */
interface Turn {
  over: boolean;
}

/** The errors of a prompt that failed for its images. */
/** A message refused for one of these was read by nobody: it goes back into the prompt. */
const REFUSED_UNREAD = ['too_many_running', 'too_large'];
const IMAGE_REASONS = ['images_unsupported', 'image_refused'];

const AUTO_CONTEXT: readonly AutoContext[] = ['fileAndSelection', 'selection', 'never'];

/** What a chat that is about to be closed still has going on. */
export interface Going {
  readonly state: ChatState;
  readonly commands: number;
}

export class ChatController {
  private post: Post | undefined;
  private sessionId: string | undefined;
  /** What the program calls the chat, once something was said in it. */
  private title: string | undefined;
  /** The name a task gave this chat. It stands in front of the title the program makes from the first message. */
  private name: string | undefined;
  private loading: Loading | undefined;
  private recent: readonly ChatEntry[] = [];
  /** The saved chat to come back to, once something was said in it. */
  private saved: string | undefined;
  /** Why the program was started again while this chat was open, to be said in it. */
  private revivedBy: string | undefined;
  /** The opening that is under way, which a second one waits for. */
  private waking: Promise<void> | undefined;
  /** It was closed: whatever the program still opens for it is closed there as well. */
  private closed = false;
  /** What is written in its prompt and not sent, as the page last said. */
  private written = '';
  /** Which word of a page that was. An earlier one that comes later changes nothing. */
  private heard = 0;
  /** What came back into the prompt while no page was there to hear it: the last words of one do not have it. */
  private returned: string[] = [];
  /** Where it is shown. */
  place: Place = 'side';
  private transcript = this.emptyTranscript();
  /** What stands in the way of this chat alone. */
  private own: Blocked | undefined = { kind: 'starting' };
  private running = false;
  /** When the answer that runs was asked for. */
  private runningSince = 0;
  private options: SelectOption[] = [];
  private usage: UsageReport | undefined;
  /** The commands the session offers, such as `compact`. */
  private commands: string[] = [];
  private compacting = false;
  private readonly asked = new Map<string, Asked>();
  private nextAsk = 1;
  private context = editorContext.current();
  /** Problems to go with the next prompt, until it is sent or the user takes them out. */
  private handed: Attached | undefined;
  /** What the user sent while an answer was running. It is a prompt of its own, sent after it. */
  private queued: Queued | undefined;
  /** Messages sent while a turn ran, by the id they were sent under. */
  private readonly sent = new Map<string, Sent>();
  private nextMessage = 1;
  /** The turn in flight. A message that starts the next one takes its place. */
  private holder: Turn | undefined;
  /** Commands the model left running in this chat, as the program last listed them. */
  private background: readonly BackgroundCommand[] = [];
  private readonly commandNews = new Latest();
  /** Images and files that go with the next prompt. They stay while the view is hidden. */
  private readonly attached: Attachments = new Attachments({
    limits: () => this.agent.info?.attach,
    shown: (file) => this.shown(file),
    project: () => this.folder?.uri,
    changed: () => this.refresh(),
    scale: (images) => this.send({ type: 'scale', images }),
  });
  /** The chats in which the recommendation to compact was put away. */
  private readonly compactLater = new Set<string>();
  /** The connection the account of the context was last about. */
  private contextConnection: string | undefined;
  /** Counts prompts and new chats, so the end of an answer that was left behind changes nothing. */
  private turn = 0;
  private readonly changed = new vscode.EventEmitter<void>();
  /** Fires after every change of state; tests wait on it. */
  readonly onDidChange = this.changed.event;

  constructor(
    /** What the extension host calls this chat. The page sends it back with all the user does. */
    readonly key: string,
    private readonly agent: Agent,
    private readonly host: Host,
    private readonly diffs: DiffDocuments,
    /** The folder it works in. Without one there is no chat, and the view says so. */
    readonly folder: vscode.WorkspaceFolder | undefined,
    kept: { readonly session?: string; readonly title?: string; readonly name?: string; readonly draft?: string; readonly draftAt?: number; readonly place?: Place } = {},
  ) {
    this.saved = kept.session;
    this.title = kept.title;
    this.name = kept.name;
    this.written = kept.draft ?? '';
    this.heard = kept.draftAt ?? 0;
    this.place = kept.place ?? 'side';
  }

  /** The program while it runs and said what it is; nothing is asked of it before. */
  private get peer(): Agent | undefined {
    return this.agent.greeted ? this.agent : undefined;
  }

  /** Why there is no conversation to show: what holds for the whole window comes first. */
  private get blocked(): Blocked | undefined {
    if (!vscode.workspace.isTrusted) {
      return { kind: 'untrusted' };
    }
    if (this.folder === undefined) {
      return { kind: 'noFolder' };
    }
    return this.agent.blocked ?? this.own;
  }

  // ----- the view -----

  /**
   * A view shows this chat from here on. The program starts with the first one, not with
   * the window, and a chat is opened in it when somebody looks at it.
   */
  attach(post: Post): void {
    this.post = post;
    this.host.wanted();
    void this.wake();
  }

  /** The view that showed this chat lets go of it. A view it is no longer shown in changes nothing. */
  detach(post?: Post): void {
    if (post === undefined || post === this.post) {
      this.post = undefined;
    }
  }

  /** A view shows it, whether that view is in sight or not. */
  get attachedToView(): boolean {
    return this.post !== undefined;
  }

  /** Says whether a page was there to hear it. */
  private send(message: ToView): boolean {
    const heard = this.post !== undefined && this.post(message) !== false;
    this.changed.fire();
    this.host.changed(this);
    return heard;
  }

  private apply(changes: Change[]): void {
    if (changes.length > 0) {
      this.send({ type: 'changes', changes });
    }
  }

  private select(category: string): Select | undefined {
    const option = this.options.find((candidate) => candidate.category === category);
    return option === undefined || option.groups.length === 0 ? undefined : { current: option.current, groups: option.groups };
  }

  frame(): Frame {
    const mode = this.select('mode');
    const model = this.select('model');
    const thought = this.select('thought_level');
    const extensions = this.agent.info?.extensions ?? {};
    const live = this.sessionId !== undefined && this.blocked === undefined;
    const info = this.agent.info;
    const blocked = this.blocked;
    return {
      ...(blocked === undefined ? {} : { blocked }),
      chat: this.key,
      ...(this.place === 'tab' ? { inTab: true } : {}),
      openChats: this.host.count(),
      agent: info === undefined ? 'Codevello' : `${info.name} ${info.version}`.trim(),
      folder: this.folder?.name ?? '',
      folders: vscode.workspace.workspaceFolders?.length ?? 0,
      running: this.running,
      ...(this.running && this.runningSince > 0 ? { runningSince: this.runningSince } : {}),
      ...(this.name === undefined && this.title === undefined ? {} : { title: shownTitle(this.name ?? this.title) }),
      ...(this.compacting ? { compacting: true } : {}),
      ...(mode === undefined ? {} : { mode }),
      ...(model === undefined ? {} : { model }),
      ...(thought === undefined ? {} : { thought }),
      ...(this.usage === undefined ? {} : { usage: this.usage }),
      context: {
        ...this.context,
        ...(this.handed === undefined ? {} : { problems: { label: label(this.handed), detail: summary(this.handed) } }),
      },
      autoContext: this.autoContext(),
      ...(this.queued === undefined ? {} : { queued: this.queued.text }),
      ...(this.queued === undefined || this.queued.attachments.length === 0 ? {} : { queuedWith: this.queued.attachments.length }),
      ...(extensions['messages'] === undefined ? {} : { canAdd: true }),
      ...(this.waitingMessages().length === 0 ? {} : { waiting: this.waitingMessages() }),
      ...(this.background.length === 0 ? {} : { background: this.background }),
      ...(info?.attach === undefined ? {} : { attach: info.attach }),
      ...(this.attached.pending.length === 0 ? {} : { attachments: this.attached.pending.map(waiting) }),
      ...(this.attached.note === undefined ? {} : { attachNote: this.attached.note }),
      canSetUp: extensions['connections'] !== undefined,
      canSearchFiles: extensions['fileSearch'] !== undefined,
      canRefreshModels: live && extensions['modelRefresh'] !== undefined,
      canShowContext: live && extensions['context'] !== undefined,
      canCompact: live && this.commands.includes('compact'),
      ...(this.sessionId !== undefined && this.compactLater.has(this.sessionId) ? { compactLater: true } : {}),
      canSetWindow: live && extensions['connectionEditing'] !== undefined && extensions['context'] !== undefined && model?.current.startsWith(DEMO_CONNECTION) !== true,
      canOpenChats: this.canOpenChats,
      recent: this.recent,
      demo: model?.current.startsWith(DEMO_CONNECTION) ?? false,
    };
  }

  items(): ReturnType<Transcript['snapshot']> {
    return this.transcript.snapshot();
  }

  /** Draws what is around the conversation again: something outside this chat changed that it shows. */
  refresh(): void {
    this.send({ type: 'frame', frame: this.frame(), now: Date.now() });
  }

  /**
   * Has the page draw the chat anew. What waits in the prompt goes along every time: the page
   * may have shown another chat until now, whose prompt would be taken for the one of this.
   */
  private reset(): void {
    const { returned } = this;
    const heard = this.send({ type: 'reset', frame: this.frame(), items: this.transcript.snapshot(), now: Date.now(), draft: this.written, heard: this.heard, ...(returned.length === 0 ? {} : { returned }) });
    if (heard) {
      this.returned = [];
    }
  }

  private autoContext(): AutoContext {
    const chosen = vscode.workspace.getConfiguration('codevello').get<string>('autoContext');
    return AUTO_CONTEXT.find((known) => known === chosen) ?? 'fileAndSelection';
  }

  /** A setting the view shows changed. */
  settingsChanged(): void {
    this.refresh();
  }

  private editorContext(): typeof this.context {
    const context = editorContext.current();
    const inProject = this.folder === undefined ? 0 : this.problemsOfProject().length;
    return inProject === 0 ? context : { ...context, projectProblems: inProject };
  }

  /** The active editor, its selection or its problems changed. */
  editorChanged(): void {
    const context = this.editorContext();
    const same =
      context.file === this.context.file &&
      context.selection === this.context.selection &&
      context.fileProblems === this.context.fileProblems &&
      context.projectProblems === this.context.projectProblems;
    if (!same) {
      this.context = context;
      this.refresh();
    }
  }

  /** The folder this chat works in. */
  get project(): vscode.WorkspaceFolder | undefined {
    return this.folder;
  }

  /** Whether a chat can be had here at all; if not, the view says what is missing. */
  get usable(): boolean {
    return vscode.workspace.isTrusted && this.folder !== undefined;
  }

  /** Whether `session` is still the chat on screen, after something was waited for. */
  private isChat(session: string): boolean {
    return this.peer !== undefined && this.sessionId === session;
  }

  /** The program runs and a chat is open, so its own methods can be called. */
  get live(): boolean {
    return this.peer !== undefined && this.sessionId !== undefined && this.blocked === undefined;
  }

  /** The files among `uris` that the prompt can name: those inside the project. */
  mentionable(uris: readonly vscode.Uri[]): string[] {
    return uris
      .filter((uri) => uri.scheme === 'file')
      .map((uri) => this.shown(uri.fsPath))
      .filter((file) => !path.isAbsolute(file));
  }

  /** Whether the program keeps chats. An older one has a single chat per start. */
  get canOpenChats(): boolean {
    return this.agent.info?.canOpenSessions === true;
  }

  /** The chat on screen, as the program knows it. */
  get chat(): string | undefined {
    return this.sessionId;
  }

  /** Its title, as saved: whoever shows it spells out what would hide in it. */
  get chatTitle(): string | undefined {
    return this.title;
  }

  /** The name a task gave it, if one did. */
  get givenName(): string | undefined {
    return this.name;
  }

  /** A task names the chat it begins. */
  call(name: string | undefined): void {
    if (this.name !== name) {
      this.name = name;
      this.host.changed(this);
    }
  }

  /** The saved chat this one comes back to after a reload, once something was said in it. */
  get savedChat(): string | undefined {
    return this.saved;
  }

  /** What waits in its prompt. */
  get draft(): string {
    return this.written;
  }

  /** Which word of its page about the prompt that is; 0 before the first. */
  get draftAt(): number {
    return this.heard;
  }

  /** Whether the program tells or has told `session` to this chat. */
  owns(session: string): boolean {
    return session === this.sessionId || session === this.loading?.id;
  }

  /**
   * Whether this is the saved chat `id`, open in the program or not yet. One that stands in
   * for a chat that could not be had remembers that chat, and is not it.
   */
  is(id: string): boolean {
    return this.owns(id) || (this.sessionId === undefined && this.saved === id);
  }

  /** Nothing was said or written in it, and nothing goes on: a chat that can stand in for a new one. */
  get blank(): boolean {
    return this.saved === undefined && this.handed === undefined && this.transcript.snapshot().length === 0 && !this.running && this.written.trim() === '' && this.attached.pending.length === 0 && this.waking === undefined;
  }

  /** How many approvals and questions wait for the user. */
  get waiting(): number {
    return this.asked.size;
  }

  /** What it does right now, in one line: the step that runs, or that an answer is written. */
  private get doing(): string {
    if (this.compacting) {
      return 'Compacting the conversation';
    }
    const items = this.transcript.snapshot();
    const steps = items.filter((item) => item.kind === 'tool' && item.status === 'running');
    const last = steps.at(-1);
    if (last?.kind !== 'tool') {
      // The words of the line the chat itself shows while it works.
      const newest = items.at(-1)?.kind;
      return newest === 'thought' ? 'Thinking' : newest === 'assistant' ? 'Writing an answer' : 'Waiting for the model';
    }
    const line = Array.from(visible(last.title).replace(/\s+/g, ' ').trim());
    const what = line.length > 80 ? `${line.slice(0, 80).join('')}\u2026` : line.join('');
    return steps.length > 1 ? `${what} and ${steps.length - 1} more` : what;
  }

  /** What still goes on in it, for whoever is about to close it. */
  get going(): Going {
    const state: ChatState = this.asked.size > 0 ? 'waiting' : this.running ? 'running' : this.waking !== undefined && this.own?.kind === 'opening' ? 'opening' : 'idle';
    return { state, commands: this.background.filter((command) => command.state === 'running').length };
  }

  /** The chat in a few facts, for the list of open chats and for what points to one that waits. */
  summary(current: boolean): ChatSummary {
    const { state, commands } = this.going;
    const said = this.name !== undefined || this.title !== undefined || this.saved !== undefined || this.transcript.snapshot().length > 0;
    return {
      key: this.key,
      title: said ? shownTitle(this.name ?? this.title) : 'New chat',
      project: this.folder?.name ?? '',
      folder: this.folder?.uri.toString() ?? '',
      state,
      doing: state === 'waiting' ? this.waitingFor : state === 'running' ? this.doing : '',
      commands,
      place: this.place,
      current,
      changed: this.transcript.changedFiles(),
    };
  }

  /** What the newest of them asks, as a line for a notification. It is not the user's text. */
  get waitingFor(): string {
    const item = this.transcript.snapshot().findLast((candidate) =>
      candidate.kind === 'tool'
        ? candidate.approval !== undefined && candidate.approval.outcome === undefined
        : candidate.kind === 'question' && candidate.answer === undefined,
    );
    const asked = item?.kind === 'tool' ? item.title : item?.kind === 'question' ? item.question : '';
    const line = Array.from(visible(asked).replace(/\s+/g, ' ').trim());
    return line.length > 120 ? `${line.slice(0, 120).join('')}\u2026` : line.join('');
  }

  /** Whether the change an item shows still waits for its approval. */
  waitsFor(itemId: string): boolean {
    const item = this.transcript.snapshot().find((candidate) => candidate.id === itemId);
    return item?.kind === 'tool' && item.approval !== undefined && item.approval.outcome === undefined && this.asked.has(item.approval.requestId);
  }

  /** What the page of this chat wrote into its prompt. */
  private keepDraft(text: string, at: number): void {
    if (at < this.heard) {
      return;
    }
    this.heard = at;
    const written = this.returned.reduce(withRequest, text);
    if (written !== this.written) {
      this.written = written;
      this.host.changed(this);
    }
  }

  /** Puts text back into the prompt, for the user to send or not. It waits there while no page shows the chat. */
  toPrompt(request: string): void {
    this.written = withRequest(this.written, request);
    if (!this.send({ type: 'compose', request })) {
      this.returned.push(request);
    }
  }

  /**
   * Answers the approval of an item from outside the view, with one of the answers that
   * were offered for it. It takes the same way as an answer given in the chat.
   */
  decide(itemId: string, role: 'once' | 'deny'): void {
    const item = this.transcript.snapshot().find((candidate) => candidate.id === itemId);
    const requestId = item?.kind === 'tool' ? item.approval?.requestId : undefined;
    const offered = requestId === undefined ? undefined : this.asked.get(requestId)?.choices;
    const choice = [...(offered ?? [])].find(([, offeredRole]) => offeredRole === role)?.[0];
    if (requestId !== undefined && choice !== undefined) {
      void this.approve(requestId, choice);
    }
  }

  // ----- problems -----

  /** A path as the user knows it: relative to the project where it is inside. */
  private shown(file: string): string {
    const root = this.project?.uri.fsPath;
    if (root === undefined) {
      return file;
    }
    const relative = path.relative(root, file);
    const inside = relative !== '' && !relative.startsWith('..') && !path.isAbsolute(relative);
    return inside ? relative.replace(/\\/g, '/') : file;
  }

  problemsOf(uri: vscode.Uri, diagnostics: readonly vscode.Diagnostic[]): Problem[] {
    return problems(uri, diagnostics, (file) => this.shown(file));
  }

  /** Every problem in the project of this chat. Other folders are not the agent's to change. */
  problemsOfProject(): Problem[] {
    const root = this.project;
    return vscode.languages
      .getDiagnostics()
      .filter(([uri]) => root !== undefined && vscode.workspace.getWorkspaceFolder(uri) === root)
      .flatMap(([uri, diagnostics]) => this.problemsOf(uri, diagnostics));
  }

  /** Puts problems next to the prompt. They go with the next one the user sends. */
  hand(found: readonly Problem[]): void {
    this.handed = found.length === 0 ? undefined : attached(found);
    this.refresh();
  }

  // ----- the program -----

  private emptyTranscript(): Transcript {
    return new Transcript((file) => this.shown(file));
  }

  private block(blocked: Blocked): void {
    this.own = blocked;
    this.running = false;
    this.reset();
  }

  private fail(title: string, detail: string): void {
    this.block({ kind: 'failed', title, detail, log: [], settings: false, chatOnly: true });
  }

  /**
   * Opens the chat in the program, unless it is open there: the saved one, told again, or
   * a new one. Nothing happens while the program is not there; it comes back to this when
   * it is.
   */
  wake(): Promise<void> {
    if (this.closed || this.sessionId !== undefined || this.folder === undefined || this.peer === undefined) {
      return Promise.resolve();
    }
    this.waking ??= this.open().finally(() => {
      this.waking = undefined;
      this.host.changed(this);
    });
    return this.waking;
  }

  private async open(): Promise<void> {
    const revived = this.revivedBy;
    this.revivedBy = undefined;
    this.transcript = this.emptyTranscript();
    this.options = [];
    this.usage = undefined;
    this.commands = [];
    this.compacting = false;
    this.recent = [];
    this.block({ kind: this.saved !== undefined && this.canOpenChats ? 'opening' : 'starting' });
    try {
      await this.openLast(revived);
    } catch (error) {
      if (!(error instanceof ConnectionClosed)) {
        this.fail('The chat could not be opened', describe(error));
      }
    }
  }

  private async openSession(): Promise<void> {
    const peer = this.peer;
    const folder = this.folder;
    if (peer === undefined || folder === undefined) {
      return;
    }
    const opened = record(await peer.request('session/new', { cwd: folder.uri.fsPath, mcpServers: [] }));
    const sessionId = text(opened['sessionId']);
    if (sessionId === undefined) {
      throw new Error('The program opened no session.');
    }
    if (this.closed) {
      // Nobody else would ever close this session, or see what goes on in it.
      this.release(sessionId);
      throw new ConnectionClosed('The chat was closed.');
    }
    this.sessionId = sessionId;
    this.title = undefined;
    void this.readCommands();
    this.options = selectOptions(opened['configOptions']);
    this.commands = this.host.early(sessionId) ?? this.commands;
    this.own = undefined;
    this.reset();
    void this.findRecent();
  }

  /** Has the program close a session. The chat in it stays saved. */
  private release(session: string): void {
    if (this.agent.info?.canCloseSessions === true) {
      this.peer?.request('session/close', { sessionId: session }).catch(() => undefined);
    }
  }

  // ----- saved chats -----

  private remember(chat: string | undefined): void {
    if (this.saved !== chat) {
      this.saved = chat;
      this.host.changed(this);
    }
  }

  /**
   * The chat the project was last in, with all that was said in it, or a new one: where
   * there is none to go back to, and where the last one cannot be had. That is said in the
   * new chat, which works as any other.
   */
  private async openLast(revived?: string): Promise<void> {
    const last = this.canOpenChats ? this.saved : undefined;
    const kept = last === undefined ? undefined : await this.load(last);
    if (last !== undefined && kept === undefined) {
      if (revived !== undefined) {
        this.transcript.notice('warning', 'Codevello restarted', `${revived} The chat was opened again. An answer that was being written is not finished.`);
      }
      this.own = undefined;
      return this.reset();
    }
    if (kept?.why === 'too_many_chats') {
      // There is no room for a new one either: it is this chat again once another is closed.
      throw new Error(kept.said);
    }
    if (kept !== undefined && kept.why !== 'in_use') {
      // Still in use, it is tried again next time; anything else stays as it is.
      this.remember(undefined);
    }
    await this.openSession();
    if (kept !== undefined) {
      const instead = insteadOfLast(kept.why, kept.said);
      this.apply(this.transcript.notice('info', instead.title, instead.text));
    } else if (revived !== undefined) {
      this.apply(this.transcript.notice('warning', 'Codevello restarted', `${revived} This is a new chat.`));
    }
  }

  /**
   * Has the program tell a saved chat again and makes it the chat on screen. What it tells
   * is collected first and shown at once. Returns why the program refused, if it did; the
   * chat on screen is then the one it was.
   */
  private async load(id: string): Promise<Kept | undefined> {
    const peer = this.peer;
    const folder = this.folder;
    if (peer === undefined || folder === undefined) {
      throw new ConnectionClosed('The agent is not running.');
    }
    const loading: Loading = { id, transcript: this.emptyTranscript(), title: undefined, usage: undefined, commands: [] };
    this.loading = loading;
    try {
      const life = this.agent.life;
      const opened = record(await peer.request('session/load', { sessionId: id, cwd: folder.uri.fsPath, mcpServers: [] }));
      if (life !== this.agent.life || this.closed) {
        throw new ConnectionClosed('The chat is no longer wanted.');
      }
      // Nothing of a chat that is told again still runs or waits, whatever its file says.
      loading.transcript.settle();
      this.transcript = loading.transcript;
      this.sessionId = id;
      void this.readCommands();
      this.title = loading.title;
      // A name was given to the chat it stood for, not to another one that is opened in its place.
      this.name = id === this.saved ? this.name : undefined;
      this.usage = loading.usage;
      this.commands = loading.commands;
      this.options = selectOptions(opened['configOptions']);
      this.remember(id);
      return undefined;
    } catch (error) {
      if (error instanceof ConnectionClosed) {
        throw error;
      }
      if (this.closed) {
        // The program gave the chat up because it was closed: no new one takes its place.
        throw new ConnectionClosed('The chat was closed.');
      }
      return { why: refusal(error), said: describe(error) };
    } finally {
      if (this.loading === loading) {
        this.loading = undefined;
      }
    }
  }

  /** The saved chats of the project, newest first. */
  async chats(pages = MAX_LIST_PAGES): Promise<ChatEntry[]> {
    const peer = this.peer;
    const folder = this.folder;
    if (peer === undefined || folder === undefined || !this.canOpenChats) {
      return [];
    }
    const found: ChatEntry[] = [];
    let cursor: string | undefined;
    for (let page = 0; page < pages; page += 1) {
      const params = { cwd: folder.uri.fsPath, ...(cursor === undefined ? {} : { cursor }) };
      const listed = sessionPage(await peer.request('session/list', params));
      found.push(...listed.sessions.map((session) => ({ ...session, current: session.id === this.sessionId })));
      cursor = listed.next;
      if (cursor === undefined) {
        break;
      }
    }
    return found;
  }

  /** Looks up the newest other chats again: one of them is gone. */
  lookForRecent(): Promise<void> {
    return this.findRecent();
  }

  /** Whether the chat is being opened in the program right now. */
  get opening(): boolean {
    return this.waking !== undefined;
  }

  /** Looks up the newest other chats, which the empty chat offers. */
  private async findRecent(): Promise<void> {
    const session = this.sessionId;
    try {
      const found = await this.chats(1);
      if (session === this.sessionId) {
        this.recent = found.filter((entry) => !entry.current).slice(0, RECENT_CHATS);
        this.refresh();
      }
    } catch {
      // The empty chat then offers none, and the list says why when it is asked for.
    }
  }

  /** Resolves once no answer is running, or after the time a stopped one gets to end. */
  private settled(): Promise<void> {
    if (!this.running) {
      return Promise.resolve();
    }
    return new Promise((done) => {
      const end = (): void => {
        clearTimeout(timer);
        watch.dispose();
        done();
      };
      const timer = setTimeout(end, STOP_TIMEOUT_MS);
      const watch = this.onDidChange(() => {
        if (!this.running) {
          end();
        }
      });
    });
  }

  /**
   * Before the chat on screen is left. One that is working is stopped, which the user has
   * to want: an answer that is cut off is not written to its end later. Says whether the
   * chat may be left.
   */
  private async leave(): Promise<boolean> {
    if (!this.running && this.asked.size === 0) {
      return true;
    }
    const life = this.agent.life;
    const sure = await this.host.confirm(
      this.asked.size > 0 ? 'This chat waits for your answer. Stop it and leave?' : 'An answer is still being written. Stop it and leave?',
      'What was said so far is kept, and the chat can be opened again.',
      'Stop and Leave',
    );
    if (!sure || life !== this.agent.life) {
      return false;
    }
    await this.halt();
    return life === this.agent.life;
  }

  /** Stops the answer that runs and waits until it has ended, or for as long as that may take. */
  async halt(): Promise<void> {
    this.stop();
    await this.settled();
  }

  /**
   * Opens a saved chat in place of the one this is, which is kept. Says whether this is
   * that chat now; if the program refused, it is the one it was, and the user is told why.
   */
  async become(id: string): Promise<boolean> {
    if (id === this.sessionId) {
      return true;
    }
    if (!this.canOpenChats || this.waking !== undefined || !(await this.leave())) {
      return false;
    }
    const peer = this.peer;
    const previous = this.sessionId;
    const blocked = this.blocked;
    // A chat that was never opened in the program has nothing to leave.
    if (peer === undefined || (blocked !== undefined && !(previous === undefined && blocked.kind === 'starting'))) {
      return false;
    }
    this.turn += 1;
    this.leaveTurns();
    this.unqueue();
    this.block({ kind: 'opening' });
    let kept: Kept | undefined;
    const opening = this.load(id);
    this.waking = opening.then(
      () => undefined,
      () => undefined,
    );
    try {
      kept = await opening;
    } catch {
      // The program is gone, and what ended it says what comes next.
      return false;
    } finally {
      this.waking = undefined;
    }
    this.own = previous === undefined && kept !== undefined ? { kind: 'starting' } : undefined;
    this.reset();
    if (kept !== undefined) {
      // The chat stays, and with it the commands it has in the background.
      void this.readCommands();
      this.host.warn(refused('opened', kept.why, kept.said));
      return false;
    }
    if (previous !== undefined) {
      this.release(previous);
    }
    return true;
  }

  /**
   * The program is gone, asked to or not. Nothing of this chat runs or waits in it any
   * more; what nobody read goes back to the prompt. Says whether the chat was open in it.
   */
  programGone(): boolean {
    const was = this.sessionId !== undefined;
    this.sessionId = undefined;
    this.running = false;
    this.leaveTurns();
    this.abandonAsked();
    this.unqueue();
    this.own = { kind: 'starting' };
    this.apply(this.transcript.settle());
    return was;
  }

  /** Has it said, when it is opened again, why the program was started again meanwhile. */
  revived(why: string): void {
    this.revivedBy = why;
  }

  /** Ends the chat in the program, with its answer, its commands and what waits in it. It stays saved. */
  end(): void {
    // One that is still being loaded is open in the program as well, or soon would be.
    const session = this.sessionId ?? this.loading?.id;
    this.closed = true;
    this.stop();
    this.turn += 1;
    this.leaveTurns();
    this.queued = undefined;
    this.sessionId = undefined;
    this.post = undefined;
    if (session !== undefined) {
      this.release(session);
    }
  }

  dispose(): void {
    this.changed.dispose();
  }

  // ----- what the program asks and tells -----

  private abandonAsked(): void {
    for (const [id, asked] of this.asked) {
      asked.resolve(asked.kind === 'approval' ? { outcome: { outcome: 'cancelled' } } : { action: 'cancel' });
      this.asked.delete(id);
    }
  }

  /** Another chat asks to change `path`: an approval that waits here for that file says so. */
  alsoAsked(path: string, other: SameFile): void {
    this.apply(this.transcript.alsoAsked(path, other));
  }

  /** Whoever keeps the chats names the others to the user as they are called here. */
  private others(call: Record<string, unknown>): SameFile[] {
    return sameFile(call).map((other) => ({ title: this.host.titleOf(other.sessionId) ?? shownTitle(other.title), state: other.state }));
  }

  /**
   * What the program asks of this chat. One that is being told again asks nothing: what it
   * once asked is over, and nothing in it can be answered. The names the questions go by
   * carry the name of the chat, so an answer meant for another chat fits none here.
   */
  asks(method: string, params: unknown): Promise<unknown> {
    const session = text(record(params)['sessionId']);
    const forThisSession = session !== undefined && session === this.sessionId;
    if (method === 'fs/read_text_file' && forThisSession) {
      const file = text(record(params)['path']);
      const root = this.folder?.uri.fsPath;
      if (file !== undefined && root !== undefined) {
        const open = (vscode.workspace.workspaceFolders ?? []).filter((folder) => folder.uri.scheme === 'file').map((folder) => folder.uri.fsPath);
        return readOpenFile(file, [root, ...open]);
      }
    }
    if (method === 'session/request_permission' && forThisSession) {
      const requestId = `${this.key}.a${this.nextAsk++}`;
      const changes = this.transcript.approvalRequested(requestId, params, this.select('mode')?.current, this.others(record(record(params)['toolCall'])));
      const shown = this.transcript
        .snapshot()
        .find((item) => item.kind === 'tool' && item.approval?.requestId === requestId);
      const choices = new Map(
        shown?.kind === 'tool' ? shown.approval?.choices.map((choice) => [choice.id, choice.role]) : [],
      );
      return new Promise((resolve) => {
        const open = shown?.kind === 'tool' ? shown.approval?.unsaved : undefined;
        this.asked.set(requestId, { kind: 'approval', resolve, choices, ...(open === undefined ? {} : { unsaved: this.inProject(open) }) });
        this.apply(changes);
        // It may have been saved while the question was on its way.
        void this.documentsChanged();
      });
    }
    if (method === 'elicitation/create' && forThisSession) {
      const form = questionForm(params);
      if (form === undefined) {
        return Promise.resolve({ action: 'decline' });
      }
      const requestId = `${this.key}.q${this.nextAsk++}`;
      return new Promise((resolve) => {
        this.asked.set(requestId, { kind: 'question', resolve, form });
        this.apply(this.transcript.questionAsked(requestId, form));
      });
    }
    return Promise.reject(new RpcError(ErrorCode.MethodNotFound, `Method not found: ${method}`));
  }

  /** A path of the program, which names a file of the project relative to it. */
  private inProject(file: string): string {
    return path.resolve(this.folder?.uri.fsPath ?? '', file);
  }

  /** Goes on with a change that waited for its file, once the user saved or reverted that. */
  async documentsChanged(): Promise<void> {
    for (const [requestId, asked] of [...this.asked]) {
      const once = [...(asked.choices ?? [])].find(([, chosen]) => chosen === 'once')?.[0];
      if (asked.unsaved !== undefined && once !== undefined && (await unsaved(asked.unsaved)) === undefined) {
        this.resolveApproval(requestId, once);
      }
    }
  }

  /** What the program tells of a saved chat before it answers that it is open. */
  private retold(loading: Loading, update: Record<string, unknown>): void {
    switch (update['sessionUpdate']) {
      case 'usage_update':
        loading.usage = usageReport(update) ?? loading.usage;
        return;
      case 'available_commands_update':
        loading.commands = commandNames(update);
        return;
      case 'session_info_update':
        loading.title = text(update['title']) ?? loading.title;
        return;
      case 'config_option_update':
      case 'current_mode_update':
        // The answer carries the options.
        return;
      default:
        loading.transcript.update(update);
    }
  }

  /** What the program says about this chat: its session, or the saved one it tells again. */
  tells(method: string, params: unknown): void {
    const message = record(params);
    const session = text(message['sessionId']);
    if (method === `${EXTENSION_PREFIX}messages/changed`) {
      return session === this.sessionId ? this.messageChanged(text(message['id']) ?? '', text(message['state']) ?? '') : undefined;
    }
    if (method === `${EXTENSION_PREFIX}commands/changed`) {
      if (session === this.sessionId) {
        this.commandNews.tell();
        this.background = backgroundCommands(message['commands']);
        this.refresh();
      }
      return;
    }
    if (method !== 'session/update' || session === undefined) {
      return;
    }
    const update = record(message['update']);
    if (session === this.loading?.id) {
      return this.retold(this.loading, update);
    }
    if (session !== this.sessionId) {
      return;
    }
    switch (update['sessionUpdate']) {
      case 'available_commands_update':
        this.commands = commandNames(update);
        this.refresh();
        return;
      case 'usage_update': {
        const usage = usageReport(update);
        if (usage !== undefined) {
          this.usage = usage;
          this.refresh();
        }
        return;
      }
      case 'session_info_update': {
        const title = text(update['title']);
        if (title !== undefined && title !== this.title) {
          this.title = title;
          this.refresh();
        }
        return;
      }
      case 'config_option_update':
        this.options = selectOptions(update['configOptions']);
        this.refresh();
        this.agent.tell('options/changed', {});
        return;
      case 'current_mode_update':
        // The options that come with the answer or the next update carry the same news.
        return;
      default:
        this.apply(this.transcript.update(update));
    }
  }

  // ----- what the user does -----

  /** A message of the view, already checked for its shape. */
  async receive(message: FromView): Promise<void> {
    switch (message.type) {
      case 'ready':
        this.context = this.editorContext();
        return this.reset();
      case 'arrived':
        // The page keeps this for the window, which decides who has the focus.
        return;
      case 'draft':
        return this.keepDraft(message.text, message.at);
      case 'send':
        return this.prompt(message.text, message.withFile, message.withSelection, message.withoutImages === true);
      case 'attach':
        return this.attached.image(message);
      case 'attachFile':
        return this.attached.content(message.name, message.text, message.data);
      case 'attachPaths':
        return this.attached.files(message.uris.flatMap((uri) => fileUri(uri) ?? []));
      case 'detach':
        return this.attached.drop(message.id);
      case 'getPicture':
        return this.tellPicture(message.id);
      case 'stop':
        return this.stop();
      case 'newChat':
        return this.host.newChat();
      case 'openChat':
        return this.host.openChat(message.id);
      case 'approve':
        return this.approve(message.requestId, message.choice);
      case 'answer':
        return this.answer(message.requestId, message.option, message.text);
      case 'decline':
        return this.answer(message.requestId, undefined, undefined);
      case 'openDiff':
        return this.openDiff(message.id);
      case 'getDiff':
        return this.tellDiff(message.seq, message.id);
      case 'proposal': {
        const proposal = this.transcript.proposal(message.id);
        if (proposal !== undefined && !this.host.preview(proposal)) {
          this.apply(this.transcript.notice('warning', 'No preview for this', 'The workbench does not know this kind of change.'));
        }
        return;
      }
      case 'viewChanges':
        return this.viewChanges(message.id);
      case 'undoChanges':
        return this.undoChanges(message.id);
      case 'retry':
        return this.retry(message.withoutImages === true);
      case 'setMode':
        return this.choose('mode', message.value);
      case 'setModel':
        return this.choose('model', message.value);
      case 'setThought':
        return this.choose('thought_level', message.value);
      case 'refreshModels':
        return this.refreshModels();
      case 'getContext':
        return this.tellContext(message.seq);
      case 'modelsSeen':
        return this.modelsSeen(message.values);
      case 'compact':
        return this.compact();
      case 'compactLater':
        if (this.sessionId !== undefined) {
          this.compactLater.add(this.sessionId);
        }
        return this.refresh();
      case 'setWindow':
        return this.setWindow(message.seq, message.tokens);
      case 'insertCode':
        return insertCode(message.text, message.where);
      case 'settings':
        return this.host.settings(message.section);
      case 'workbench':
        return this.host.workbench(message.part, message.act);
      case 'searchFiles':
        return this.searchFiles(message.seq, message.query);
      case 'dropProblems':
        return this.hand([]);
      case 'unqueue':
        return this.unqueue();
      case 'withdraw':
        return this.withdraw(message.id);
      case 'commandOutput':
        return this.tellOutput(message.id);
      case 'stopCommand':
        return this.stopCommand(message.id);
      case 'command':
        return this.command(message.name);
    }
  }

  /** Takes the waiting message out of the queue and gives its text and what was attached back to the prompt. */
  private unqueue(): void {
    const queued = this.queued;
    if (queued !== undefined) {
      this.queued = undefined;
      this.attached.giveBack(queued.attachments);
      if (queued.text.trim() !== '') {
        this.toPrompt(queued.text);
      }
      this.refresh();
    }
  }

  // ----- images and files of a message -----

  /** The content of a picture the view shows: one that waits at the prompt, or one of the chat. */
  private tellPicture(id: string): void {
    const sent = [...this.sent.values()].flatMap((message) => message.attachments);
    const waits = [...this.attached.pending, ...(this.queued?.attachments ?? []), ...sent].find((entry) => entry.id === id);
    const found = waits !== undefined && 'data' in waits ? waits : this.transcript.pictures.get(id);
    this.send(found === undefined ? { type: 'picture', id } : { type: 'picture', id, mimeType: found.mimeType, data: found.data });
  }

  /**
   * A prompt of the user. While an answer is running it waits, in sight, and is sent as
   * the next prompt once that answer is done. It is never an answer to what the program
   * asks meanwhile: an approval or a question is answered where it is shown, or not at all.
   */
  private async prompt(prompt: string, withFile: boolean, withSelection: boolean, withoutImages = false, sent?: readonly Held[]): Promise<void> {
    const peer = this.peer;
    const sessionId = this.sessionId;
    if (prompt.trim() === '' && (sent ?? this.attached.pending).length === 0) {
      return;
    }
    if (peer === undefined || sessionId === undefined || this.blocked !== undefined) {
      // Sent while a chat was being opened: the prompt is empty by now, so it gets its text back.
      return prompt.trim() === '' ? undefined : this.toPrompt(prompt);
    }
    // Typed, the command does what its button does, and is no message of the conversation.
    if (prompt.trim() === '/compact' && this.commands.includes('compact') && !this.running) {
      return this.compact();
    }
    const attachments = sent ?? this.attached.take();
    // The page has emptied its prompt when it sends. What was written since stays, as it does
    // when a message that waited is sent later.
    if (this.written.trim() === prompt.trim()) {
      this.written = '';
    }
    if (this.running && this.agent.offers('messages')) {
      // Its answer comes when the program has read it, which nobody here waits for.
      void this.add(peer, sessionId, prompt, withFile, withSelection, withoutImages, attachments);
      return;
    }
    if (this.running) {
      const text = this.queued === undefined || this.queued.text === '' ? prompt : prompt === '' ? this.queued.text : `${this.queued.text}\n\n${prompt}`;
      this.queued = { text, withFile, withSelection, attachments: [...(this.queued?.attachments ?? []), ...attachments], withoutImages: withoutImages || this.queued?.withoutImages === true };
      return this.refresh();
    }
    // From here on there is something to come back to after a reload.
    this.remember(sessionId);
    const { labels, blocks } = this.composed(prompt, withFile, withSelection, attachments);
    this.apply(this.transcript.user(prompt, labels, this.pictured(attachments)));
    await this.converse(peer, { sessionId, prompt: blocks, ...(withoutImages ? { _meta: { 'codevello/withoutImages': true } } : {}) }, { text: prompt, attachments });
  }

  /** A message as it is sent: its blocks, and what the conversation says went with it. */
  private composed(prompt: string, withFile: boolean, withSelection: boolean, attachments: readonly Held[]): { labels: string[]; blocks: Record<string, unknown>[] } {
    const context = editorContext.blocks(withFile, withSelection);
    const handed = this.handed;
    this.handed = undefined;
    const files = attachments.filter((entry) => entry.kind === 'file').map((entry) => entry.where ?? entry.name);
    const told = handed === undefined ? [] : [{ type: 'text', text: block(handed) }];
    const written = prompt.trim() === '' ? [] : [{ type: 'text', text: prompt }];
    return {
      labels: [...files, ...context.labels, ...(handed === undefined ? [] : [label(handed)])],
      blocks: [...written, ...blocks(attachments), ...told, ...context.blocks],
    };
  }

  /** The images among what was attached, as the conversation shows them. Their content is kept for that. */
  private pictured(attachments: readonly Held[]): Pending[] {
    return attachments.flatMap((entry) => {
      if (!('data' in entry)) {
        return [];
      }
      this.transcript.pictures.put(entry.id, entry.mimeType, entry.data);
      return [waiting(entry)];
    });
  }

  // ----- messages while a turn runs -----

  private waitingMessages(): WaitingMessage[] {
    return [...this.sent.values()].filter((message) => !message.shown).map((message) => ({ id: message.id, text: message.text, attached: message.attachments.length }));
  }

  /** Whether anything is under way: a turn, or a message of which the program has yet to say what became of it. */
  private rest(): void {
    const running = this.holder !== undefined || this.sent.size > 0;
    if (this.running && !running) {
      this.running = false;
      this.unqueue();
    }
    this.running = running;
    this.refresh();
  }

  /** Gives a message that nobody read back to the prompt, with what was attached to it. */
  private giveBack(message: Pick<Sent, 'text' | 'attachments'>): void {
    this.attached.giveBack(message.attachments);
    if (message.text.trim() !== '') {
      this.toPrompt(message.text);
    }
  }

  /** Lets go of every message and turn of a chat that is left. What nobody read goes back to the prompt. */
  private leaveTurns(): void {
    for (const message of this.sent.values()) {
      if (!message.shown) {
        this.giveBack(message);
      }
    }
    this.sent.clear();
    this.holder = undefined;
    this.background = [];
  }

  /**
   * Sends a message while a turn runs. The program reads it before the next step of that
   * turn, or begins the next turn with it; until it says which, the message waits in sight
   * and can be taken back. It is a request of its own, answered exactly once.
   */
  private async add(peer: Agent, sessionId: string, prompt: string, withFile: boolean, withSelection: boolean, withoutImages: boolean, attachments: readonly Held[]): Promise<void> {
    const { labels, blocks } = this.composed(prompt, withFile, withSelection, attachments);
    const message: Sent = { id: `m${this.nextMessage++}`, text: prompt, attachments, labels, shown: false };
    this.sent.set(message.id, message);
    this.refresh();
    let result: Record<string, unknown> | undefined;
    let failure: unknown;
    try {
      result = record(await peer.request('session/prompt', { sessionId, prompt: blocks, _meta: { 'codevello/queue': message.id, ...(withoutImages ? { 'codevello/withoutImages': true } : {}) } }));
    } catch (error) {
      failure = error;
    }
    if (this.sent.get(message.id) !== message) {
      // The chat it was written in was left; it was given back then.
      return;
    }
    this.sent.delete(message.id);
    const became = result === undefined ? undefined : text(meta(result, 'message'));
    if (message.turn !== undefined || (result !== undefined && became === undefined)) {
      // It began a turn, and this is the end of that turn.
      const turn = message.turn ?? this.begin(message);
      if (this.holder === turn) {
        this.holder = undefined;
      }
      if (!turn.over) {
        this.turnEnded(result, failure);
      }
    } else if (became === 'taken') {
      this.taken(message);
    } else {
      // Taken back, or the turn it waited for was stopped or failed: nobody has read it.
      this.giveBack(message);
      if (failure !== undefined && !(failure instanceof ConnectionClosed)) {
        this.apply(this.transcript.notice('warning', 'The message was not sent', describe(failure)));
      }
    }
    this.rest();
  }

  /** The running turn has read a message: it stands in the conversation from here on. */
  private taken(message: Sent): void {
    if (!message.shown) {
      message.shown = true;
      this.apply(this.transcript.between(message.text, message.labels, this.pictured(message.attachments)));
    }
  }

  /**
   * A message begins the next turn. The turn before it is over, though the answer that says
   * so may not have been looked at yet: its end is taken care of here, so that nothing of
   * the new turn is taken for a rest of the old one.
   */
  private begin(message: Sent): Turn {
    if (this.holder !== undefined && !this.holder.over) {
      this.holder.over = true;
      this.abandonAsked();
      this.apply(this.transcript.settle());
    }
    const turn: Turn = { over: false };
    this.holder = turn;
    message.turn = turn;
    // What runs from here on is an answer, whatever ran before.
    this.compacting = false;
    this.runningSince = Date.now();
    if (!message.shown) {
      message.shown = true;
      this.apply(this.transcript.user(message.text, message.labels, this.pictured(message.attachments)));
    }
    return turn;
  }

  /** The program says what became of a message that waited. */
  private messageChanged(id: string, state: string): void {
    const message = this.sent.get(id);
    if (message === undefined) {
      return;
    }
    if (state === 'taken') {
      this.taken(message);
    } else if (state === 'started' && message.turn === undefined) {
      this.begin(message);
    }
    this.refresh();
  }

  /** Takes a waiting message back. If the program still has it, its answer gives it back to the prompt. */
  private async withdraw(id: string): Promise<void> {
    const message = this.sent.get(id);
    if (this.peer === undefined || this.sessionId === undefined || message === undefined || message.shown) {
      return;
    }
    try {
      await this.peer.request(`${EXTENSION_PREFIX}messages/withdraw`, { sessionId: this.sessionId, id });
    } catch (error) {
      this.host.log(`a message could not be taken back: ${describe(error)}`);
    }
  }

  /** The end of a turn: nothing of it runs or waits any more. Says whether it ended as an answer does. */
  private turnEnded(result: Record<string, unknown> | undefined, error: unknown): boolean {
    if (error instanceof ConnectionClosed) {
      return false;
    }
    this.abandonAsked();
    this.apply(this.transcript.settle());
    if (error !== undefined) {
      // A request that is wrong in itself, or too large to be sent, fails the same way again.
      const hopeless = error instanceof RpcError && error.code === (ErrorCode.InvalidRequest as number);
      const images = error instanceof RpcError && IMAGE_REASONS.includes(text(record(error.data)['reason']) ?? '');
      this.apply(this.transcript.failed(describe(error), this.agent.offers('retry') && (!hopeless || images), images));
      return false;
    }
    if (result?.['stopReason'] === 'cancelled') {
      this.apply(this.transcript.notice('info', 'Stopped', 'You stopped this answer.'));
      return false;
    }
    return true;
  }

  // ----- commands in the background -----

  /** Reads the commands of the chat that was just opened: the program tells of them only when they change. */
  private async readCommands(): Promise<void> {
    const session = this.sessionId;
    if (this.peer === undefined || session === undefined || !this.agent.offers('commands')) {
      return;
    }
    try {
      const peer = this.peer;
      await this.commandNews.read(
        () => peer.request(`${EXTENSION_PREFIX}commands/list`, { sessionId: session }),
        (answer) => {
          if (session === this.sessionId) {
            this.background = backgroundCommands(record(answer)['commands']);
            this.refresh();
          }
        },
      );
    } catch (error) {
      this.host.log(`the commands in the background could not be read: ${describe(error)}`);
    }
  }

  private async tellOutput(id: string): Promise<void> {
    if (this.peer === undefined || this.sessionId === undefined) {
      return;
    }
    try {
      const answer = record(await this.peer.request(`${EXTENSION_PREFIX}commands/output`, { sessionId: this.sessionId, id }));
      this.send({ type: 'commandOutput', id, output: text(answer['output']) ?? '' });
    } catch (error) {
      this.send({ type: 'commandOutput', id, error: describe(error) });
    }
  }

  /** Stops a command in the background. The program answers once it has ended, with the list as it is then. */
  private async stopCommand(id: string): Promise<void> {
    const session = this.sessionId;
    if (this.peer === undefined || session === undefined) {
      return;
    }
    try {
      const answer = record(await this.peer.request(`${EXTENSION_PREFIX}commands/stop`, { sessionId: session, id }));
      if (session === this.sessionId && Array.isArray(answer['commands'])) {
        this.background = backgroundCommands(answer['commands']);
        this.refresh();
      }
    } catch (error) {
      this.send({ type: 'commandKept', id, error: describe(error) });
    }
  }

  /** Has the program repeat the request that failed. Nothing is sent or done a second time. */
  private async retry(withoutImages = false): Promise<void> {
    const failed = this.transcript.snapshot().some((item) => item.kind === 'notice' && item.retry === true);
    if (this.peer === undefined || this.sessionId === undefined || this.blocked !== undefined || this.running || !failed) {
      return;
    }
    this.apply(this.transcript.retried());
    await this.converse(this.peer, { sessionId: this.sessionId, prompt: [], _meta: { 'codevello/retry': true, ...(withoutImages ? { 'codevello/withoutImages': true } : {}) } });
  }

  /**
   * One request of the conversation and the answer to it, up to its end. `back` is the
   * message it carries: where the program takes no further answer right now, nothing was
   * said, and the message goes back to the prompt.
   */
  private async converse(peer: Agent, request: Record<string, unknown>, back?: Pick<Sent, 'text' | 'attachments'>): Promise<void> {
    let done = false;
    const turn = ++this.turn;
    const mine: Turn = { over: false };
    this.holder = mine;
    this.running = true;
    this.runningSince = Date.now();
    this.refresh();
    const generation = this.agent.life;
    try {
      const result = record(await peer.request('session/prompt', request));
      if (generation !== this.agent.life || turn !== this.turn) {
        return;
      }
      // Where a message began the next turn already, the end of this one was seen to then.
      done = mine.over || this.turnEnded(result, undefined);
    } catch (error) {
      if (generation !== this.agent.life || turn !== this.turn || error instanceof ConnectionClosed) {
        return;
      }
      if (back !== undefined && REFUSED_UNREAD.includes(reason(error) ?? '')) {
        this.apply([...this.transcript.unsent(), ...this.transcript.notice('warning', 'Not sent yet', describe(error))]);
        this.giveBack(back);
      } else {
        this.turnEnded(undefined, error);
      }
    } finally {
      if (generation === this.agent.life && turn === this.turn) {
        if (this.holder === mine) {
          this.holder = undefined;
        }
        const next = this.queued;
        if (next !== undefined && done && this.sent.size === 0 && this.holder === undefined) {
          this.queued = undefined;
          this.running = false;
          void this.prompt(next.text, next.withFile, next.withSelection, next.withoutImages, next.attachments);
        } else {
          // Stopped or failed: what was to follow is the user's to send again, or not.
          this.rest();
        }
      }
    }
  }

  /**
   * Has the program sum up the older part of the conversation, which frees room in the
   * context window. It is a turn like an answer: it can be stopped, and nothing else is
   * sent meanwhile. What was done is said in the chat by the program.
   */
  private async compact(): Promise<void> {
    const peer = this.peer;
    const sessionId = this.sessionId;
    if (peer === undefined || sessionId === undefined || this.blocked !== undefined || this.running || !this.commands.includes('compact')) {
      return;
    }
    const turn = ++this.turn;
    const generation = this.agent.life;
    const mine: Turn = { over: false };
    this.holder = mine;
    this.running = true;
    this.runningSince = Date.now();
    this.compacting = true;
    this.refresh();
    try {
      await peer.request('session/prompt', { sessionId, prompt: [{ type: 'text', text: '/compact' }] });
    } catch (error) {
      if (generation === this.agent.life && turn === this.turn && !(error instanceof ConnectionClosed)) {
        this.apply(this.transcript.notice('error', 'The conversation was not compacted', describe(error)));
      }
    } finally {
      if (generation === this.agent.life && turn === this.turn) {
        if (this.holder === mine) {
          this.holder = undefined;
        }
        this.compacting = false;
        this.rest();
      }
    }
  }

  /** Stops the running answer. Open questions are answered as the protocol asks: cancelled. */
  stop(): void {
    if (!this.running || this.sessionId === undefined) {
      return;
    }
    this.peer?.notify('session/cancel', { sessionId: this.sessionId });
    for (const [requestId, asked] of this.asked) {
      this.apply(
        asked.kind === 'approval'
          ? this.transcript.approvalResolved(requestId, 'cancelled')
          : this.transcript.questionResolved(requestId, null),
      );
    }
    this.abandonAsked();
  }

  /**
   * A new chat in place of this one, which is kept: for a program that holds one chat at a
   * time. One that is working is stopped first, which the user has to want.
   */
  async startOver(): Promise<void> {
    if (this.blocked?.kind !== 'opening' && this.waking === undefined && (await this.leave())) {
      await this.fresh(true);
    }
  }

  /** Puts a new chat on screen. `close` tells the program to let go of the one before. */
  async fresh(close: boolean): Promise<void> {
    if (this.peer === undefined) {
      return;
    }
    this.stop();
    this.turn += 1;
    this.leaveTurns();
    this.unqueue();
    const previous = this.sessionId;
    this.sessionId = undefined;
    this.title = undefined;
    this.name = undefined;
    this.running = false;
    this.transcript = this.emptyTranscript();
    this.usage = undefined;
    this.commands = [];
    this.compacting = false;
    this.remember(undefined);
    if (close && previous !== undefined) {
      this.release(previous);
    }
    try {
      await this.openSession();
    } catch (error) {
      if (!(error instanceof ConnectionClosed)) {
        this.fail('A new chat could not be opened', describe(error));
      }
    }
  }

  private async approve(requestId: string, choice: string): Promise<void> {
    const asked = this.asked.get(requestId);
    if (asked?.unsaved !== undefined && asked.choices?.get(choice) === 'once') {
      const document = await unsaved(asked.unsaved);
      if (document !== undefined && !(await document.save())) {
        // The question stays: it is answered once the file is saved or reverted.
        this.host.warn(`${this.shown(document.uri.fsPath)} could not be saved.`);
        return;
      }
    }
    this.resolveApproval(requestId, choice);
  }

  private resolveApproval(requestId: string, choice: string): void {
    const asked = this.asked.get(requestId);
    const chosen = asked?.choices?.get(choice);
    if (asked?.kind !== 'approval' || chosen === undefined) {
      return;
    }
    this.asked.delete(requestId);
    const outcome: ApprovalOutcome =
      chosen === 'once' ? 'allowed' : chosen === 'session' ? 'allowed-session' : 'denied';
    asked.resolve({ outcome: { outcome: 'selected', optionId: choice } });
    this.apply(this.transcript.approvalResolved(requestId, outcome));
  }

  private answer(requestId: string, option: string | undefined, typed: string | undefined): void {
    const asked = this.asked.get(requestId);
    if (asked?.kind !== 'question' || asked.form === undefined) {
      return;
    }
    const { form } = asked;
    const own = typed?.trim() ?? '';
    const picked = form.options.find((candidate) => candidate.label === option)?.label;
    const content: Record<string, string> = {};
    if (own !== '' && form.textField !== undefined) {
      content[form.textField] = own;
    } else if (picked !== undefined && form.choiceField !== undefined) {
      content[form.choiceField] = picked;
    }
    this.asked.delete(requestId);
    const given = Object.values(content)[0];
    asked.resolve(given === undefined ? { action: 'decline' } : { action: 'accept', content });
    this.apply(this.transcript.questionResolved(requestId, given ?? null));
  }

  /** Asks for the texts behind an item that are not here, as in a chat that was opened again. */
  private async loadTexts(itemId: string): Promise<void> {
    const { peer, sessionId: session, transcript } = this;
    if (peer === undefined || session === undefined) {
      return;
    }
    for (const { item, change } of transcript.missing(itemId)) {
      let diff: FileDiff | undefined;
      try {
        const texts = record(await peer.request(`${EXTENSION_PREFIX}changes/get`, { sessionId: session, id: change }));
        const [file, after] = [text(texts['path']), text(texts['after'])];
        diff = file === undefined || after === undefined ? undefined : { path: this.inProject(file), before: text(texts['before']), after };
      } catch (error) {
        if (error instanceof ConnectionClosed) {
          return;
        }
        this.host.warn(describe(error));
      }
      if (transcript === this.transcript) {
        this.apply(transcript.loaded(item, diff));
      }
    }
  }

  /**
   * Takes back what an answer changed. The program says what it can do and why it leaves a
   * file alone, the user is shown that and agrees, and only then is anything done.
   */
  private async undoChanges(itemId: string): Promise<void> {
    const { peer, sessionId: session, transcript } = this;
    const changes = transcript.undoable(itemId);
    if (peer === undefined || session === undefined || changes.length === 0) {
      return;
    }
    const method = `${EXTENSION_PREFIX}changes/undo`;
    try {
      const plan = undoReport(await peer.request(method, { sessionId: session, changes, check: true }));
      if (!plan.files.some((file) => file.action !== 'keep')) {
        this.host.warn(`Nothing was undone. ${plan.files.map(kept).join(' ')}`);
        return;
      }
      if (!(await this.host.confirm('Undo the changes of this answer?', undoDetail(plan), 'Undo Changes')) || !this.isChat(session)) {
        return;
      }
      const done = undoReport(await peer.request(method, { sessionId: session, changes }));
      this.apply(transcript.undone(itemId, new Set(done.files.filter((file) => file.action !== 'keep').map((file) => file.path))));
      const surprises = done.files.filter((file) => file.action === 'keep' && plan.files.some((was) => was.path === file.path && was.action !== 'keep'));
      if (surprises.length > 0) {
        this.host.warn(`Not undone: ${surprises.map(kept).join(' ')}`);
      }
    } catch (error) {
      if (!(error instanceof ConnectionClosed)) {
        this.host.warn(describe(error));
      }
    }
  }

  private async openDiff(itemId: string): Promise<void> {
    await this.loadTexts(itemId);
    const diff = this.transcript.diff(itemId);
    const item = this.transcript.snapshot().find((candidate) => candidate.id === itemId);
    if (diff !== undefined && item?.kind === 'tool') {
      // Named with its chat: the answer given at the diff goes to this chat and no other.
      const label = item.diff?.label ?? diff.path;
      const waits = this.waitsFor(itemId);
      // With several chats the tab says whose change it is, where the answer is given.
      await this.diffs.open(diff, waits && this.host.count() > 1 ? `${label} \u00b7 ${this.summary(false).title}` : label, waits ? `${this.key}/${itemId}` : undefined);
    }
  }

  /**
   * The lines a step changed, for the chat to show them where the step is. Only the lines
   * that are shown go to the page: it is told nothing of a file beyond what it draws.
   */
  private async tellDiff(seq: number, itemId: string): Promise<void> {
    const transcript = this.transcript;
    await this.loadTexts(itemId);
    if (transcript !== this.transcript) {
      return;
    }
    const diff = transcript.diff(itemId);
    // An answer to what the page asked: nothing of the chat changed by it.
    this.post?.({ type: 'diff', seq, id: itemId, ...(diff === undefined ? {} : { diff: inlineDiff(diff.before, diff.after) }) });
  }

  /** All changes of an answer in one editor, file below file. */
  private async viewChanges(itemId: string): Promise<void> {
    await this.loadTexts(itemId);
    const changes = this.transcript.changes(itemId);
    if (changes.length === 0) {
      return;
    }
    // The editor adds how many files there are to the name itself.
    await this.diffs.openAll('Changes of this answer', this.folder?.name ?? 'project', changes);
  }

  /**
   * Sets an option of the chat. One that comes with a warning, as the mode `auto` does, is
   * set only after the user read that warning and agreed, whichever way it was asked for.
   */
  async choose(category: string, value: string): Promise<void> {
    const option = this.options.find((candidate) => candidate.category === category);
    const chosen = option?.groups.flatMap((group) => group.options).find((entry) => entry.value === value);
    const session = this.sessionId;
    const peer = this.peer;
    if (option === undefined || chosen === undefined || peer === undefined || session === undefined || option.current === value) {
      return;
    }
    if (chosen.warning !== undefined) {
      const sure = await this.host.confirm(`Turn on the mode "${visible(chosen.name)}" for this chat?`, visible(chosen.warning), `Turn On ${visible(chosen.name)}`);
      if (!sure || !this.isChat(session)) {
        return;
      }
    }
    try {
      const params = { sessionId: session, configId: option.id, value };
      const answer = record(await peer.request('session/set_config_option', params));
      if (!this.isChat(session)) {
        return;
      }
      this.options = selectOptions(answer['configOptions']);
    } catch (error) {
      this.apply(this.transcript.notice('error', 'Not changed', describe(error)));
    }
    this.refresh();
  }

  private async searchFiles(seq: number, query: string): Promise<void> {
    let paths: string[] = [];
    if (this.peer !== undefined && this.sessionId !== undefined && this.frame().canSearchFiles) {
      try {
        const params = { sessionId: this.sessionId, query, limit: 12 };
        paths = filePaths(await this.peer.request(`${EXTENSION_PREFIX}files/search`, params));
      } catch {
        // No suggestions is an answer too; a path can still be typed.
      }
    }
    this.send({ type: 'files', seq, paths });
  }

  /** Asks the connection in use which models it serves now. */
  private async refreshModels(): Promise<void> {
    const session = this.sessionId;
    if (this.peer === undefined || session === undefined || !this.frame().canRefreshModels) {
      return;
    }
    try {
      const answer = record(await this.peer.request(`${EXTENSION_PREFIX}models/refresh`, { sessionId: session }));
      if (session === this.sessionId) {
        this.options = selectOptions(answer['configOptions']);
        this.refresh();
        this.send({ type: 'models' });
      }
    } catch (error) {
      this.send({ type: 'models', error: describe(error) });
    }
  }

  /** The user saw which models are new, so they are new no longer, in any chat. */
  private async modelsSeen(values: readonly string[]): Promise<void> {
    if (this.peer === undefined || !this.agent.offers('modelDiscovery')) {
      return;
    }
    try {
      await this.peer.request(`${EXTENSION_PREFIX}models/seen`, { models: values });
    } catch (error) {
      this.host.log(`models/seen: ${describe(error)}`);
    }
  }

  /** What the context window holds, for the view that asked. */
  private async tellContext(seq: number): Promise<void> {
    const session = this.sessionId;
    if (this.peer === undefined || session === undefined || !this.frame().canShowContext) {
      return void this.send({ type: 'context', seq, answer: { error: 'This version of the codevello program does not say what the context holds.' } });
    }
    try {
      const report = contextReport(await this.peer.request(`${EXTENSION_PREFIX}context/get`, { sessionId: session }));
      this.contextConnection = report.connection;
      this.send({ type: 'context', seq, answer: { report } });
    } catch (error) {
      this.send({ type: 'context', seq, answer: { error: describe(error) } });
    }
  }

  /**
   * Saves how long the context window of the connection in use is. Nothing else of the
   * connection is touched and it is not chosen anew. Whether it may be set is the program's
   * call: of a connection the organisation provides it says no, and that is passed on.
   */
  private async setWindow(seq: number, tokens: number | null): Promise<void> {
    const session = this.sessionId;
    const name = this.contextConnection;
    if (this.peer === undefined || session === undefined || name === undefined || this.frame().canSetWindow !== true) {
      return void this.send({ type: 'windowSet', seq, error: 'The length cannot be set from here. Open the connection in the settings.' });
    }
    try {
      await this.peer.request(`${EXTENSION_PREFIX}connections/save`, { sessionId: session, activate: false, connection: { name, contextWindow: tokens } });
      this.send({ type: 'windowSet', seq });
    } catch (error) {
      this.send({ type: 'windowSet', seq, error: describe(error) });
    }
  }

  // ----- commands of the view that only the editor can carry out -----

  private async command(name: HostCommand): Promise<void> {
    switch (name) {
      case 'restart':
        // What failed is this chat, not the program: the others go on, and only this one is tried again.
        if (this.agent.blocked === undefined && this.own?.kind === 'failed' && this.sessionId === undefined) {
          this.own = undefined;
          return this.wake();
        }
        return this.host.restart();
      case 'openChats':
      case 'toTab':
      case 'toSide':
        return this.host.arrange(name, this);
      case 'addFileProblems': {
        const editor = vscode.window.activeTextEditor;
        return this.hand(editor === undefined ? [] : this.problemsOf(editor.document.uri, vscode.languages.getDiagnostics(editor.document.uri)));
      }
      case 'showLog':
        return this.host.showLog();
      case 'manageTrust':
        await vscode.commands.executeCommand('workbench.trust.manage');
        return;
      case 'openFolder':
        await vscode.commands.executeCommand('workbench.action.files.openFolder');
        return;
      case 'openSettings':
        await vscode.commands.executeCommand('workbench.action.openSettings', 'codevello.executablePath');
        return;
      case 'addProjectProblems':
        return this.hand(this.problemsOfProject());
      case 'previousChats':
        return this.host.previousChats();
      case 'attach':
        return this.attached.choose();
      case 'pickFolder': {
        const picked = await vscode.window.showWorkspaceFolderPick({
          placeHolder: 'Folder for a new chat',
        });
        if (picked !== undefined && picked.uri.scheme === 'file' && picked !== this.folder) {
          this.host.newChat(picked);
        }
      }
    }
  }
}

function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * Puts code of an answer where the user asked for it: at the cursor of the editor, or at
 * the prompt of a terminal. Nothing is run and no file is saved: the editor's text is
 * changed like typing changes it, and a command waits at the prompt for the user's Enter.
 */
async function insertCode(code: string, where: 'editor' | 'terminal'): Promise<void> {
  if (where === 'editor') {
    const editor = vscode.window.activeTextEditor;
    if (editor === undefined) {
      void vscode.window.showInformationMessage('Codevello: open a file and place the cursor first.');
      return;
    }
    await editor.edit((edit) => editor.selections.forEach((selection) => edit.replace(selection, code)));
    await vscode.window.showTextDocument(editor.document, editor.viewColumn);
    return;
  }
  await insertInTerminal(code);
}
