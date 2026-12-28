// The part of the program that knows GitLab pipeline files, as a process of its own. It has
// nothing to do with a chat: it asks no model, writes nothing and needs no connection.

import { type ChildProcessWithoutNullStreams, spawn } from 'node:child_process';
import { isRecord } from '../shared/read';
import { Decoder, encode } from './wire';

/** How long an answer may take before the editor goes on without it. */
const ANSWER_MS = 5_000;
const EXIT_GRACE_MS = 2_000;

export interface ServerEvents {
  notification(method: string, params: Record<string, unknown>): void;
  log(line: string): void;
  /** The process is gone without having been asked to go. `served` if it ever answered. */
  gone(served: boolean): void;
}

export class Server {
  private readonly child: ChildProcessWithoutNullStreams;
  private readonly decoder = new Decoder();
  private readonly waiting = new Map<number, (result: unknown) => void>();
  private next = 1;
  private over = false;
  private served = false;

  constructor(executable: string, cwd: string, private readonly events: ServerEvents) {
    // No shell and fixed arguments: nothing a workspace contains ends up on a command line.
    this.child = spawn(executable, ['gitlab', 'lsp'], { cwd, env: process.env, shell: false, windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] });
    this.child.stdout.on('data', (chunk: Buffer) => this.read(chunk));
    this.child.stderr.setEncoding('utf8');
    this.child.stderr.on('data', (text: string) => events.log(text.trimEnd()));
    // A closed pipe is reported by `exit`; without a listener it would be an uncaught error.
    this.child.stdin.on('error', () => undefined);
    this.child.on('error', (error) => {
      events.log(error.message);
      this.end();
    });
    this.child.on('exit', () => this.end());
  }

  private read(chunk: Buffer): void {
    try {
      for (const text of this.decoder.push(chunk)) {
        this.receive(JSON.parse(text));
      }
    } catch (error) {
      this.events.log(`an answer could not be read: ${String(error)}`);
      this.child.kill();
    }
  }

  private receive(message: unknown): void {
    if (!isRecord(message)) {
      return;
    }
    const { id, method, params, result, error } = message;
    if (typeof method === 'string') {
      this.events.notification(method, isRecord(params) ? params : {});
    } else if (typeof id === 'number') {
      this.served = true;
      if (isRecord(error)) {
        this.events.log(`an answer failed: ${String(error['message'])}`);
      }
      this.settle(id, result);
    }
  }

  private settle(id: number, result: unknown): void {
    const done = this.waiting.get(id);
    this.waiting.delete(id);
    done?.(result);
  }

  private end(): void {
    if (this.over) {
      return;
    }
    this.over = true;
    this.release();
    this.events.gone(this.served);
  }

  private release(): void {
    for (const id of [...this.waiting.keys()]) {
      this.settle(id, undefined);
    }
  }

  notify(method: string, params: Record<string, unknown>): void {
    if (!this.over && this.child.stdin.writable) {
      this.child.stdin.write(encode({ method, params }));
    }
  }

  /** The answer, or nothing if there is none: help that is late or missing is no error. */
  async ask(method: string, params: Record<string, unknown>): Promise<unknown> {
    if (this.over || !this.child.stdin.writable) {
      return undefined;
    }
    const id = this.next;
    this.next += 1;
    return new Promise((done) => {
      const timer = setTimeout(() => this.settle(id, undefined), ANSWER_MS);
      this.waiting.set(id, (result) => {
        clearTimeout(timer);
        done(result);
      });
      this.child.stdin.write(encode({ id, method, params }));
    });
  }

  /** Ends the process: it stops when its input closes, and is killed if it does not. */
  stop(): void {
    if (this.over) {
      return;
    }
    this.over = true;
    this.release();
    this.child.stdin.end();
    const timer = setTimeout(() => this.child.kill('SIGKILL'), EXIT_GRACE_MS);
    timer.unref();
    this.child.once('exit', () => clearTimeout(timer));
  }
}
