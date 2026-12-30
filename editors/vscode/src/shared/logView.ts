// A job log as rows to draw: the steps of the runner, the lines that are there, and what is
// left out between them. Also how lines that arrive later join those in sight, and how a line
// falls into pieces of one colour. Text stays text all the way: nothing here makes markup.

import type { JobLog, LogMark, LogRun, LogSection, LogStep } from './workbench';

/** More lines than this are not kept in sight; of a long log the end counts. */
export const MAX_SHOWN_LINES = 3_000;

interface Kept {
  readonly text: string;
  readonly mark?: LogMark;
  readonly title: string;
  readonly reason: LogSection['reason'];
}

function byNumber(log: JobLog, into = new Map<number, Kept>()): Map<number, Kept> {
  for (const section of log.sections) {
    section.lines.forEach((text, index) => {
      const mark = section.marks?.[index];
      into.set(section.firstLine + index, { text, ...(mark === undefined ? {} : { mark }), title: section.title, reason: section.reason });
    });
  }
  return into;
}

/**
 * The lines in sight with those of another answer laid over them: a line that came again is
 * the newer one, and lines that follow each other for the same reason are one section.
 * `whole` says that `more` is an answer about the log as a whole and not about some lines of it.
 */
export function mergeLog(shown: JobLog, more: JobLog, whole = false): JobLog {
  const lines = byNumber(more, byNumber(shown));
  const numbers = [...lines.keys()].sort((a, b) => a - b).slice(-MAX_SHOWN_LINES);
  const sections: { title: string; reason: LogSection['reason']; firstLine: number; lines: string[]; marks: LogMark[] }[] = [];
  let before: number | undefined;
  for (const number of numbers) {
    const line = lines.get(number);
    if (line === undefined) {
      continue;
    }
    const last = sections.at(-1);
    if (last !== undefined && before === number - 1 && last.reason === line.reason && last.title === line.title) {
      last.lines.push(line.text);
      last.marks.push(line.mark ?? {});
    } else {
      sections.push({ title: line.title, reason: line.reason, firstLine: number, lines: [line.text], marks: [line.mark ?? {}] });
    }
    before = number;
  }
  const about = whole ? more : shown;
  const steps = more.steps ?? shown.steps;
  return {
    job: shown.job,
    totalLines: Math.max(more.totalLines, whole ? 0 : shown.totalLines),
    complete: more.complete,
    sections,
    ...(about.diagnosis === undefined ? {} : { diagnosis: about.diagnosis }),
    ...(steps === undefined ? {} : { steps }),
    ...(about.found === undefined ? {} : { found: about.found }),
  };
}

/** The number of the last line in sight, or 0. */
export function lastLine(log: JobLog): number {
  return log.sections.reduce((most, section) => Math.max(most, section.firstLine + section.lines.length - 1), 0);
}

export type LogRow =
  | { readonly kind: 'step'; readonly step: LogStep; readonly open: boolean; readonly failed: boolean; readonly shown: number }
  | { readonly kind: 'title'; readonly text: string; readonly reason: LogSection['reason'] }
  | { readonly kind: 'line'; readonly number: number; readonly text: string; readonly mark?: LogMark; readonly cause: boolean; readonly inStep: boolean }
  /** Lines `from` to `to` are not in sight. `below` says that a line in sight follows them. */
  | { readonly kind: 'gap'; readonly from: number; readonly to: number; readonly below: boolean; readonly inStep: boolean };

/**
 * The rows of a log. With steps of the runner, each is a heading that folds, open by default
 * if any of its lines are in sight; `folds` holds what the user chose instead. Without steps,
 * the sections stand under the titles the program gave them.
 */
export function logRows(log: JobLog, folds: ReadonlyMap<string, boolean> = new Map()): LogRow[] {
  const lines = byNumber(log);
  const numbers = [...lines.keys()].sort((a, b) => a - b);
  const cause = log.diagnosis?.line;
  const rows: LogRow[] = [];
  let at = 0;
  /** The lines in sight from `from` to `to`, with what is missing between them. */
  const range = (from: number, to: number, inStep: boolean): void => {
    let next = from;
    while (at < numbers.length && (numbers[at] ?? 0) < from) {
      at += 1;
    }
    for (; at < numbers.length && (numbers[at] ?? 0) <= to; at += 1) {
      const number = numbers[at] ?? 0;
      const line = lines.get(number);
      if (line === undefined) {
        continue;
      }
      if (number > next) {
        rows.push({ kind: 'gap', from: next, to: number - 1, below: true, inStep });
      }
      rows.push({ kind: 'line', number, text: line.text, ...(line.mark === undefined ? {} : { mark: line.mark }), cause: number === cause, inStep });
      next = number + 1;
    }
    if (next <= to) {
      rows.push({ kind: 'gap', from: next, to, below: false, inStep });
    }
  };
  const steps = [...(log.steps ?? [])].sort((a, b) => a.firstLine - b.firstLine);
  if (steps.length === 0 || log.found !== undefined) {
    // What was looked for stands by itself: where it is in the job says its number.
    let next = 1;
    for (const section of log.sections) {
      if (section.firstLine > next && log.found === undefined) {
        rows.push({ kind: 'gap', from: next, to: section.firstLine - 1, below: true, inStep: false });
      }
      if (log.found === undefined) {
        rows.push({ kind: 'title', text: section.title, reason: section.reason });
      }
      section.lines.forEach((text, index) => {
        const mark = section.marks?.[index];
        rows.push({ kind: 'line', number: section.firstLine + index, text, ...(mark === undefined ? {} : { mark }), cause: section.firstLine + index === cause, inStep: false });
      });
      next = Math.max(next, section.firstLine + section.lines.length);
    }
    if (next <= log.totalLines && log.found === undefined) {
      rows.push({ kind: 'gap', from: next, to: log.totalLines, below: false, inStep: false });
    }
    return rows;
  }
  let next = 1;
  for (const step of steps) {
    const last = step.firstLine + step.lines - 1;
    if (step.firstLine > next) {
      range(next, step.firstLine - 1, false);
    }
    const inside = numbers.filter((number) => number >= step.firstLine && number <= last);
    const failed = inside.some((number) => number === cause || lines.get(number)?.reason === 'error');
    const open = folds.get(step.name) ?? inside.length > 0;
    rows.push({ kind: 'step', step, open, failed, shown: inside.length });
    if (open) {
      range(step.firstLine, last, true);
    }
    next = Math.max(next, last + 1);
  }
  if (next <= log.totalLines) {
    range(next, log.totalLines, false);
  }
  return rows;
}

/** A piece of a line that is drawn in one way. */
export interface Piece {
  readonly text: string;
  readonly run?: LogRun;
  /** It is what was looked for. */
  readonly hit: boolean;
}

/**
 * A line in pieces of one look each: by the colours it was written in, and by where `needle`
 * is in it, whatever its case. Together the pieces are the line, to the letter.
 */
export function pieces(text: string, runs: readonly LogRun[] = [], needle = ''): Piece[] {
  const cuts = new Set<number>([0, text.length]);
  for (const run of runs) {
    cuts.add(Math.min(run.from, text.length));
    cuts.add(Math.min(run.to, text.length));
  }
  const hits: (readonly [number, number])[] = [];
  const wanted = needle.toLowerCase();
  // A letter whose small form is longer would move every place after it.
  const lower = text.toLowerCase();
  if (wanted !== '' && lower.length === text.length) {
    for (let from = lower.indexOf(wanted); from !== -1; from = lower.indexOf(wanted, from + wanted.length)) {
      hits.push([from, from + wanted.length]);
      cuts.add(from);
      cuts.add(from + wanted.length);
    }
  }
  const places = [...cuts].sort((a, b) => a - b);
  const made: Piece[] = [];
  places.slice(0, -1).forEach((from, index) => {
    const to = places[index + 1] ?? text.length;
    const run = runs.find((one) => one.from <= from && one.to >= to);
    made.push({ text: text.slice(from, to), ...(run === undefined ? {} : { run }), hit: hits.some(([first, end]) => first <= from && end >= to) });
  });
  return made;
}

/** The names of the sixteen colours every theme of the editor has, in the order of a terminal. */
export const ANSI_NAMES = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white', 'bright-black', 'bright-red', 'bright-green', 'bright-yellow', 'bright-blue', 'bright-magenta', 'bright-cyan', 'bright-white'] as const;

/** How many lines of the cause stand above everything else. */
const KEY_LINES = 6;

/**
 * The lines to read first: the one the diagnosis points at with what follows it, or else the
 * beginning of the first error.
 */
export function keyLines(log: JobLog): { readonly number: number; readonly text: string; readonly mark?: LogMark }[] {
  const cause = log.diagnosis?.line;
  const holds = (section: LogSection): boolean => cause !== undefined && cause >= section.firstLine && cause < section.firstLine + section.lines.length;
  const section = log.sections.find(holds) ?? log.sections.find((one) => one.reason === 'error');
  if (section === undefined) {
    return [];
  }
  const from = holds(section) && cause !== undefined ? cause - section.firstLine : 0;
  return section.lines.slice(from, from + KEY_LINES).map((text, index) => {
    const mark = section.marks?.[from + index];
    return { number: section.firstLine + from + index, text, ...(mark === undefined ? {} : { mark }) };
  });
}

/** The lines of a log as text, with a sign where some are left out: what a chat is given. */
export function logText(log: JobLog): string {
  return log.sections.map((section) => section.lines.join('\n')).join('\n\u2026\n');
}
