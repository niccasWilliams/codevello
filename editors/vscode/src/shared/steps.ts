// How steps are said in words: several finished ones as one line, and the one that runs
// now as what the agent is doing. Pure, so the words are tested without a page.

import { plural } from './format';

/** What is known of a step: the protocol's category and the line the program gave it. */
export interface Step {
  readonly toolKind: string;
  readonly title: string;
}

type Sort = 'file' | 'lookup' | 'search' | 'command' | 'tool';

/** A file that was read is told apart from what was looked up elsewhere by the program's own title. */
function sort(step: Step): Sort {
  switch (step.toolKind) {
    case 'read':
      return /^Read (?!GitLab\b)/.test(step.title) ? 'file' : 'lookup';
    case 'search':
      return 'search';
    case 'execute':
      return 'command';
    default:
      return 'tool';
  }
}

const SAID: Readonly<Record<Sort, (count: number) => string>> = {
  file: (count) => `read ${plural(count, 'file')}`,
  lookup: (count) => `looked up ${plural(count, 'thing')}`,
  search: (count) => (count === 1 ? 'searched once' : `searched ${count.toLocaleString('en-US')} times`),
  command: (count) => `ran ${plural(count, 'command')}`,
  tool: (count) => `used ${plural(count, 'tool')}`,
};

/** `Read 6 files, ran 2 commands`: each sort once, in the order it first came up. */
export function stepsLine(steps: readonly Step[]): string {
  const counts = new Map<Sort, number>();
  for (const step of steps) {
    const kind = sort(step);
    counts.set(kind, (counts.get(kind) ?? 0) + 1);
  }
  const line = [...counts].map(([kind, count]) => SAID[kind](count)).join(', ');
  return line.charAt(0).toUpperCase() + line.slice(1);
}

/** The first word of a title of the program, as what is going on. */
const GOING_ON: Readonly<Record<string, string>> = {
  Read: 'Reading',
  List: 'Listing',
  Search: 'Searching for',
  Edit: 'Editing',
  Write: 'Writing',
  Change: 'Changing',
  Look: 'Looking',
  Propose: 'Proposing',
  Call: 'Calling',
  Run: 'Running',
  Ask: 'Asking',
};

/**
 * What a running step is doing, in plain words: `Running npm test`, `Reading src/app.ts`.
 * A title this does not know is said as it is.
 */
export function goingOn(step: Step): string {
  const title = step.title.trim();
  if (title.startsWith('$ ')) {
    return `Running ${title.slice(2)}`;
  }
  if (title.startsWith('Ask:')) {
    return 'Asking you';
  }
  const [first = '', ...rest] = title.split(' ');
  const verb = GOING_ON[first];
  return verb === undefined || rest.length === 0 ? title : `${verb} ${rest.join(' ')}`;
}

/** How long something has been going on: `8 s`, `1 min 5 s`. */
export function elapsed(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  return seconds < 60 ? `${seconds} s` : `${Math.floor(seconds / 60)} min ${seconds % 60} s`;
}

/**
 * How long steps took together, by the clock: steps that ran at the same time count once.
 * A step that does not say when it began counts with all of its time.
 */
export function spanned(steps: readonly { readonly startedAt?: number; readonly durationMs?: number }[]): number {
  const timed = steps.filter((step) => step.durationMs !== undefined && step.durationMs > 0);
  const placed = timed.filter((step) => step.startedAt !== undefined).map((step) => [step.startedAt ?? 0, (step.startedAt ?? 0) + (step.durationMs ?? 0)] as const);
  let total = timed.filter((step) => step.startedAt === undefined).reduce((sum, step) => sum + (step.durationMs ?? 0), 0);
  let end = Number.NEGATIVE_INFINITY;
  for (const [from, to] of placed.sort((a, b) => a[0] - b[0])) {
    total += Math.max(0, to - Math.max(from, end));
    end = Math.max(end, to);
  }
  return total;
}
