// A small Markdown reader for the answers of a model. It turns text into a tree of plain
// data; the view builds elements from that tree and never parses HTML, so nothing a model
// writes can become markup or script.

export type Inline =
  | { readonly t: 'text'; readonly text: string }
  | { readonly t: 'code'; readonly text: string }
  | { readonly t: 'break' }
  | { readonly t: 'strong' | 'em' | 'del'; readonly children: readonly Inline[] }
  | { readonly t: 'link'; readonly href: string; readonly children: readonly Inline[] };

export type Block =
  | { readonly t: 'paragraph'; readonly children: readonly Inline[] }
  | { readonly t: 'heading'; readonly level: number; readonly children: readonly Inline[] }
  | { readonly t: 'code'; readonly lang: string; readonly text: string }
  | {
      readonly t: 'list';
      readonly ordered: boolean;
      readonly start: number;
      readonly items: readonly (readonly Block[])[];
      /** Of a task list: per item whether it is ticked, `null` for an item that is no task. */
      readonly tasks?: readonly (boolean | null)[];
    }
  | { readonly t: 'quote'; readonly children: readonly Block[] }
  | { readonly t: 'rule' }
  | {
      readonly t: 'table';
      readonly head: readonly (readonly Inline[])[];
      readonly rows: readonly (readonly (readonly Inline[])[])[];
      /** Per column, where the table says so. */
      readonly align?: readonly (Align | null)[];
    };

export type Align = 'left' | 'center' | 'right';

/** Nesting beyond this is shown as plain text; no answer needs it and a hostile one might. */
const MAX_DEPTH = 6;
/** Paragraphs longer than this are not searched for emphasis, which keeps parsing linear. */
const MAX_INLINE_CHARS = 20_000;

const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^\s`]*)/;
const HEADING = /^ {0,3}(#{1,6})\s+(.*?)(?:\s+#+)?\s*$/;
const RULE = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
const QUOTE = /^ {0,3}>\s?/;
const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
const TASK = /^\[([ xX])\]\s+(.*)$/;
const TABLE_RULE = /^\s*\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?\s*$/;
/** Addresses a link may lead to; anything else is shown as the text it is. */
const SAFE_LINK = /^(?:https?:\/\/|mailto:)[^\s<>"]+$/i;

export function parse(source: string): Block[] {
  return blocks(source.replace(/\r\n?/g, '\n').split('\n'), 0);
}

function startsBlock(line: string): boolean {
  return FENCE.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line) || ITEM.test(line);
}

function blocks(lines: readonly string[], depth: number): Block[] {
  const result: Block[] = [];
  let index = 0;
  while (index < lines.length) {
    const line = lines[index] ?? '';
    if (line.trim() === '') {
      index += 1;
      continue;
    }
    const fence = FENCE.exec(line);
    if (fence !== null) {
      index = code(lines, index, fence[1] ?? '```', fence[2] ?? '', result);
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading !== null) {
      result.push({ t: 'heading', level: (heading[1] ?? '#').length, children: inline(heading[2] ?? '') });
      index += 1;
      continue;
    }
    if (RULE.test(line)) {
      result.push({ t: 'rule' });
      index += 1;
      continue;
    }
    if (depth < MAX_DEPTH && QUOTE.test(line)) {
      const quoted: string[] = [];
      while (index < lines.length && QUOTE.test(lines[index] ?? '')) {
        quoted.push((lines[index] ?? '').replace(QUOTE, ''));
        index += 1;
      }
      result.push({ t: 'quote', children: blocks(quoted, depth + 1) });
      continue;
    }
    if (depth < MAX_DEPTH && ITEM.test(line)) {
      index = list(lines, index, depth, result);
      continue;
    }
    if (line.includes('|') && TABLE_RULE.test(lines[index + 1] ?? '') && (lines[index + 1] ?? '').includes('-')) {
      index = table(lines, index, result);
      continue;
    }
    const paragraph: string[] = [line];
    index += 1;
    while (index < lines.length) {
      const next = lines[index] ?? '';
      if (next.trim() === '' || (depth < MAX_DEPTH && startsBlock(next))) {
        break;
      }
      paragraph.push(next);
      index += 1;
    }
    result.push({ t: 'paragraph', children: inline(paragraph.join('\n')) });
  }
  return result;
}

/** A fenced block; one that is never closed runs to the end, as it does while streaming. */
function code(lines: readonly string[], start: number, fence: string, lang: string, out: Block[]): number {
  const body: string[] = [];
  const marker = fence.charAt(0);
  let index = start + 1;
  while (index < lines.length) {
    const line = lines[index] ?? '';
    const closing = line.trim();
    if (closing.length >= fence.length && closing.split('').every((char) => char === marker)) {
      index += 1;
      break;
    }
    body.push(line);
    index += 1;
  }
  out.push({ t: 'code', lang, text: body.join('\n') });
  return index;
}

function list(lines: readonly string[], start: number, depth: number, out: Block[]): number {
  const first = ITEM.exec(lines[start] ?? '');
  const indent = (first?.[1] ?? '').length;
  const ordered = /\d/.test(first?.[2] ?? '');
  const items: Block[][] = [];
  const tasks: (boolean | null)[] = [];
  let index = start;
  while (index < lines.length) {
    const marker = ITEM.exec(lines[index] ?? '');
    if (marker === null || (marker[1] ?? '').length !== indent || /\d/.test(marker[2] ?? '') !== ordered) {
      break;
    }
    const task = TASK.exec(marker[3] ?? '');
    tasks.push(task === null ? null : task[1] !== ' ');
    const content = [task === null ? (marker[3] ?? '') : (task[2] ?? '')];
    index += 1;
    while (index < lines.length) {
      const line = lines[index] ?? '';
      const blank = line.trim() === '';
      const deeper = line.length - line.trimStart().length > indent;
      if (blank && !/^\s+\S/.test(lines[index + 1] ?? '')) {
        break;
      }
      if (!blank && !deeper) {
        break;
      }
      content.push(blank ? '' : line.slice(Math.min(indent + 2, line.length - line.trimStart().length)));
      index += 1;
    }
    items.push(blocks(content, depth + 1));
    while (index < lines.length && (lines[index] ?? '').trim() === '' && ITEM.test(lines[index + 1] ?? '')) {
      index += 1;
    }
  }
  const number = Number.parseInt(first?.[2] ?? '1', 10);
  const isTaskList = tasks.some((task) => task !== null);
  out.push({ t: 'list', ordered, start: Number.isFinite(number) ? number : 1, items, ...(isTaskList ? { tasks } : {}) });
  return index;
}

function cells(line: string): Inline[][] {
  const trimmed = line.trim().replace(/^\|/, '').replace(/\|$/, '');
  return trimmed.split(/(?<!\\)\|/).map((cell) => inline(cell.trim().replace(/\\\|/g, '|')));
}

function table(lines: readonly string[], start: number, out: Block[]): number {
  const head = cells(lines[start] ?? '');
  const align = (lines[start + 1] ?? '')
    .trim()
    .replace(/^\|/, '')
    .replace(/\|$/, '')
    .split('|')
    .map((rule): Align | null => {
      const [left, right] = [rule.trim().startsWith(':'), rule.trim().endsWith(':')];
      return left && right ? 'center' : right ? 'right' : left ? 'left' : null;
    });
  const rows: Inline[][][] = [];
  let index = start + 2;
  while (index < lines.length && (lines[index] ?? '').includes('|') && (lines[index] ?? '').trim() !== '') {
    rows.push(cells(lines[index] ?? ''));
    index += 1;
  }
  out.push({ t: 'table', head, rows, ...(align.some((side) => side !== null) ? { align } : {}) });
  return index;
}

const PAIRS: readonly { readonly mark: string; readonly t: 'strong' | 'em' | 'del' }[] = [
  { mark: '**', t: 'strong' },
  { mark: '__', t: 'strong' },
  { mark: '~~', t: 'del' },
  { mark: '*', t: 'em' },
  { mark: '_', t: 'em' },
];

const WORD = /[\p{L}\p{N}]/u;

export function inline(source: string): Inline[] {
  return source.length > MAX_INLINE_CHARS ? plain(source) : spans(source, 0);
}

function plain(source: string): Inline[] {
  const result: Inline[] = [];
  source.split('\n').forEach((line, index) => {
    if (index > 0) {
      result.push({ t: 'break' });
    }
    if (line !== '') {
      result.push({ t: 'text', text: line });
    }
  });
  return result;
}

function spans(source: string, depth: number): Inline[] {
  const result: Inline[] = [];
  let text = '';
  const flush = (): void => {
    if (text !== '') {
      result.push(...plain(text));
      text = '';
    }
  };
  let index = 0;
  while (index < source.length) {
    const char = source.charAt(index);
    if (char === '\\' && /[\\`*_{}[\]()#+\-.!~|<>]/.test(source.charAt(index + 1))) {
      text += source.charAt(index + 1);
      index += 2;
      continue;
    }
    if (char === '`') {
      const run = /^`+/.exec(source.slice(index))?.[0] ?? '`';
      const end = source.indexOf(run, index + run.length);
      if (end !== -1) {
        flush();
        result.push({ t: 'code', text: source.slice(index + run.length, end).replace(/\n/g, ' ').trim() });
        index = end + run.length;
        continue;
      }
    }
    if (char === '[' && depth < MAX_DEPTH) {
      const link = /^\[([^\]\n]*)\]\(([^()\s]*(?:\([^()\s]*\)[^()\s]*)*)\)/.exec(source.slice(index));
      if (link !== null) {
        const label = link[1] ?? '';
        const href = link[2] ?? '';
        flush();
        if (SAFE_LINK.test(href)) {
          result.push({ t: 'link', href, children: spans(label, depth + 1) });
        } else {
          result.push(...spans(label, depth + 1), { t: 'text', text: ` (${href})` });
        }
        index += link[0].length;
        continue;
      }
    }
    if (char === 'h' || char === 'm') {
      const bare = /^(?:https?:\/\/|mailto:)[^\s<>"`]+/i.exec(source.slice(index));
      if (bare !== null && !WORD.test(source.charAt(index - 1))) {
        const href = bare[0].replace(/[.,;:!?)\]}'*_]+$/, '');
        flush();
        result.push({ t: 'link', href, children: [{ t: 'text', text: href }] });
        index += href.length;
        continue;
      }
    }
    const pair = depth < MAX_DEPTH ? PAIRS.find((candidate) => source.startsWith(candidate.mark, index)) : undefined;
    if (pair !== undefined) {
      const end = closing(source, index, pair.mark);
      if (end !== -1) {
        flush();
        const inner = source.slice(index + pair.mark.length, end);
        result.push({ t: pair.t, children: spans(inner, depth + 1) });
        index = end + pair.mark.length;
        continue;
      }
    }
    text += char;
    index += 1;
  }
  flush();
  return result;
}

/** Where the emphasis opened at `start` closes, or -1 if `mark` does not open one there. */
function closing(source: string, start: number, mark: string): number {
  const after = source.charAt(start + mark.length);
  if (after === '' || /\s/.test(after)) {
    return -1;
  }
  // An underscore inside a word, as in `snake_case`, is a letter.
  const inWord = mark.startsWith('_');
  if (inWord && WORD.test(source.charAt(start - 1))) {
    return -1;
  }
  let from = start + mark.length + 1;
  for (;;) {
    const end = source.indexOf(mark, from);
    if (end === -1 || source.slice(start, end).includes('\n\n')) {
      return -1;
    }
    const before = source.charAt(end - 1);
    const next = source.charAt(end + mark.length);
    const closes = !/\s/.test(before) && !(inWord && WORD.test(next)) && !(mark.length === 1 && next === mark);
    if (closes) {
      return end;
    }
    from = end + mark.length;
  }
}
