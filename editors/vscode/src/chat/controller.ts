// One chat: the program behind it, the session in it and the view in front of it.
//
// The controller draws nothing and decides nothing. It passes what the program reports to
// the view and the user's answers back; whether something may happen is the program's call.

import { mkdirSync } from 'node:fs';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { program } from '../agent/program';
import { AgentProcess, ensureExecutable, type ExitInfo } from '../agent/process';
import {
  type AgentInfo,
  agentInfo,
  connectionList,
  count,
  EXTENSION_PREFIX,
  filePaths,
  PROTOCOL_VERSION,
  type QuestionForm,
  questionForm,
  record,
  type SelectOption,
  selectOptions,
  testResult,
  text,
} from '../agent/protocol';
import { ConnectionClosed, ErrorCode, RpcError, RpcPeer } from '../agent/rpc';
import type { FromView, HostCommand, ToView } from '../shared/messages';
import type { ApprovalOutcome, AutoContext, Blocked, Change, ConnectionDraft, Frame, Select } from '../shared/model';
import { type Attached, attached, block, label, type Problem, summary } from '../shared/problems';
import { visible } from '../shared/untrusted';
import type { DiffDocuments } from './diffs';
import * as editorContext from './editorContext';
import { problems } from './problems';
import { Transcript } from './transcript';

/** How long the program gets to answer `initialize`. */
const START_TIMEOUT_MS = 20_000;
const DEMO_CONNECTION = 'demo::';

interface Asked {
  readonly kind: 'approval' | 'question';
  resolve(result: unknown): void;
  readonly form?: QuestionForm;
  /** The ids on offer; an answer naming any other is ignored. */
  readonly choices?: ReadonlyMap<string, 'once' | 'session' | 'deny'>;
}

export interface Host {
  readonly extensionDir: string;
  readonly storageDir: string;
  readonly version: string;
  log(line: string): void;
  showLog(): void;
  /** Puts text back into the prompt, for the user to send or not. */
  returnToPrompt(text: string): void;
}

interface Queued {
  readonly text: string;
  readonly withFile: boolean;
  readonly withSelection: boolean;
}

const AUTO_CONTEXT: readonly AutoContext[] = ['fileAndSelection', 'selection', 'never'];

export class ChatController {
  private post: ((message: ToView) => void) | undefined;
  private process: AgentProcess | undefined;
  private peer: RpcPeer | undefined;
  private info: AgentInfo | undefined;
  private sessionId: string | undefined;
  private folder: vscode.WorkspaceFolder | undefined;
  private transcript = this.emptyTranscript();
  private blocked: Blocked | undefined = { kind: 'starting' };
  private running = false;
  private options: SelectOption[] = [];
  private usage: { used: number; size: number } | undefined;
  private readonly asked = new Map<string, Asked>();
  private nextAsk = 1;
  /** Raised on every start, so answers of a program that was replaced are dropped. */
  private generation = 0;
  private context = editorContext.current();
  /** Problems to go with the next prompt, until it is sent or the user takes them out. */
  private handed: Attached | undefined;
  /** What the user sent while an answer was running. It is a prompt of its own, sent after it. */
  private queued: Queued | undefined;
  /** Counts prompts and new chats, so the end of an answer that was left behind changes nothing. */
  private turn = 0;
  private started = false;
  private readonly changed = new vscode.EventEmitter<void>();
  /** Fires after every change of state; tests wait on it. */
  readonly onDidChange = this.changed.event;

  constructor(
    private readonly host: Host,
    private readonly diffs: DiffDocuments,
  ) {}

  // ----- the view -----

  /** The view is there. The program starts with the first one, not with the window. */
  attach(post: (message: ToView) => void): void {
    this.post = post;
    if (!this.started) {
      void this.start();
    }
  }

  detach(): void {
    this.post = undefined;
  }

  private send(message: ToView): void {
    this.post?.(message);
    this.changed.fire();
  }

  private apply(changes: Change[]): void {
    if (changes.length > 0) {
      this.send({ type: 'changes', changes });
    }
  }

  private select(category: string): Select | undefined {
    const option = this.options.find((candidate) => candidate.category === category);
    return option === undefined ? undefined : { current: option.current, groups: option.groups };
  }

  frame(): Frame {
    const mode = this.select('mode');
    const model = this.select('model');
    const extensions = this.info?.extensions ?? {};
    return {
      ...(this.blocked === undefined ? {} : { blocked: this.blocked }),
      agent: this.info === undefined ? 'Codevello' : `${this.info.name} ${this.info.version}`.trim(),
      folder: this.folder?.name ?? '',
      folders: vscode.workspace.workspaceFolders?.length ?? 0,
      running: this.running,
      ...(mode === undefined ? {} : { mode }),
      ...(model === undefined ? {} : { model }),
      ...(this.usage === undefined ? {} : { usage: this.usage }),
      context: {
        ...this.context,
        ...(this.handed === undefined ? {} : { problems: { label: label(this.handed), detail: summary(this.handed) } }),
      },
      autoContext: this.autoContext(),
      ...(this.queued === undefined ? {} : { queued: this.queued.text }),
      canSetUp: extensions['connections'] !== undefined,
      canSearchFiles: extensions['fileSearch'] !== undefined,
      demo: model?.current.startsWith(DEMO_CONNECTION) ?? false,
    };
  }

  items(): ReturnType<Transcript['snapshot']> {
    return this.transcript.snapshot();
  }

  private refresh(): void {
    this.send({ type: 'frame', frame: this.frame() });
  }

  private reset(): void {
    this.send({ type: 'reset', frame: this.frame(), items: this.transcript.snapshot() });
  }

  private autoContext(): AutoContext {
    const chosen = vscode.workspace.getConfiguration('codevello').get<string>('autoContext');
    return AUTO_CONTEXT.find((known) => known === chosen) ?? 'fileAndSelection';
  }

  /** A setting the view shows changed. */
  settingsChanged(): void {
    this.refresh();
  }

  /** The active editor, its selection or its problems changed. */
  editorChanged(): void {
    const context = editorContext.current();
    const same =
      context.file === this.context.file &&
      context.selection === this.context.selection &&
      context.fileProblems === this.context.fileProblems;
    if (!same) {
      this.context = context;
      this.refresh();
    }
  }

  /** Whether the program was asked for in this window; before that, nothing is restarted. */
  get wasStarted(): boolean {
    return this.started;
  }

  /** The folder this chat works in, or would. */
  get project(): vscode.WorkspaceFolder | undefined {
    return this.folder ?? this.chooseFolder();
  }

  /** Whether a chat can be had here at all; if not, the view says what is missing. */
  get usable(): boolean {
    return vscode.workspace.isTrusted && this.project !== undefined;
  }

  /** The files among `uris` that the prompt can name: those inside the project. */
  mentionable(uris: readonly vscode.Uri[]): string[] {
    return uris
      .filter((uri) => uri.scheme === 'file')
      .map((uri) => this.shown(uri.fsPath))
      .filter((file) => !path.isAbsolute(file));
  }

  /** How many approvals and questions wait for the user. */
  get waiting(): number {
    return this.asked.size;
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
      this.approve(requestId, choice);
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
    this.blocked = blocked;
    this.running = false;
    this.reset();
  }

  private fail(title: string, detail: string, log: readonly string[] = [], settings = false): void {
    this.block({ kind: 'failed', title, detail, log, settings });
  }

  private chooseFolder(): vscode.WorkspaceFolder | undefined {
    const folders = (vscode.workspace.workspaceFolders ?? []).filter(
      (folder) => folder.uri.scheme === 'file',
    );
    const active = vscode.window.activeTextEditor?.document.uri;
    const ofEditor = active === undefined ? undefined : vscode.workspace.getWorkspaceFolder(active);
    return folders.find((folder) => folder === ofEditor) ?? folders[0];
  }

  /** Starts the program and a session, unless something the user has to change is missing. */
  async start(folder?: vscode.WorkspaceFolder): Promise<void> {
    this.started = true;
    this.shutDown();
    const generation = ++this.generation;
    this.transcript = this.emptyTranscript();
    this.options = [];
    this.usage = undefined;
    this.info = undefined;
    this.sessionId = undefined;
    if (!vscode.workspace.isTrusted) {
      this.block({ kind: 'untrusted' });
      return;
    }
    this.folder = folder ?? this.chooseFolder();
    if (this.folder === undefined) {
      this.block({ kind: 'noFolder' });
      return;
    }
    this.block({ kind: 'starting' });
    const located = program(this.host.extensionDir);
    if (located.kind === 'missing') {
      this.fail('The codevello program was not found', located.reason, [], true);
      return;
    }
    if (located.source === 'bundled') {
      ensureExecutable(located.path);
    }
    mkdirSync(this.host.storageDir, { recursive: true });
    this.host.log(`starting ${located.path} acp`);
    const child = new AgentProcess(
      { executable: located.path, cwd: this.host.storageDir, env: process.env },
      {
        frame: (frame) => {
          if (generation !== this.generation) {
            return;
          }
          if (frame.kind === 'line') {
            this.peer?.receive(frame.text);
          } else {
            this.host.log('dropped a message of the agent that was over the size limit');
          }
        },
        log: (line) => this.host.log(line),
        exit: (info) => {
          if (generation === this.generation) {
            this.exited(info, located.source === 'setting');
          }
        },
      },
    );
    this.process = child;
    this.peer = new RpcPeer((line) => child.write(line), {
      request: (method, params) => this.agentAsks(method, params),
      notification: (method, params) => this.agentTells(method, params),
      malformed: (reason) => this.host.log(`ignored ${reason}`),
    });
    try {
      await this.greet(this.peer);
      if (generation === this.generation) {
        await this.openSession();
      }
    } catch (error) {
      if (generation === this.generation && !(error instanceof ConnectionClosed)) {
        this.fail('Codevello could not start', describe(error), [], located.source === 'setting');
        this.shutDown();
      }
    }
  }

  private async greet(peer: RpcPeer): Promise<void> {
    const greeting = peer.request('initialize', {
      protocolVersion: PROTOCOL_VERSION,
      clientCapabilities: {
        session: { notices: {}, compaction: {} },
        elicitation: { form: {} },
      },
      clientInfo: { name: 'codevello-vscode', title: 'Codevello for VS Code', version: this.host.version },
    });
    let timer: NodeJS.Timeout | undefined;
    const late = new Promise<never>((_, reject) => {
      timer = setTimeout(
        () => reject(new Error('The program did not answer. See the log for what it wrote.')),
        START_TIMEOUT_MS,
      );
    });
    try {
      this.info = agentInfo(await Promise.race([greeting, late]));
    } finally {
      clearTimeout(timer);
    }
    if (this.info.protocolVersion !== PROTOCOL_VERSION) {
      throw new Error(
        `The program speaks version ${this.info.protocolVersion ?? 'unknown'} of the editor ` +
          `protocol and this extension version ${PROTOCOL_VERSION}. Update whichever is older.`,
      );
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
    this.sessionId = sessionId;
    this.options = selectOptions(opened['configOptions']);
    this.blocked = undefined;
    this.reset();
  }

  private exited(info: ExitInfo, configured: boolean): void {
    this.peer?.close('The agent ended.');
    this.peer = undefined;
    this.process = undefined;
    this.sessionId = undefined;
    this.abandonAsked();
    this.apply(this.transcript.settle());
    if (info.expected) {
      return;
    }
    const log = info.lastLog;
    if (info.spawnError !== undefined) {
      this.fail('The codevello program could not be started', info.spawnError, log, configured);
      return;
    }
    const how = info.signal === null ? `exit code ${info.code ?? 'unknown'}` : `signal ${info.signal}`;
    if (this.info === undefined) {
      const old = log.some((line) => /unrecognized subcommand|unexpected argument/i.test(line));
      this.fail(
        'The codevello program ended while starting',
        old
          ? 'This version of the program has no editor mode yet. Update it, or clear ' +
              '"codevello.executablePath" to use the one that comes with the extension.'
          : `It ended with ${how} before it answered.`,
        log,
        configured,
      );
      return;
    }
    this.fail('Codevello stopped unexpectedly', `The program ended with ${how}. The conversation is lost; restart to begin a new one.`, log);
  }

  private shutDown(): void {
    this.generation += 1;
    this.peer?.close('The agent was stopped.');
    this.peer = undefined;
    this.process?.stop();
    this.process = undefined;
    this.sessionId = undefined;
    this.running = false;
    this.abandonAsked();
    this.unqueue();
  }

  dispose(): void {
    this.shutDown();
    this.changed.dispose();
  }

  // ----- what the program asks and tells -----

  private abandonAsked(): void {
    for (const [id, asked] of this.asked) {
      asked.resolve(asked.kind === 'approval' ? { outcome: { outcome: 'cancelled' } } : { action: 'cancel' });
      this.asked.delete(id);
    }
  }

  private agentAsks(method: string, params: unknown): Promise<unknown> {
    const forThisSession = text(record(params)['sessionId']) === this.sessionId;
    if (method === 'session/request_permission' && forThisSession) {
      const requestId = `a${this.nextAsk++}`;
      const changes = this.transcript.approvalRequested(requestId, params);
      const shown = this.transcript
        .snapshot()
        .find((item) => item.kind === 'tool' && item.approval?.requestId === requestId);
      const choices = new Map(
        shown?.kind === 'tool' ? shown.approval?.choices.map((choice) => [choice.id, choice.role]) : [],
      );
      return new Promise((resolve) => {
        this.asked.set(requestId, { kind: 'approval', resolve, choices });
        this.apply(changes);
      });
    }
    if (method === 'elicitation/create' && forThisSession) {
      const form = questionForm(params);
      if (form === undefined) {
        return Promise.resolve({ action: 'decline' });
      }
      const requestId = `q${this.nextAsk++}`;
      return new Promise((resolve) => {
        this.asked.set(requestId, { kind: 'question', resolve, form });
        this.apply(this.transcript.questionAsked(requestId, form));
      });
    }
    return Promise.reject(new RpcError(ErrorCode.MethodNotFound, `Method not found: ${method}`));
  }

  private agentTells(method: string, params: unknown): void {
    const message = record(params);
    if (method !== 'session/update' || text(message['sessionId']) !== this.sessionId) {
      return;
    }
    const update = record(message['update']);
    switch (update['sessionUpdate']) {
      case 'usage_update': {
        const used = count(update['used']);
        const size = count(update['size']);
        if (used !== undefined && size !== undefined && size > 0) {
          this.usage = { used, size };
          this.refresh();
        }
        return;
      }
      case 'config_option_update':
        this.options = selectOptions(update['configOptions']);
        this.refresh();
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
        this.context = editorContext.current();
        return this.reset();
      case 'send':
        return this.prompt(message.text, message.withFile, message.withSelection);
      case 'stop':
        return this.stop();
      case 'newChat':
        return this.newChat();
      case 'approve':
        return this.approve(message.requestId, message.choice);
      case 'answer':
        return this.answer(message.requestId, message.option, message.text);
      case 'decline':
        return this.answer(message.requestId, undefined, undefined);
      case 'openDiff':
        return this.openDiff(message.id);
      case 'setMode':
        return this.choose('mode', message.value);
      case 'setModel':
        return this.choose('model', message.value);
      case 'searchFiles':
        return this.searchFiles(message.seq, message.query);
      case 'openSetup':
        return this.openSetup();
      case 'closeSetup':
        return this.send({ type: 'setup', open: false });
      case 'dropProblems':
        return this.hand([]);
      case 'unqueue':
        return this.unqueue();
      case 'testConnection':
        return this.testConnection(message.draft, message.apiKey);
      case 'saveConnection':
        return this.saveConnection(message.draft, message.apiKey, message.models);
      case 'command':
        return this.command(message.name);
    }
  }

  /** Takes the waiting message out of the queue and gives its text back to the prompt. */
  private unqueue(): void {
    const queued = this.queued;
    if (queued !== undefined) {
      this.queued = undefined;
      this.host.returnToPrompt(queued.text);
      this.refresh();
    }
  }

  /**
   * A prompt of the user. While an answer is running it waits, in sight, and is sent as
   * the next prompt once that answer is done. It is never an answer to what the program
   * asks meanwhile: an approval or a question is answered where it is shown, or not at all.
   */
  private async prompt(prompt: string, withFile: boolean, withSelection: boolean): Promise<void> {
    const peer = this.peer;
    const sessionId = this.sessionId;
    if (peer === undefined || sessionId === undefined) {
      return;
    }
    if (this.running) {
      const text = this.queued === undefined ? prompt : `${this.queued.text}\n\n${prompt}`;
      this.queued = { text, withFile, withSelection };
      return this.refresh();
    }
    let done = false;
    const turn = ++this.turn;
    const context = editorContext.blocks(withFile, withSelection);
    const handed = this.handed;
    this.handed = undefined;
    const labels = handed === undefined ? context.labels : [...context.labels, label(handed)];
    this.running = true;
    this.apply(this.transcript.user(prompt, labels));
    this.refresh();
    const generation = this.generation;
    try {
      const told = handed === undefined ? [] : [{ type: 'text', text: block(handed) }];
      const blocks = [{ type: 'text', text: prompt }, ...told, ...context.blocks];
      const result = record(await peer.request('session/prompt', { sessionId, prompt: blocks }));
      if (generation !== this.generation || turn !== this.turn) {
        return;
      }
      this.abandonAsked();
      this.apply(this.transcript.settle());
      if (result['stopReason'] === 'cancelled') {
        this.apply(this.transcript.notice('info', 'Stopped', 'You stopped this answer.'));
      } else {
        done = true;
      }
    } catch (error) {
      if (generation !== this.generation || turn !== this.turn || error instanceof ConnectionClosed) {
        return;
      }
      this.abandonAsked();
      this.apply(this.transcript.settle());
      this.apply(this.transcript.notice('error', 'The request failed', describe(error)));
    } finally {
      if (generation === this.generation && turn === this.turn) {
        this.running = false;
        const next = this.queued;
        if (next !== undefined && done) {
          this.queued = undefined;
          void this.prompt(next.text, next.withFile, next.withSelection);
        } else {
          // Stopped or failed: what was to follow is the user's to send again, or not.
          this.unqueue();
          this.refresh();
        }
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

  async newChat(): Promise<void> {
    if (this.blocked !== undefined || this.peer === undefined) {
      return this.start(this.folder);
    }
    this.stop();
    this.turn += 1;
    this.unqueue();
    const previous = this.sessionId;
    this.sessionId = undefined;
    this.running = false;
    this.transcript = this.emptyTranscript();
    this.usage = undefined;
    if (previous !== undefined && this.info?.canCloseSessions === true) {
      this.peer.request('session/close', { sessionId: previous }).catch(() => undefined);
    }
    try {
      await this.openSession();
    } catch (error) {
      this.fail('A new chat could not be opened', describe(error));
    }
  }

  private approve(requestId: string, choice: string): void {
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

  private async openDiff(itemId: string): Promise<void> {
    const diff = this.transcript.diff(itemId);
    const item = this.transcript.snapshot().find((candidate) => candidate.id === itemId);
    if (diff !== undefined && item?.kind === 'tool') {
      await this.diffs.open(diff, item.diff?.label ?? diff.path, this.waitsFor(itemId) ? itemId : undefined);
    }
  }

  private async choose(category: string, value: string): Promise<void> {
    const option = this.options.find((candidate) => candidate.category === category);
    const offered = option?.groups.some((group) => group.options.some((entry) => entry.value === value));
    if (option === undefined || offered !== true || this.peer === undefined || this.sessionId === undefined) {
      return;
    }
    try {
      const params = { sessionId: this.sessionId, configId: option.id, value };
      const answer = record(await this.peer.request('session/set_config_option', params));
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

  // ----- model connections -----

  private scope(): Record<string, string> {
    return this.sessionId === undefined ? {} : { sessionId: this.sessionId };
  }

  async openSetup(): Promise<void> {
    if (this.peer === undefined || !this.frame().canSetUp) {
      return;
    }
    try {
      const listed = connectionList(await this.peer.request(`${EXTENSION_PREFIX}connections/list`, this.scope()));
      this.send({ type: 'setup', open: true, active: listed.active, connections: listed.connections });
    } catch (error) {
      this.send({ type: 'setup', open: true, error: describe(error) });
    }
  }

  /**
   * The key goes from the form straight into this one request and from there into the
   * credential store of the operating system. It is not kept, logged or written anywhere
   * by the extension.
   */
  private submitted(draft: ConnectionDraft, apiKey: string): Record<string, unknown> {
    return { ...this.scope(), connection: draft, ...(apiKey === '' ? {} : { apiKey }) };
  }

  private async testConnection(draft: ConnectionDraft, apiKey: string): Promise<void> {
    if (this.peer === undefined) {
      return;
    }
    try {
      const params = this.submitted(draft, apiKey);
      const result = testResult(await this.peer.request(`${EXTENSION_PREFIX}connections/test`, params));
      this.send({ type: 'tested', result });
    } catch (error) {
      this.send({ type: 'tested', result: { ok: false, error: describe(error), warning: undefined, models: [] } });
    }
  }

  private async saveConnection(draft: ConnectionDraft, apiKey: string, models: readonly string[]): Promise<void> {
    if (this.peer === undefined) {
      return;
    }
    try {
      const params = { ...this.submitted(draft, apiKey), models };
      await this.peer.request(`${EXTENSION_PREFIX}connections/save`, params);
      this.send({ type: 'saved' });
      this.send({ type: 'setup', open: false });
    } catch (error) {
      this.send({ type: 'saved', error: describe(error) });
    }
  }

  // ----- commands of the view that only the editor can carry out -----

  private async command(name: HostCommand): Promise<void> {
    switch (name) {
      case 'restart':
        return this.start(this.folder);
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
      case 'pickFolder': {
        const picked = await vscode.window.showWorkspaceFolderPick({
          placeHolder: 'Folder for a new chat',
        });
        if (picked !== undefined && picked.uri.scheme === 'file' && picked !== this.folder) {
          await this.start(picked);
        }
      }
    }
  }
}

function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
