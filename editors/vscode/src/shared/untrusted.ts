// Text that came from a model or a tool, shown where the user decides something.
//
// A command or a path can carry characters that draw nothing or reorder what is drawn, so
// that the text approved is not the text read. Such characters are spelled out, the same
// way the terminal interface does it.

/** A piece of text that is drawn as it is, or a hidden character spelled out. */
export interface Segment {
  readonly text: string;
  readonly hidden: boolean;
}

const JOINERS = new Set([0x200c, 0x200d]);

function isAlwaysHidden(code: number): boolean {
  return (
    (code < 0x20 && code !== 0x0a && code !== 0x09) ||
    (code >= 0x7f && code <= 0x9f) ||
    code === 0x061c ||
    (code >= 0x200b && code <= 0x200f && !JOINERS.has(code)) ||
    (code >= 0x2028 && code <= 0x202e) ||
    (code >= 0x2060 && code <= 0x206f) ||
    code === 0xfeff ||
    (code >= 0xe0000 && code <= 0xe007f)
  );
}

/** A letter or sign beyond ASCII, next to which a joiner shapes text instead of hiding in it. */
function joinsScript(char: string | undefined): boolean {
  if (char === undefined) {
    return false;
  }
  const code = char.codePointAt(0) ?? 0;
  return code > 0x7f && !isAlwaysHidden(code) && !JOINERS.has(code) && !/\s/u.test(char);
}

/** How a hidden character is written out, e.g. `\u{202e}`. */
export function spelledOut(char: string): string {
  const code = char.codePointAt(0) ?? 0;
  return `\\u{${code.toString(16).padStart(4, '0')}}`;
}

/**
 * `text` for a notification of the editor, which would make `[words](command:…)` in it a
 * link that runs a command. With the two parts apart it stays text.
 */
export function unlinked(text: string): string {
  return text.replaceAll('](', '] (');
}

/** Splits `text` into what can be drawn as it is and the hidden characters in it. */
export function segments(text: string): Segment[] {
  const chars = Array.from(text);
  const result: Segment[] = [];
  let plain = '';
  const flush = (): void => {
    if (plain !== '') {
      result.push({ text: plain, hidden: false });
      plain = '';
    }
  };
  chars.forEach((char, index) => {
    const code = char.codePointAt(0) ?? 0;
    const joiner = JOINERS.has(code);
    const hidden = joiner
      ? !(joinsScript(chars[index - 1]) && joinsScript(chars[index + 1]))
      : isAlwaysHidden(code);
    if (hidden) {
      flush();
      result.push({ text: spelledOut(char), hidden: true });
    } else {
      plain += char;
    }
  });
  flush();
  return result;
}

/** Whether anything in `text` would be spelled out. */
export function hasHidden(text: string): boolean {
  return segments(text).some((segment) => segment.hidden);
}

/** `text` with its hidden characters spelled out, for places that take only a string. */
export function visible(text: string): string {
  return segments(text)
    .map((segment) => segment.text)
    .join('');
}

/** `text` for a line in which the editor draws `$(name)` as a sign: here it stays what it is. */
export function withoutSigns(text: string): string {
  return text.replace(/\$\(/g, '\\$(');
}
