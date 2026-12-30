// The small picture of one branch against the branch new work starts from: a line for that
// branch, the point where this one left it, how far each went since, and where the branch is
// here and on the server. Only numbers and words are made here, from what the program
// counted. The page turns them into a drawing.

import type { Branch, SyncAnswer, SyncEntry, SyncState } from './workbench';

/** How wide and high the picture is, in the units of its drawing. */
export const LANE = { width: 250, height: 32, base: 9, own: 23, fork: 44, turn: 12 } as const;

/** No stretch is longer than this, however many commits it stands for. */
const LONGEST = 60;
/** How far the sign of the server stands from the one of this machine where they differ. */
const APART = 18;
/** How wide a letter of the words is, at the size they are drawn in. Rather too wide than too narrow. */
const LETTER = 6;
/** How far words stand from the sign or the end of the line they belong to. */
const AFTER_SIGN = 12;
const AFTER_LINE = 9;

/**
 * How long the line for `commits` is. Short for few and never much longer for many: the
 * picture says "a few" or "a lot", the number next to it says how many.
 */
export function stretch(commits: number): number {
  return commits <= 0 ? 0 : Math.min(LONGEST, Math.round(10 + 12 * Math.log2(commits + 1)));
}

export interface Point {
  readonly x: number;
  readonly y: number;
}

/**
 * Where the server has the branch, seen from where it is here. `same` is on the very commit,
 * `earlier` on the way to it, `later` beyond it, `apart` on commits of its own.
 */
export type ServerAt = 'same' | 'earlier' | 'later' | 'apart';

export interface Lane {
  /** Where the line of the other branch ends: beyond the fork if it got commits since. */
  readonly baseEnd: number;
  /** The newest commit of the branch. On the line of the other branch if it has none of its own. */
  readonly tip: Point;
  /** The branch has commits of its own, so its line leaves the other one. */
  readonly leaves: boolean;
  readonly here: boolean;
  readonly server?: Point & { readonly at: ServerAt };
  /** What stands at the end of each line, and what is read out. */
  readonly ownWords: string;
  readonly baseWords: string;
  /** The same words where they stand in the picture. None of them runs out of it. */
  readonly words: readonly Words[];
  readonly said: string;
}

export interface Words extends Point {
  readonly text: string;
}

/** Whether `text` fits into the picture from `x` on. */
function fits(text: string, x: number): boolean {
  return x + LETTER * text.length <= LANE.width;
}

/** The row of `name` in what was compared with the server, with its state. */
export function syncOf(sync: SyncAnswer | undefined, name: string): { readonly state: SyncState; readonly entry: SyncEntry } | undefined {
  for (const group of sync?.branches ?? []) {
    const entry = group.entries.find((one) => one.name === name);
    if (entry !== undefined) {
      return { state: group.state, entry };
    }
  }
  return undefined;
}

function serverPoint(branch: Branch, tip: Point, found: { readonly state: SyncState; readonly entry: SyncEntry } | undefined): Lane['server'] {
  if (found === undefined) {
    // Nothing was compared. A branch that is not here is known from the server alone.
    return !branch.local && branch.remote ? { ...tip, at: 'same' } : undefined;
  }
  switch (found.state) {
    case 'same':
    case 'onlyThere':
      return { ...tip, at: 'same' };
    case 'ahead': {
      // The server is as many commits back as are not pushed: on the branch's own line if
      // those are all its own, else where it left the other branch.
      const pushed = branch.ahead - found.entry.ahead;
      // Never so close to the newest commit that the two signs run into each other.
      return pushed > 0 ? { x: Math.min(LANE.fork + LANE.turn + stretch(pushed), tip.x - APART), y: LANE.own, at: 'earlier' } : { x: tip.y === LANE.base ? tip.x - APART : LANE.fork, y: LANE.base, at: 'earlier' };
    }
    case 'behind':
    case 'unfetched':
      return { x: tip.x + APART, y: tip.y, at: 'later' };
    case 'diverged':
      return { x: tip.x + 14, y: tip.y - 7, at: 'apart' };
    default:
      // Only here, deleted there, or not compared: the server has no place in the picture.
      return undefined;
  }
}

const SERVER_WORDS: Readonly<Record<ServerAt, string>> = {
  same: 'The server has the same.',
  earlier: 'The server does not have all of it yet.',
  later: 'The server has newer commits.',
  apart: 'The server has other commits.',
};

/** The same where the server was not asked: nothing is said as if it held now. */
const FETCHED_WORDS: Readonly<Record<ServerAt, string>> = {
  same: 'The server had the same when last fetched.',
  earlier: 'The server did not have all of it when last fetched.',
  later: 'The server had newer commits when last fetched.',
  apart: 'The server had other commits when last fetched.',
};

/** The picture of `branch`. `sync` is what was compared with the server, if anything was. */
export function laneOf(branch: Branch, sync: SyncAnswer | undefined): Lane {
  const against = branch.against ?? 'the main branch';
  const itself = branch.against === branch.name;
  const leaves = branch.ahead > 0;
  const tip: Point = leaves ? { x: LANE.fork + LANE.turn + stretch(branch.ahead), y: LANE.own } : { x: LANE.fork, y: LANE.base };
  const found = syncOf(sync, branch.name);
  const server = serverPoint(branch, tip, found);
  const baseEnd = LANE.fork + stretch(branch.behind);
  const ownWords = itself ? 'new work starts here' : leaves ? `${branch.ahead} of its own` : 'nothing of its own';
  const afterSigns = Math.max(tip.x, server?.x ?? 0) + AFTER_SIGN;
  // On a branch with nothing of its own everything is on one line: what the other one got
  // since stands after it, and the rest below.
  const baseAt = leaves ? baseEnd + AFTER_LINE : Math.max(baseEnd + AFTER_LINE, afterSigns);
  const named = `${branch.behind} newer in ${branch.against ?? ''}`;
  // The name of the other branch is left out where it has no room: the line above the list has it.
  const baseWords = branch.behind === 0 ? '' : branch.against !== undefined && fits(named, baseAt) ? named : `${branch.behind} newer`;
  const placed: Words[] =
    baseWords === ''
      ? [{ text: ownWords, x: afterSigns, y: tip.y }]
      : [
          { text: baseWords, x: baseAt, y: LANE.base },
          { text: ownWords, x: leaves ? afterSigns : LANE.fork + AFTER_SIGN, y: LANE.own },
        ];
  const words = sync?.basis === 'server' ? SERVER_WORDS : FETCHED_WORDS;
  const where = !branch.local ? 'It is not on this machine.' : found?.state === 'gone' ? 'It was deleted on the server.' : found?.state === 'onlyHere' || (found === undefined && !branch.remote) ? 'It is only on this machine.' : '';
  const counted = itself ? 'New work starts here.' : `${leaves ? `${branch.ahead} ${branch.ahead === 1 ? 'commit' : 'commits'} of its own` : 'No commits of its own'}${branch.behind > 0 ? `, and ${against} got ${branch.behind} since` : ''}.`;
  return {
    baseEnd,
    tip,
    leaves,
    here: branch.local,
    ...(server === undefined ? {} : { server }),
    ownWords,
    baseWords,
    words: placed,
    said: [counted, where, server !== undefined && branch.local ? words[server.at] : ''].filter((part) => part !== '').join(' '),
  };
}
