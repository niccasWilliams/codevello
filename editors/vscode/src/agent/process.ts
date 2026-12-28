// The codevello program as a child process: started without a shell, talked to over its
// standard streams, and stopped together with everything it started.

import { type ChildProcessWithoutNullStreams, spawn } from 'node:child_process';
import { accessSync, chmodSync, constants } from 'node:fs';
import { join } from 'node:path';
import { type Frame, LineDecoder } from './framing';

/** How long the program gets to end by itself once its input is closed. */
const EXIT_GRACE_MS = 3_000;
/** Lines of standard error kept to explain a crash. */
const KEPT_LOG_LINES = 20;

export interface AgentProcessEvents {
  frame(frame: Frame): void;
  /** A line the program wrote to standard error. It redacts secrets itself. */
  log(line: string): void;
  /** The program is gone. `expected` when this side asked for it. */
  exit(info: ExitInfo): void;
}

export interface ExitInfo {
  readonly expected: boolean;
  readonly code: number | null;
  readonly signal: string | null;
  /** Set when the program could not be started at all. */
  readonly spawnError?: string;
  readonly lastLog: readonly string[];
}

export interface StartOptions {
  readonly executable: string;
  /** Where the program starts. Not a workspace: each session names its own directory. */
  readonly cwd: string;
  readonly env: NodeJS.ProcessEnv;
}

/** Makes sure the file may be executed: a package unpacked without modes loses the bit. */
export function ensureExecutable(path: string): void {
  if (process.platform === 'win32') {
    return;
  }
  try {
    accessSync(path, constants.X_OK);
  } catch {
    try {
      chmodSync(path, 0o755);
    } catch {
      // Starting it reports the reason better than this could.
    }
  }
}

export class AgentProcess {
  private readonly child: ChildProcessWithoutNullStreams;
  private readonly decoder = new LineDecoder();
  private readonly lastLog: string[] = [];
  private stopping = false;
  private exited = false;
  private spawnError: string | undefined;
  private logRemainder = '';

  constructor(options: StartOptions, events: AgentProcessEvents) {
    // No shell and a fixed argument: nothing a workspace contains ends up on a command line.
    this.child = spawn(options.executable, ['acp'], {
      cwd: options.cwd,
      env: options.env,
      shell: false,
      windowsHide: true,
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    this.child.stdout.on('data', (chunk: Buffer) => {
      for (const frame of this.decoder.push(chunk)) {
        events.frame(frame);
      }
    });
    this.child.stderr.setEncoding('utf8');
    this.child.stderr.on('data', (text: string) => {
      const lines = (this.logRemainder + text).split(/\r?\n/);
      this.logRemainder = lines.pop() ?? '';
      for (const line of lines) {
        this.remember(line);
        events.log(line);
      }
    });
    // A closed pipe is reported by `exit`; without a listener it would be an uncaught error.
    this.child.stdin.on('error', () => undefined);
    this.child.on('error', (error) => {
      this.spawnError = error.message;
      this.finish(events, null, null);
    });
    this.child.on('exit', (code, signal) => this.finish(events, code, signal));
  }

  private remember(line: string): void {
    if (line.trim() === '') {
      return;
    }
    this.lastLog.push(line);
    if (this.lastLog.length > KEPT_LOG_LINES) {
      this.lastLog.shift();
    }
  }

  private finish(events: AgentProcessEvents, code: number | null, signal: string | null): void {
    if (this.exited) {
      return;
    }
    this.exited = true;
    if (this.logRemainder !== '') {
      this.remember(this.logRemainder);
      events.log(this.logRemainder);
    }
    events.exit({
      expected: this.stopping,
      code,
      signal,
      ...(this.spawnError === undefined ? {} : { spawnError: this.spawnError }),
      lastLog: [...this.lastLog],
    });
  }

  /** Writes one line; `false` when the program no longer takes input. */
  write(line: string): boolean {
    if (this.exited || this.stopping || !this.child.stdin.writable) {
      return false;
    }
    this.child.stdin.write(line);
    return true;
  }

  get running(): boolean {
    return !this.exited;
  }

  /** The system's number of the process, for a test that ends it from outside. */
  get id(): number | undefined {
    return this.child.pid;
  }

  /**
   * Ends the program. Closing its input is the polite way: it then stops its turns and the
   * commands they started. If it does not end in time, it is killed with its children.
   */
  stop(): void {
    if (this.exited || this.stopping) {
      return;
    }
    this.stopping = true;
    this.child.stdin.end();
    const timer = setTimeout(() => this.kill(), EXIT_GRACE_MS);
    timer.unref();
    this.child.once('exit', () => clearTimeout(timer));
  }

  private kill(): void {
    const pid = this.child.pid;
    if (this.exited || pid === undefined) {
      return;
    }
    if (process.platform === 'win32') {
      // Windows has no process groups to signal; taskkill walks the tree.
      const root = process.env['SystemRoot'] ?? 'C:\\Windows';
      const taskkill = join(root, 'System32', 'taskkill.exe');
      const killer = spawn(taskkill, ['/PID', String(pid), '/T', '/F'], {
        shell: false,
        windowsHide: true,
        stdio: 'ignore',
      });
      killer.on('error', () => this.child.kill());
    } else {
      this.child.kill('SIGKILL');
    }
  }
}
