// How the workbench says things: a version that moves, a run that waits, a guess. One place,
// so that the same fact reads the same in the strip, in the tab and beside a line of code.

import type { Handed } from './workbenchMessages';
import type { Certainty, Origin, PlanStep, RunState, StrategyPlan, SyncAnswer, VersionUse } from './workbench';

/** How a version is held, in words somebody new to pipelines understands. */
export function pinWords(use: Pick<VersionUse, 'pin' | 'written'> & Partial<Pick<VersionUse, 'kind' | 'locked'>>): string {
  const written = use.written ?? '';
  if (inVariable(use)) {
    return 'comes from a variable';
  }
  if (use.locked !== undefined) {
    return `held at ${use.locked} by the lock file`;
  }
  switch (use.pin) {
    case 'tag':
      return `stays at ${written}`;
    case 'commit':
      return `stays at commit ${written.slice(0, 8)}`;
    case 'branch':
      return `moves with every merge into ${written}`;
    case 'latest':
      return 'moves with every new version';
    case 'range':
      return `moves within ${written}`;
    case 'none':
      return use.kind === 'image' ? 'takes whatever is newest when the job starts' : use.kind === 'package' ? 'takes the newest version at every install' : use.kind === 'provider' ? 'takes the newest version at every init' : 'moves with every merge into the default branch';
  }
}

/** Whether the version is not written here at all, but held in a variable of the pipeline. */
export function inVariable(use: Pick<VersionUse, 'written'>): boolean {
  return use.written?.includes('$') === true;
}

/** Whether what is used changes without a change here. */
export function moves(use: Pick<VersionUse, 'pin'>): boolean {
  return use.pin === 'branch' || use.pin === 'latest' || use.pin === 'none' || use.pin === 'range';
}

export function useStateWords(use: Pick<VersionUse, 'state' | 'newest'> & Partial<Pick<VersionUse, 'kind' | 'written'>>): string {
  switch (use.state) {
    case 'current':
      return 'Up to date';
    case 'outdated':
      return use.newest === undefined ? 'Outdated' : `Outdated, newest is ${use.newest}`;
    case 'moving':
      return 'Not pinned';
    case 'missing':
      return use.kind === 'provider' ? 'The lock file does not have this version' : 'This version does not exist';
    case 'unknown':
      // Nothing is wrong in either case: it is only not something that can be told from here.
      return inVariable(use) ? 'Decided when the pipeline runs' : use.kind === 'image' ? 'Newer tags are not looked up for images' : 'Newest version not known';
  }
}

export const RUN_WORDS: Readonly<Record<RunState, string>> = {
  created: 'Created',
  waiting: 'Waiting',
  pending: 'Waiting for a runner',
  running: 'Running',
  success: 'Passed',
  failed: 'Failed',
  canceled: 'Canceled',
  skipped: 'Skipped',
  manual: 'Waits for a click',
};

/** Whether a run can still change by itself, which is when it is worth asking again. */
export function isLive(state: RunState): boolean {
  return state === 'created' || state === 'waiting' || state === 'pending' || state === 'running';
}

export const CERTAINTY_WORDS: Readonly<Record<Certainty, string>> = {
  stated: 'Confirmed by you',
  read: 'Read from a file',
  guessed: 'A guess',
};

export const ORIGIN_WORDS: Readonly<Record<Origin, string>> = {
  private: 'Your own setting',
  shared: 'Shared in the repository',
  guessed: 'Recognised, not confirmed',
};

export function seconds(value: number): string {
  const whole = Math.round(value);
  if (whole < 60) {
    return `${whole} s`;
  }
  const minutes = Math.floor(whole / 60);
  return minutes < 60 ? `${minutes} min ${whole % 60} s` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

/** How long ago a time of the server was, in a few words. Empty where the time cannot be read. */
export function since(time: string, now: number): string {
  const at = Date.parse(time);
  if (Number.isNaN(at)) {
    return '';
  }
  const minutes = Math.max(0, Math.round((now - at) / 60_000));
  if (minutes < 1) {
    return 'just now';
  }
  if (minutes < 60) {
    return `${minutes} min ago`;
  }
  const hours = Math.round(minutes / 60);
  if (hours < 24) {
    return `${hours} h ago`;
  }
  const days = Math.round(hours / 24);
  return days === 1 ? 'yesterday' : `${days} days ago`;
}

export function plural(amount: number, one: string, many = `${one}s`): string {
  return `${amount} ${amount === 1 ? one : many}`;
}

/** The parts of a name for a branch: what is fixed, and what the user fills in. */
export type NamePart = { readonly fixed: string } | { readonly field: string };

/** Splits `feature/{ticket}-{text}` into its fixed pieces and its fields. */
export function nameParts(template: string): NamePart[] {
  const parts: NamePart[] = [];
  for (const piece of template.split(/(\{[A-Za-z][\w-]*\})/)) {
    if (piece === '') {
      continue;
    }
    parts.push(/^\{[A-Za-z][\w-]*\}$/.test(piece) ? { field: piece.slice(1, -1) } : { fixed: piece });
  }
  return parts;
}

/** Of the words a user types, so many characters end up in the name. */
const MAX_SLUG = 60;

const FOLDED: Readonly<Record<string, string>> = {
  ä: 'ae', ö: 'oe', ü: 'ue', ß: 'ss',
  à: 'a', á: 'a', â: 'a', ã: 'a', å: 'a',
  è: 'e', é: 'e', ê: 'e', ë: 'e',
  ì: 'i', í: 'i', î: 'i', ï: 'i',
  ò: 'o', ó: 'o', ô: 'o', õ: 'o', ø: 'o',
  ù: 'u', ú: 'u', û: 'u',
  ç: 'c', ñ: 'n',
};

function plainWord(word: string): string {
  let clean = '';
  for (const c of word.toLowerCase()) {
    const folded = FOLDED[c];
    if (folded !== undefined) {
      clean += folded;
    } else if (/[\p{L}\p{N}]/u.test(c)) {
      clean += c;
    } else if (c === '.' || c === '_') {
      if (clean !== '' && !/[-._]$/.test(clean)) {
        clean += c;
      }
    } else if (clean !== '' && !clean.endsWith('-')) {
      clean += '-';
    }
  }
  return clean.replace(/[-._]+$/, '');
}

/**
 * What is typed into a field, as it will stand in the name of a branch: `Fix the login
 * (ABC-12)` becomes `fix-the-login-ABC-12`. The program makes the name by the same rule, and
 * has the last word; this one is for seeing the name while typing.
 */
export function namePiece(typed: string): string {
  let slug = '';
  for (const word of typed.split(/[\s/\\,;:()[\]{}"']+/)) {
    const clean = /^[A-Z]{2,}-\d+$/.test(word) ? word : plainWord(word);
    if (clean === '') {
      continue;
    }
    if (Array.from(slug).length + Array.from(clean).length + 1 > MAX_SLUG && slug !== '') {
      break;
    }
    slug += (slug === '' ? '' : '-') + Array.from(clean).slice(0, MAX_SLUG).join('');
  }
  return slug;
}

export interface BuiltName {
  readonly name: string;
  /** Why the name cannot be used yet, as the next thing to do. Empty when it can. */
  readonly problem: string;
}

/** Whether Git, a file system and a command line all take `name` as a branch or tag. */
export function isRefName(name: string): boolean {
  return (
    name !== '' &&
    name.length <= 200 &&
    !name.startsWith('-') &&
    !name.startsWith('refs/') &&
    !name.endsWith('.') &&
    name !== '@' &&
    name.toUpperCase() !== 'HEAD' &&
    !/[\u0000-\u001f\u007f ~^:?*[\\\ufffd]/.test(name) &&
    !name.includes('..') &&
    !name.includes('@{') &&
    name.split('/').every((part) => part !== '' && !part.startsWith('.') && !/\.lock$/i.test(part))
  );
}

/** The name among `taken` that stands in the way: the same in any capitals, or one that would have to be a folder. */
export function collision(name: string, taken: readonly string[]): string | undefined {
  const wanted = name.toLowerCase();
  return taken.find((other) => {
    const known = other.toLowerCase();
    return wanted === known || wanted.startsWith(`${known}/`) || known.startsWith(`${wanted}/`);
  });
}

/**
 * The name a branch would get, and what is still missing. A field without a value is left
 * open when `open` names it: `{user}` is filled in by the program from what Git knows.
 */
export function branchName(template: string, values: Readonly<Record<string, string>>, taken: readonly string[] = [], open: readonly string[] = []): BuiltName {
  let missing: string | undefined;
  const name = nameParts(template.trim())
    .map((part) => {
      if ('fixed' in part) {
        return part.fixed;
      }
      const piece = namePiece(values[part.field] ?? '');
      if (piece === '') {
        if (open.includes(part.field)) {
          return `{${part.field}}`;
        }
        missing ??= part.field;
      }
      return piece;
    })
    .join('');
  if (missing !== undefined) {
    return { name, problem: missing === 'text' ? 'Say in a few words what the branch is for.' : `The ${missing} is still missing.` };
  }
  const whole = !name.includes('{');
  if (whole && !isRefName(name)) {
    return { name, problem: 'This is not a name a branch can have.' };
  }
  const other = whole ? collision(name, taken) : undefined;
  if (other !== undefined) {
    return { name, problem: other.toLowerCase() === name.toLowerCase() ? 'A branch with this name exists already.' : `The branch ${other} stands in the way of this name.` };
  }
  return { name, problem: '' };
}

/** How far a plan is, in words that count nothing down. */
export function planProgress(plan: StrategyPlan): string {
  const all = plan.steps.length;
  const done = plan.steps.filter((step) => step.state === 'done').length;
  if (all === 0) {
    return 'Nothing to do on this way.';
  }
  return done === all ? `All ${plural(all, 'step')} are done.` : `${done} of ${plural(all, 'step')} ${done === 1 ? 'is' : 'are'} done.`;
}

/** The step to look at next: the first one that is open and waits for nothing. */
export function nextStep(plan: StrategyPlan): PlanStep | undefined {
  const open = (id: string): boolean => plan.steps.some((step) => step.id === id && step.state !== 'done');
  const waiting = plan.steps.filter((step) => step.state !== 'done');
  return waiting.find((step) => !(step.after ?? []).some(open)) ?? waiting[0];
}

/** What became of the tasks of a change, in one sentence, and whether all of them are with a chat. */
export function tasksSaid(handed: readonly Handed[]): { readonly text: string; readonly tone: 'ok' | 'warn' } {
  const had = handed.filter((how) => how.already === true).length;
  const started = handed.filter((how) => how.state === 'started' && how.already !== true).length;
  const composed = handed.filter((how) => how.state === 'composed').length;
  const waiting = handed.length - had - started - composed;
  const parts = [
    started > 0 ? (started === 1 ? 'A chat is working on ' + (handed.length === 1 ? 'it' : '1 task') : `${started} chats are working, one on each task`) : '',
    composed > 0 ? `${composed === 1 && handed.length === 1 ? 'It stands' : plural(composed, 'task') + (composed === 1 ? ' stands' : ' stand')} unsent in the prompt of ${composed === 1 ? 'a chat' : 'chats'}` : '',
    waiting > 0 ? (handed.length === 1 ? 'No chat was opened for it' : `${plural(waiting, 'task')} got no chat`) : '',
    had > 0 ? (handed.length === 1 ? 'A chat was open on it already, so no second one was opened' : `${plural(had, 'task')} had a chat open already`) : '',
  ].filter((part) => part !== '');
  return { text: `${parts.join('. ')}.`, tone: composed + waiting > 0 ? 'warn' : 'ok' };
}

/**
 * What the button of a change with tasks would start if it were pressed right now, counted
 * from what the window said. `go` is what the button says: `undefined` as the program worded
 * it, because every task starts, and `null` for no button, because no task would reach a
 * chat by it. `text` says in a sentence where the tasks go, when they do not all start.
 */
export function tasksAhead(ahead: readonly Handed[]): { readonly go: string | null | undefined; readonly text?: string; readonly tone: 'ok' | 'warn' } {
  const all = ahead.length;
  const had = ahead.filter((how) => how.already === true).length;
  const started = ahead.filter((how) => how.state === 'started' && how.already !== true).length;
  const composed = ahead.filter((how) => how.state === 'composed').length;
  const waiting = all - had - started - composed;
  if (started === all) {
    return { go: undefined, tone: 'ok' };
  }
  const go = started > 0 ? `Start ${started} of ${all} Chats` : composed === 0 ? null : composed === all ? 'Hand Over Unsent' : `Hand Over ${composed} of ${all} Unsent`;
  const tone = composed + waiting > 0 ? 'warn' : 'ok';
  // A task is longer than a window, and what becomes of it stands below it: it is said above as well.
  if (all === 1) {
    return { go, text: had > 0 ? 'This task has a chat that is open.' : composed > 0 ? 'The task waits unsent in its chat.' : 'The task gets no chat from here.', tone };
  }
  const parts = [
    started > 0 ? `${started} of ${all} tasks ${started === 1 ? 'starts' : 'start'} with the button` : '',
    composed > 0 ? `${plural(composed, 'task')} ${composed === 1 ? 'waits unsent in its chat' : 'wait unsent in their chats'}` : '',
    waiting > 0 ? `${plural(waiting, 'task')} ${waiting === 1 ? 'gets' : 'get'} no chat from here` : '',
    had > 0 ? (had === all ? 'Each of these tasks has a chat that is open' : `${plural(had, 'task')} ${had === 1 ? 'has' : 'have'} a chat that is open`) : '',
  ].filter((part) => part !== '');
  return { go, text: `${parts.join('. ')}.`, tone };
}

/**
 * What the state of a tag means for whoever is about to choose it by name. Empty where it is
 * as on the server, and where the server was not asked: then nothing is known to differ.
 */
export function tagNote(sync: SyncAnswer | undefined, name: string): string {
  if (sync?.basis !== 'server') {
    return '';
  }
  const group = sync.tags.find((one) => one.entries.some((entry) => entry.name === name));
  return group?.state === 'differs' ? 'another commit here' : group?.state === 'onlyThere' ? 'not fetched' : '';
}

/**
 * How far a branch and the one it goes to are apart, without the words of Git: what the
 * branch has of its own, and what the other one got since.
 */
export function apartWords(own: number, since: number, other: string): string {
  const mine = own === 0 ? 'Nothing of your own yet' : `${plural(own, 'commit')} of your own`;
  return since === 0 ? mine : `${mine} \u00b7 ${since} new in ${other}`;
}

/** What the tab says when names are not as on the server. Empty for none. */
export function differWords(amount: number): string {
  return amount <= 0 ? '' : `${amount} ${amount === 1 ? 'differs' : 'differ'}`;
}
