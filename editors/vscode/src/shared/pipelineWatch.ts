// When the pipeline part asks the server again, and what becomes of a run that has just
// appeared. Nothing here draws or asks by itself, so that all of it can be tried without a page.

import type { PipelineRun } from './workbench';
import { since } from './workbenchWords';

/** How often something that goes on is asked for again, and how often what is at rest. */
export interface Pace {
  readonly live: number;
  /** Left out, something at rest is not asked for again until somebody says so. */
  readonly calm?: number;
}

/** The run in sight: every few seconds while it goes on, and not at all once it is over. */
export const RUN_PACE: Pace = { live: 5_000 };
/** The list of runs, which is where a new one shows: seldom, and more seldom while nothing runs. */
export const RUNS_PACE: Pace = { live: 15_000, calm: 30_000 };
/** The log of a job that is still writing it. */
export const LOG_PACE: Pace = { live: 4_000 };
/** However often something failed, it is asked for again after this long at the latest. */
export const LONGEST_MS = 5 * 60_000;
/** A look this soon after the last one brings nothing new. */
const SOONEST_MS = 1_000;

/**
 * What a look brought: something that goes on, something at rest, or nothing. `off` is a look
 * that nobody waited for any more, and says nothing about the server.
 */
export type Heard = 'live' | 'calm' | 'off' | { readonly failed: true; readonly retryAfter?: number };

/**
 * How long to wait until the next look. Every failure in a row doubles the wait, and a server
 * that asks for a pause gets at least that. `undefined` means: not again by itself.
 */
export function nextLook(pace: Pace, heard: Heard, failures: number): number | undefined {
  if (heard === 'off') {
    return undefined;
  }
  if (heard === 'live') {
    return pace.live;
  }
  if (heard === 'calm') {
    return pace.calm;
  }
  const backed = Math.min(LONGEST_MS, (pace.calm ?? pace.live) * 2 ** Math.min(failures, 10));
  return Math.max(backed, heard.retryAfter === undefined ? 0 : heard.retryAfter * 1000 + SOONEST_MS);
}

export interface Timers {
  set(act: () => void, ms: number): unknown;
  clear(timer: unknown): void;
  now(): number;
}

const CLOCK: Timers = { set: (act, ms) => setTimeout(act, ms), clear: (timer) => clearTimeout(timer as ReturnType<typeof setTimeout>), now: () => Date.now() };

/**
 * Looks again and again while somebody watches, at the pace of what it heard last. It never
 * asks twice at once, backs off while the server fails or asks for a pause, and asks nothing
 * once nobody watches.
 */
export class Looker {
  private timer: unknown;
  private watching = false;
  private asking = false;
  /** A look was wanted while one was under way. */
  private wanted = false;
  private failures = 0;
  private heardAt: number | undefined;
  private dueAt: number | undefined;

  constructor(
    private readonly pace: Pace,
    private readonly look: () => Promise<Heard>,
    private readonly timers: Timers = CLOCK,
  ) {}

  /** When an answer came last, whatever it was. */
  get looked(): number | undefined {
    return this.heardAt;
  }

  /** How often in a row the server has failed. */
  get failing(): number {
    return this.failures;
  }

  /** When it looks next by itself, if it does. */
  get due(): number | undefined {
    return this.dueAt;
  }

  /** Somebody watches: looks now, unless an answer is as good as new. */
  watch(): void {
    this.watching = true;
    const age = this.heardAt === undefined ? Infinity : this.timers.now() - this.heardAt;
    this.after(age < SOONEST_MS ? SOONEST_MS - age : 0);
  }

  /** Nobody watches: what was planned is dropped. */
  unwatch(): void {
    this.watching = false;
    this.drop();
  }

  /** Looks now, because somebody asked or something was changed. What failed before is forgotten. */
  again(): void {
    this.failures = 0;
    if (this.watching) {
      this.after(0);
    }
  }

  private drop(): void {
    this.timers.clear(this.timer);
    this.timer = undefined;
    this.dueAt = undefined;
  }

  private after(ms: number): void {
    this.drop();
    if (this.asking) {
      this.wanted = true;
      return;
    }
    this.dueAt = this.timers.now() + ms;
    this.timer = this.timers.set(() => void this.ask(), ms);
  }

  private async ask(): Promise<void> {
    this.timer = undefined;
    this.dueAt = undefined;
    this.asking = true;
    let heard: Heard;
    try {
      heard = await this.look();
    } catch {
      heard = { failed: true };
    }
    this.asking = false;
    if (heard !== 'off') {
      this.heardAt = this.timers.now();
      this.failures = typeof heard === 'object' ? this.failures + 1 : 0;
    }
    if (!this.watching) {
      return;
    }
    if (this.wanted) {
      this.wanted = false;
      return this.after(0);
    }
    const wait = nextLook(this.pace, heard, this.failures);
    if (wait !== undefined) {
      this.after(wait);
    }
  }
}

/** The runs that were not in the list before, the newest first. The first list has none. */
export function arrived(known: readonly PipelineRun[] | undefined, runs: readonly PipelineRun[]): PipelineRun[] {
  if (known === undefined) {
    return [];
  }
  const newest = known.reduce((most, run) => Math.max(most, run.id), 0);
  return runs.filter((run) => run.id > newest).sort((a, b) => b.id - a.id);
}

/**
 * Whether the page moves on to a run that has just appeared. Only for somebody who looked at
 * the newest run and has nothing open: anybody else reads something, and is told instead.
 */
export function follows(shown: number | undefined, known: readonly PipelineRun[], busy: boolean): boolean {
  const newest = known.reduce((most, run) => Math.max(most, run.id), 0);
  return !busy && (shown === undefined || shown >= newest);
}

const SOURCES: Readonly<Record<string, string>> = {
  push: 'push',
  web: 'started by hand',
  schedule: 'schedule',
  api: 'API',
  trigger: 'trigger',
  pipeline: 'another pipeline',
  parent_pipeline: 'another pipeline',
  merge_request_event: 'merge request',
  external_pull_request_event: 'pull request',
  chat: 'chat command',
  webide: 'Web IDE',
};

/** What started a run, in a word or two. */
export function sourceWords(source: string | undefined): string {
  return source === undefined ? '' : (SOURCES[source] ?? source.replace(/_/g, ' '));
}

/** Who started a run, how and when, as far as it is known: the parts of one line. */
export function startFacts(run: Pick<PipelineRun, 'by' | 'source' | 'created'>, now: number): string[] {
  return [run.by ?? '', sourceWords(run.source), since(run.created, now)].filter((part) => part !== '');
}

/** How long ago the server was asked, said so that it need not be drawn anew every second. */
export function lookedWords(looked: number | undefined, now: number): string {
  if (looked === undefined) {
    return '';
  }
  const seconds = Math.max(0, Math.round((now - looked) / 1000));
  if (seconds < 10) {
    return 'Looked just now';
  }
  if (seconds < 60) {
    return `Looked ${Math.floor(seconds / 10) * 10} s ago`;
  }
  const minutes = Math.floor(seconds / 60);
  return minutes < 60 ? `Looked ${minutes} min ago` : `Looked ${Math.floor(minutes / 60)} h ago`;
}
