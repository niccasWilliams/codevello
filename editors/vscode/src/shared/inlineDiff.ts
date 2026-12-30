// A file change as the lines that differ, for the chat to show where the step is. Plain
// data made from the two texts: the extension host works it out and sends only what is
// shown, so a large file never travels to the page. Nothing here writes or decides.

import { plural } from './format';
import { highlight, type TokenKind } from './highlight';

/**
 * A part of a line that differs from the line it replaced: where it starts and ends in the
 * text. One of no length says where something stood, or came to stand, in the other line.
 */
export type Mark = readonly [from: number, to: number];

export interface DiffRow {
  readonly kind: 'same' | 'added' | 'removed';
  /** Its number in the file as it was for a removed line, in the file as it is now for the others. */
  readonly line: number;
  readonly text: string;
  readonly marks?: readonly Mark[];
  /** How many characters of a long line are left out before the text: what changed in it lies further in. */
  readonly skipped?: number;
  /** How many characters of a long line are left out at its end. */
  readonly cut?: number;
  /** The file ends with this line and without a line break after it. */
  readonly open?: true;
}

/** One place of a file that changed, with the lines around it. */
export interface Hunk {
  /** The lines between this place and the one before it, or the start of the file, that stayed as they were. */
  readonly above: number;
  readonly rows: readonly DiffRow[];
}

/** What of a change is not among the rows. */
export interface Left {
  readonly rows: number;
  readonly added: number;
  readonly removed: number;
}

export interface InlineDiff {
  /** `new` for a file that was not there before, `emptied` for one nothing is left in, `same` if nothing differs. */
  readonly state: 'new' | 'emptied' | 'changed' | 'same';
  readonly hunks: readonly Hunk[];
  /** What a large change has beyond these rows. */
  readonly left?: Left;
}

/** Lines that stayed as they were, shown before and after each place for the eye to find it. */
export const CONTEXT_LINES = 3;
/** More rows than these are not sent to the page; the editor's own comparison has all of them. */
export const MAX_DIFF_ROWS = 400;
/** A line is shown up to this length, and says how much of it is left out. */
export const MAX_LINE_CHARS = 1000;
/** Rows that would be hidden are shown instead if they are this few: a button for them would take as much room. */
export const CLIP_SLACK = 4;
/** How many edits are looked for before a text counts as replaced as a whole. */
const MAX_EDITS = 1000;
/** Longer lines are not compared word by word: there what differs is all between where they begin and end alike. */
const MAX_MARKED_CHARS = 400;
/** Fewer characters than these are shown rather than counted as left out. */
const NOT_WORTH_SAYING = 12;
/** How many lines of a view a line that changed may take where it is wrapped. */
export const LINES_OF_A_ROW = 6;
/** Lines that share less than this of their words are two lines, not one that changed. */
const ALIKE = 0.35;
/** How far below its place a removed line looks for the line that replaced it. */
const LOOK_AHEAD = 4;
/** How many rows a view gives up to end between two places rather than inside one. */
const CLEAN_CUT = 5;

const SAME = 0;
const REMOVED = 1;
const ADDED = 2;
type Op = typeof SAME | typeof REMOVED | typeof ADDED;

/**
 * The shortest way from `a` to `b` by removing and adding, after Myers. `undefined` once it
 * takes more than `limit` edits: the work grows with the square of them.
 */
function shortest<T>(a: readonly T[], b: readonly T[], limit: number): Op[] | undefined {
  const [n, m] = [a.length, b.length];
  const max = Math.min(n + m, limit);
  // How far each diagonal got, before every round: the way back is read from these.
  const rounds: Int32Array[] = [];
  const reach = new Int32Array(2 * max + 3);
  const at = (k: number): number => k + max + 1;
  let found = -1;
  for (let d = 0; d <= max && found < 0; d += 1) {
    rounds.push(reach.slice(at(-d) - 1, at(d) + 2));
    for (let k = -d; k <= d; k += 2) {
      const down = k === -d || (k !== d && (reach[at(k - 1)] ?? 0) < (reach[at(k + 1)] ?? 0));
      let x = down ? (reach[at(k + 1)] ?? 0) : (reach[at(k - 1)] ?? 0) + 1;
      let y = x - k;
      while (x < n && y < m && a[x] === b[y]) {
        x += 1;
        y += 1;
      }
      reach[at(k)] = x;
      if (x >= n && y >= m) {
        found = d;
        break;
      }
    }
  }
  if (found < 0) {
    return undefined;
  }
  const ops: Op[] = [];
  let [x, y] = [n, m];
  for (let d = found; d > 0; d -= 1) {
    const before = rounds[d];
    // The copy of a round begins one diagonal below its lowest.
    const was = (k: number): number => before?.[k + d + 1] ?? 0;
    const k = x - y;
    const down = k === -d || (k !== d && was(k - 1) < was(k + 1));
    const fromK = down ? k + 1 : k - 1;
    const fromX = was(fromK);
    const fromY = fromX - fromK;
    while (x > fromX && y > fromY) {
      ops.push(SAME);
      x -= 1;
      y -= 1;
    }
    ops.push(down ? ADDED : REMOVED);
    [x, y] = [fromX, fromY];
  }
  for (; x > 0; x -= 1) {
    ops.push(SAME);
  }
  return ops.reverse();
}

/**
 * What happens to the entries of `a` to make `b`, in order. Of entries that are replaced
 * the removed ones come first. A text that differs too much to compare is one that goes
 * and one that comes.
 */
function edits<T>(a: readonly T[], b: readonly T[], limit = MAX_EDITS): Op[] {
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) {
    start += 1;
  }
  let [endA, endB] = [a.length, b.length];
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA -= 1;
    endB -= 1;
  }
  const [gone, come] = [endA - start, endB - start];
  const middle = gone === 0 || come === 0 ? undefined : shortest(a.slice(start, endA), b.slice(start, endB), limit);
  const ops: Op[] = new Array<Op>(start).fill(SAME);
  let [removed, added] = [0, 0];
  const flush = (): void => {
    for (; removed > 0; removed -= 1) {
      ops.push(REMOVED);
    }
    for (; added > 0; added -= 1) {
      ops.push(ADDED);
    }
  };
  for (const op of middle ?? [...new Array<Op>(gone).fill(REMOVED), ...new Array<Op>(come).fill(ADDED)]) {
    if (op === SAME) {
      flush();
      ops.push(SAME);
    } else if (op === REMOVED) {
      removed += 1;
    } else {
      added += 1;
    }
  }
  flush();
  for (let rest = a.length - endA; rest > 0; rest -= 1) {
    ops.push(SAME);
  }
  return ops;
}

/** The lines of a text, each with the line break that ends it, so that a missing one at the end is a difference. */
function linesOf(text: string): string[] {
  return text.match(/[^\n]*\n|[^\n]+$/g) ?? [];
}

/** Every line of the text ends the way Windows ends a line. */
function windows(text: string): boolean {
  return text.includes('\r\n') && !/(?:^|[^\r])\n/.test(text);
}

const WORDS = /[\p{L}\p{N}_]+|\s+|[^\p{L}\p{N}_\s]/gu;
const isSpace = (word: string): boolean => /^\s+$/.test(word);

/**
 * The parts by which two lines differ, in each of them. `undefined` for lines that have too
 * little in common: there the whole line is what changed, and marking most of it says nothing.
 */
function marksOf(before: string, after: string): readonly [Mark[], Mark[]] | undefined {
  if (before.length > MAX_MARKED_CHARS || after.length > MAX_MARKED_CHARS) {
    const [start, end] = sharedEnds(before, after);
    return sameEnds(before, after) ? [[[start, before.length - end]], [[start, after.length - end]]] : undefined;
  }
  const [a, b] = [before.match(WORDS) ?? [], after.match(WORDS) ?? []];
  const ops = edits(a, b, 200);
  const marks: [Mark[], Mark[]] = [[], []];
  // A mark goes on over blank between two parts that changed: one stretch reads better than stripes.
  const bridge: [number, number] = [-1, -1];
  const mark = (side: 0 | 1, from: number, to: number): void => {
    const last = marks[side].at(-1);
    if (last !== undefined && (last[1] === from || bridge[side] === from)) {
      marks[side][marks[side].length - 1] = [last[0], to];
    } else {
      marks[side].push([from, to]);
    }
  };
  let [i, j, x, y, kept] = [0, 0, 0, 0, 0];
  for (const op of ops) {
    const word = op === ADDED ? (b[j] ?? '') : (a[i] ?? '');
    if (op === SAME) {
      if (isSpace(word)) {
        bridge[0] = marks[0].at(-1)?.[1] === x ? x + word.length : -1;
        bridge[1] = marks[1].at(-1)?.[1] === y ? y + word.length : -1;
      } else {
        kept += word.length;
      }
      [i, j, x, y] = [i + 1, j + 1, x + word.length, y + word.length];
    } else if (op === REMOVED) {
      mark(0, x, x + word.length);
      [i, x] = [i + 1, x + word.length];
    } else {
      mark(1, y, y + word.length);
      [j, y] = [j + 1, y + word.length];
    }
  }
  const written = (words: readonly string[]): number => words.reduce((sum, word) => (isSpace(word) ? sum : sum + word.length), 0);
  const most = Math.max(written(a), written(b));
  if (most > 0 && kept / most < ALIKE && !sameEnds(before, after)) {
    return undefined;
  }
  // That a line was moved in or out is seen by where it begins; a mark on the blank there says nothing.
  const said = (text: string, side: readonly Mark[]): Mark[] => side.filter(([from, to]) => from > 0 || text.slice(0, to).trim() !== '');
  return [said(before, marks[0]), said(after, marks[1])];
}

/** How many characters two lines share where they begin, and how many of the rest where they end. */
function sharedEnds(before: string, after: string): readonly [start: number, end: number] {
  const shorter = Math.min(before.length, after.length);
  let start = 0;
  while (start < shorter && before[start] === after[start]) {
    start += 1;
  }
  let end = 0;
  while (end < shorter - start && before[before.length - 1 - end] === after[after.length - 1 - end]) {
    end += 1;
  }
  return [start, end];
}

/** Two lines begin and end alike for a good part of their length, as a line does whose name or value was changed. */
function sameEnds(before: string, after: string): boolean {
  const [start, end] = sharedEnds(before, after);
  const shared = before.slice(0, start).trim().length + (end === 0 ? 0 : before.slice(-end).trim().length);
  return shared / Math.max(before.trim().length, after.trim().length, 1) >= 0.5;
}

/**
 * The part of a text that is shown where only `room` characters of it are: what changed in
 * it, with some of what stands before, or its beginning if nothing in it is marked.
 */
export function around(text: string, marks: readonly Mark[] | undefined, room: number): readonly [from: number, to: number] {
  if (text.length <= room) {
    return [0, text.length];
  }
  const lead = (marks?.[0]?.[0] ?? 0) - Math.floor(room / 4);
  const last = text.length - room;
  let from = lead < NOT_WORTH_SAYING ? 0 : last - lead < NOT_WORTH_SAYING ? last : lead;
  let to = from + room;
  // A sign made of two halves is not cut between them.
  const half = (at: number, low: number): boolean => text.charCodeAt(at) >= low && text.charCodeAt(at) < low + 0x400;
  from += from > 0 && half(from, 0xdc00) ? 1 : 0;
  to -= to < text.length && half(to - 1, 0xd800) ? 1 : 0;
  return [from, to];
}

/** A row while it is put together: with its whole line, in which the marks are looked for. */
interface Built {
  kind: DiffRow['kind'];
  line: number;
  text: string;
  marks?: readonly Mark[];
  open?: true;
}

/** Marks in each run of removed lines and the added ones below it what changed inside a line. */
function markRuns(rows: Built[]): void {
  let at = 0;
  while (at < rows.length) {
    if (rows[at]?.kind !== 'removed') {
      at += 1;
      continue;
    }
    let added = at;
    while (rows[added]?.kind === 'removed') {
      added += 1;
    }
    let end = added;
    while (rows[end]?.kind === 'added') {
      end += 1;
    }
    let next = added;
    for (let gone = at; gone < added && next < end; gone += 1) {
      for (let come = next; come < Math.min(end, next + LOOK_AHEAD); come += 1) {
        const [old, now] = [rows[gone], rows[come]];
        const marks = old === undefined || now === undefined ? undefined : marksOf(old.text, now.text);
        if (marks !== undefined && old !== undefined && now !== undefined) {
          old.marks = marks[0];
          now.marks = marks[1];
          next = come + 1;
          break;
        }
      }
    }
    at = end;
  }
}

/**
 * The rows as plain data, without what is empty. Of a line longer than a view should hold,
 * the part with what changed is kept, and the rest is counted on both sides of it.
 */
function finished(rows: readonly Built[]): DiffRow[] {
  return rows.map(({ marks, text, ...row }) => {
    const [from, to] = around(text, marks, MAX_LINE_CHARS);
    const kept = (marks ?? []).filter(([start, end]) => end >= from && start <= to).map(([start, end]): Mark => [Math.max(start, from) - from, Math.min(end, to) - from]);
    return {
      ...row,
      text: text.slice(from, to),
      ...(kept.length === 0 ? {} : { marks: kept }),
      ...(from === 0 ? {} : { skipped: from }),
      ...(to === text.length ? {} : { cut: text.length - to }),
    };
  });
}

/**
 * The change from `before` to `after` as the places that differ, each with a few lines
 * around it. `before` is `undefined` for a file that was not there. More than `rows` rows
 * are counted and left out.
 */
export function inlineDiff(before: string | undefined, after: string, rows = MAX_DIFF_ROWS, context = CONTEXT_LINES): InlineDiff {
  const state = before === undefined ? 'new' : before === after ? 'same' : after === '' ? 'emptied' : 'changed';
  if (state === 'same') {
    return { state, hunks: [] };
  }
  const [a, b] = [linesOf(before ?? ''), linesOf(after)];
  // A file of Windows shows no line ends; one that changes how its lines end shows where.
  const strip = [before ?? '', after].filter((text) => text !== '').every(windows);
  const shown = (line: string, kind: Built['kind'], number: number): Built => {
    const broken = line.endsWith('\n');
    const text = broken ? line.slice(0, strip && line.endsWith('\r\n') ? -2 : -1) : line;
    return { kind, line: number, text, ...(broken || kind === 'same' ? {} : { open: true }) };
  };
  const ops = edits(a, b);
  // Which steps are shown: every one that changes something, and the lines around it.
  const near = new Uint8Array(ops.length);
  ops.forEach((op, index) => {
    if (op !== SAME) {
      near.fill(1, Math.max(0, index - context), Math.min(ops.length, index + context + 1));
    }
  });
  // One line that stayed between two places is shown as well: saying that it is left out takes a line too.
  for (let index = 1; index < ops.length - 1; index += 1) {
    if (near[index] === 0 && near[index - 1] === 1 && near[index + 1] === 1) {
      near[index] = 1;
    }
  }
  const hunks: Hunk[] = [];
  const left = { rows: 0, added: 0, removed: 0 };
  let built: Built[] | undefined;
  let [old, now, above, sent] = [0, 0, 0, 0];
  const close = (): void => {
    if (built !== undefined && built.length > 0) {
      markRuns(built);
      hunks.push({ above, rows: finished(built) });
      above = 0;
    }
    built = undefined;
  };
  ops.forEach((op, index) => {
    if (near[index] === 0) {
      close();
      above += 1;
    } else if (sent >= rows) {
      left.rows += 1;
      left.added += op === ADDED ? 1 : 0;
      left.removed += op === REMOVED ? 1 : 0;
    } else {
      built ??= [];
      built.push(op === REMOVED ? shown(a[old] ?? '', 'removed', old + 1) : shown(b[now] ?? '', op === ADDED ? 'added' : 'same', now + 1));
      sent += 1;
    }
    old += op === ADDED ? 0 : 1;
    now += op === REMOVED ? 0 : 1;
  });
  close();
  return { state, hunks, ...(left.rows === 0 ? {} : { left }) };
}

/** How many rows a change has here. */
export function rowCount(diff: InlineDiff): number {
  return diff.hunks.reduce((sum, hunk) => sum + hunk.rows.length, 0);
}

/**
 * The first `rows` rows of a change, with what is beyond them counted as left out. A few
 * rows more than that are shown rather than hidden, and a few less where the rows would
 * otherwise end in the middle of what changed.
 */
export function clipped(diff: InlineDiff, rows: number, slack = CLIP_SLACK): InlineDiff {
  if (rowCount(diff) <= rows + slack) {
    return diff;
  }
  const all = diff.hunks.flatMap((hunk) => hunk.rows);
  const clean = (at: number): boolean => all[at - 1]?.kind === 'same' || all[at]?.kind === 'same';
  // Something that changed is shown in any case: a view never ends before the first of it.
  const least = all.findIndex((row) => row.kind !== 'same') + 1;
  let room = rows;
  for (let at = rows; at >= least && at >= rows - CLEAN_CUT; at -= 1) {
    if (clean(at)) {
      room = at;
      break;
    }
  }
  const hunks: Hunk[] = [];
  const left = { rows: diff.left?.rows ?? 0, added: diff.left?.added ?? 0, removed: diff.left?.removed ?? 0 };
  for (const hunk of diff.hunks) {
    const kept = hunk.rows.slice(0, room);
    room -= kept.length;
    if (kept.length > 0) {
      hunks.push({ above: hunk.above, rows: kept });
    }
    for (const row of hunk.rows.slice(kept.length)) {
      left.rows += 1;
      left.added += row.kind === 'added' ? 1 : 0;
      left.removed += row.kind === 'removed' ? 1 : 0;
    }
  }
  return { state: diff.state, hunks, left };
}

/**
 * How many rows of a change take `lines` lines in a view that is `columns` characters wide
 * and wraps the lines that changed, each to no more than a few lines. The first line that
 * changed and the one after it are among them in any case, and a few lines more are taken
 * for all rows, or to end between two places.
 */
export function fitting(diff: InlineDiff, lines: number, columns: number): number {
  const all = diff.hunks.flatMap((hunk) => hunk.rows);
  const takes = (row: DiffRow): number => (row.kind === 'same' ? 1 : Math.min(LINES_OF_A_ROW, Math.max(1, Math.ceil(row.text.length / columns))));
  if (all.reduce((sum, row) => sum + takes(row), 0) <= lines + CLIP_SLACK) {
    return all.length;
  }
  const least = all.findIndex((row) => row.kind !== 'same') + 2;
  let [rows, taken, fits] = [0, 0, 0];
  for (const row of all) {
    taken += takes(row);
    if (taken > lines + CLIP_SLACK && rows >= least) {
      break;
    }
    rows += 1;
    // A few lines over the room are taken where the rows then end between two places and not inside one.
    if (taken <= lines || rows <= least || row.kind === 'same' || all[rows]?.kind === 'same') {
      fits = rows;
    }
  }
  return fits;
}

/** What is left out, in words: `212 more lines are not shown: 150 added, 62 removed.` */
export function leftWords(left: Left): string {
  const count = (value: number): string => value.toLocaleString('en-US');
  if (left.added + left.removed === 0) {
    return `${count(left.rows)} more unchanged ${left.rows === 1 ? 'line is' : 'lines are'} not shown.`;
  }
  const parts = [left.added > 0 ? `${count(left.added)} added` : '', left.removed > 0 ? `${count(left.removed)} removed` : ''].filter((part) => part !== '');
  return `${count(left.rows)} more ${left.rows === 1 ? 'line is' : 'lines are'} not shown: ${parts.join(', ')}.`;
}

/** A change in a few words, for whoever does not see it: `2 lines added, 1 removed, in 2 places`. */
export function spoken(diff: InlineDiff): string {
  const rows = diff.hunks.flatMap((hunk) => hunk.rows);
  const added = rows.filter((row) => row.kind === 'added').length + (diff.left?.added ?? 0);
  const removed = rows.filter((row) => row.kind === 'removed').length + (diff.left?.removed ?? 0);
  const places = diff.hunks.length > 1 ? `, in ${diff.hunks.length} places` : '';
  return `${plural(added, 'line')} added, ${removed} removed${places}`;
}

/** A piece of a line as it is drawn: what it is in its language, and whether it is what changed. */
export interface Piece {
  readonly text: string;
  readonly kind?: TokenKind;
  readonly marked?: true;
}

/** The pieces of some lines, line by line, from the pieces of the text they are joined to. */
function byLine(text: string, lang: string, count: number): Piece[][] {
  const lines: Piece[][] = Array.from({ length: count }, () => []);
  let at = 0;
  for (const token of highlight(text, lang)) {
    token.text.split('\n').forEach((part, index) => {
      at += index > 0 ? 1 : 0;
      if (part !== '') {
        lines[at]?.push(token.kind === undefined ? { text: part } : { text: part, kind: token.kind });
      }
    });
  }
  return lines;
}

/** Cuts the pieces of a line where a mark begins or ends, and says which of them are marked. */
function marked(pieces: readonly Piece[], marks: readonly Mark[]): Piece[] {
  const out: Piece[] = [];
  let at = 0;
  for (const piece of pieces) {
    const end = at + piece.text.length;
    const cuts = [...new Set([at, end, ...marks.flat().filter((edge) => edge > at && edge < end)])].sort((one, other) => one - other);
    cuts.slice(0, -1).forEach((from, index) => {
      const to = cuts[index + 1] ?? end;
      const inside = marks.some(([start, stop]) => from >= start && to <= stop);
      out.push({ ...piece, text: piece.text.slice(from - at, to - at), ...(inside ? { marked: true as const } : {}) });
    });
    at = end;
  }
  return out;
}

/** The pieces of a line between two places in its text. */
export function between(pieces: readonly Piece[], from: number, to: number): Piece[] {
  const out: Piece[] = [];
  let at = 0;
  for (const piece of pieces) {
    const text = piece.text.slice(Math.max(0, from - at), Math.max(0, to - at));
    if (text !== '') {
      out.push({ ...piece, text });
    }
    at += piece.text.length;
  }
  return out;
}

/**
 * The rows of one place in the colours of their language. Each side is read as the text it
 * was, so a comment or a string that runs over several lines is known on each of them.
 * Joined, the pieces of a row are its text.
 */
export function painted(rows: readonly DiffRow[], lang: string): Piece[][] {
  const side = (skip: DiffRow['kind']): Piece[][] => {
    const texts = rows.filter((row) => row.kind !== skip).map((row) => row.text);
    return byLine(texts.join('\n'), lang, texts.length);
  };
  const [old, now] = [side('added'), side('removed')];
  let [i, j] = [0, 0];
  return rows.map((row) => {
    const pieces = row.kind === 'removed' ? (old[i] ?? []) : (now[j] ?? []);
    i += row.kind === 'added' ? 0 : 1;
    j += row.kind === 'removed' ? 0 : 1;
    return row.marks === undefined ? pieces : marked(pieces, row.marks);
  });
}
