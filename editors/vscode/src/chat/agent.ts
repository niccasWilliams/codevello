// The program of a window: one `codevello acp` for all its chats.
//
// It is started with the first chat, greeted, and started again when it ends without being
// asked to. What it says about a chat goes to whoever keeps the chats; nothing here knows
// what a chat is.

import { mkdirSync } from 'node:fs';
import * as vscode from 'vscode';
import { program } from '../agent/program';
import { AgentProcess, ensureExecutable, type ExitInfo } from '../agent/process';
import { type AgentInfo, agentInfo, EXTENSION_PREFIX, PROTOCOL_VERSION } from '../agent/protocol';
import { ConnectionClosed, RpcPeer } from '../agent/rpc';
import type { Blocked } from '../shared/model';

/** How long the program gets to answer `initialize`. */
const START_TIMEOUT_MS = 20_000;

export interface AgentHost {
  readonly extensionDir: string;
  readonly storageDir: string;
  readonly version: string;
  log(line: string): void;
}

/** What the program said outside a chat, for whoever shows its settings. */
export interface Told {
  readonly method: string;
  readonly params: unknown;
}

/** How the program ended when nobody asked it to. */
export interface Ended {
  /** As a sentence part: `exit code 3` or `signal SIGKILL`. */
  readonly how: string;
  /** It had said what it is, so it ran before it ended. */
  readonly greeted: boolean;
  /** It keeps chats, so those that were open can be told again by the next one. */
  readonly keepsChats: boolean;
  readonly log: readonly string[];
}

/** Who is told what the program asks and says about chats, and that it is gone. */
export interface AgentEvents {
  asks(method: string, params: unknown): Promise<unknown>;
  tells(method: string, params: unknown): void;
  /** The program is gone, asked to or not: nothing of any chat runs or waits in it any more. */
  gone(): void;
  /** It ended without being asked to, after it had been greeted. What comes next is decided there. */
  ended(ended: Ended): void;
  /** What stands in the way of every chat changed. */
  changed(): void;
}

export class Agent {
  private process: AgentProcess | undefined;
  private peer: RpcPeer | undefined;
  private known: AgentInfo | undefined;
  /** Raised on every start, so answers of a program that was replaced are dropped. */
  private generation = 0;
  private wasAsked = false;
  /** Why no chat can be had right now, whichever it is. */
  private standsInTheWay: Blocked | undefined = { kind: 'starting' };
  private readonly told = new vscode.EventEmitter<Told>();
  /** Fires for what the program says about its settings: a server that changed, a sign-in that ended. */
  readonly onDidTell = this.told.event;

  constructor(
    private readonly host: AgentHost,
    private readonly events: AgentEvents,
  ) {}

  /** Whether the program was asked for in this window; before that, nothing is restarted. */
  get wasStarted(): boolean {
    return this.wasAsked;
  }

  get blocked(): Blocked | undefined {
    return this.standsInTheWay;
  }

  get info(): AgentInfo | undefined {
    return this.known;
  }

  /** The program runs and said what it is: what needs no chat can be asked of it. */
  get greeted(): boolean {
    return this.peer !== undefined && this.known !== undefined;
  }

  /** Whether the program offers a group of its own methods. */
  offers(extension: string): boolean {
    return this.known?.extensions[extension] !== undefined;
  }

  /** The system's number of the program's process, for a test that ends it from outside. */
  get programId(): number | undefined {
    return this.process?.id;
  }

  /** Counts the programs of this window: an answer that was waited for belongs to the one it was asked of. */
  get life(): number {
    return this.generation;
  }

  /** Says something the program itself did not, to those who follow what it says. */
  tell(method: string, params: unknown): void {
    this.told.fire({ method, params });
  }

  private block(blocked: Blocked | undefined): void {
    this.standsInTheWay = blocked;
    this.events.changed();
  }

  private fail(title: string, detail: string, log: readonly string[] = [], settings = false): void {
    this.block({ kind: 'failed', title, detail, log, settings });
  }

  /** Says that the program stays away, in the words of whoever decided so. */
  failed(title: string, detail: string, log: readonly string[] = []): void {
    this.fail(title, detail, log);
  }

  /**
   * Starts the program and greets it, unless something the user has to change is missing.
   * Says whether it is there to open chats in.
   */
  async start(): Promise<boolean> {
    this.wasAsked = true;
    this.stop();
    const generation = ++this.generation;
    this.known = undefined;
    if (!vscode.workspace.isTrusted) {
      this.block({ kind: 'untrusted' });
      return false;
    }
    this.block({ kind: 'starting' });
    const located = program(this.host.extensionDir);
    if (located.kind === 'missing') {
      this.fail('The codevello program was not found', located.reason, [], true);
      return false;
    }
    if (located.source === 'bundled') {
      ensureExecutable(located.path);
    }
    mkdirSync(this.host.storageDir, { recursive: true });
    this.host.log(`starting ${located.path} acp`);
    const configured = located.source === 'setting';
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
            this.exited(info, configured);
          }
        },
      },
    );
    this.process = child;
    const peer = new RpcPeer((line) => child.write(line), {
      request: (method, params) => this.events.asks(method, params),
      notification: (method, params) => this.events.tells(method, params),
      malformed: (reason) => this.host.log(`ignored ${reason}`),
    });
    this.peer = peer;
    try {
      await this.greet(peer);
    } catch (error) {
      if (generation === this.generation && !(error instanceof ConnectionClosed)) {
        this.fail('Codevello could not start', error instanceof Error ? error.message : String(error), [], configured);
        this.stop();
      }
      return false;
    }
    if (generation !== this.generation) {
      return false;
    }
    this.block(undefined);
    return true;
  }

  private async greet(peer: RpcPeer): Promise<void> {
    const greeting = peer.request('initialize', {
      protocolVersion: PROTOCOL_VERSION,
      clientCapabilities: {
        session: { notices: {}, compaction: {} },
        elicitation: { form: {} },
        // Reading shows the program what is not saved yet. It writes to the disk by itself.
        fs: { readTextFile: true, writeTextFile: false },
        // The settings show the MCP servers and the chat the commands in the background, so
        // the program reports when one of them changes.
        _meta: { 'codevello/extensions': { mcp: 1, commands: 1 } },
      },
      clientInfo: { name: 'codevello-vscode', title: 'Codevello for VS Code', version: this.host.version },
    });
    let timer: NodeJS.Timeout | undefined;
    const late = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error('The program did not answer. See the log for what it wrote.')), START_TIMEOUT_MS);
    });
    let info: AgentInfo;
    try {
      info = agentInfo(await Promise.race([greeting, late]));
    } finally {
      clearTimeout(timer);
    }
    if (info.protocolVersion !== PROTOCOL_VERSION) {
      throw new Error(
        `The program speaks version ${info.protocolVersion ?? 'unknown'} of the editor ` +
          `protocol and this extension version ${PROTOCOL_VERSION}. Update whichever is older.`,
      );
    }
    this.known = info;
  }

  private exited(info: ExitInfo, configured: boolean): void {
    const greeted = this.known;
    this.peer?.close('The agent ended.');
    this.peer = undefined;
    this.process = undefined;
    this.events.gone();
    if (info.expected) {
      return;
    }
    const log = info.lastLog;
    if (info.spawnError !== undefined) {
      this.fail('The codevello program could not be started', info.spawnError, log, configured);
      return;
    }
    const how = info.signal === null ? `exit code ${info.code ?? 'unknown'}` : `signal ${info.signal}`;
    if (greeted === undefined) {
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
    this.events.ended({ how, greeted: true, keepsChats: greeted.canOpenSessions, log });
  }

  /** Ends the program. Whoever keeps the chats is told that it is gone. */
  stop(): void {
    const ran = this.peer !== undefined || this.process !== undefined;
    this.generation += 1;
    this.peer?.close('The agent was stopped.');
    this.peer = undefined;
    this.process?.stop();
    this.process = undefined;
    if (ran) {
      this.events.gone();
    }
  }

  dispose(): void {
    this.stop();
    this.told.dispose();
  }

  /** A request of the protocol. Fails as a closed connection while the program is not there. */
  request(method: string, params: Record<string, unknown>, calledOff?: AbortSignal): Promise<unknown> {
    if (this.peer === undefined) {
      return Promise.reject(new ConnectionClosed('The codevello program is not running.'));
    }
    return this.peer.request(method, params, calledOff);
  }

  notify(method: string, params: Record<string, unknown>): void {
    this.peer?.notify(method, params);
  }

  /** One of the program's own methods, by its name without the prefix. */
  call(method: string, params: Record<string, unknown>, calledOff?: AbortSignal): Promise<unknown> {
    return this.request(`${EXTENSION_PREFIX}${method}`, params, calledOff);
  }
}
