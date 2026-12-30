// Colours for the code in an answer. A small reader of its own instead of a library: it
// knows comments, strings, numbers, keywords and names of the languages answers are mostly
// written in, which is what makes a block readable at a glance. It turns text into pieces
// of plain data and never into markup. What it does not know stays uncoloured.

export type TokenKind = 'comment' | 'string' | 'number' | 'keyword' | 'literal' | 'type' | 'function' | 'property' | 'added' | 'removed' | 'meta';

export interface Token {
  readonly text: string;
  readonly kind?: TokenKind;
}

/** Longer code is shown uncoloured: colouring it again for every piece of an answer would be felt. */
export const MAX_HIGHLIGHT_CHARS = 20_000;

interface Language {
  /** Comments, strings, numbers and words, each in a group of its own, in this order. */
  readonly pattern: RegExp;
  readonly keywords: ReadonlySet<string>;
  readonly literals: ReadonlySet<string>;
  /** A word that begins with a capital is a type. */
  readonly types: boolean;
  /** Keywords are found whatever their case, as in SQL. */
  readonly anyCase?: boolean;
  /** A string right before a colon is the name of a property, as in JSON. */
  readonly keys?: boolean;
}

const words = (list: string): ReadonlySet<string> => new Set(list.split(' '));

const NUMBER = String.raw`\b(?:0[xX][\da-fA-F_]+|0[bB][01_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?)\w*`;
const WORD = String.raw`[A-Za-z_$][\w$]*`;
const DOUBLE = String.raw`"(?:[^"\\\n]|\\.)*"?`;
const SINGLE = String.raw`'(?:[^'\\\n]|\\.)*'?`;
const BACKTICK = String.raw`\x60(?:[^\x60\\]|\\[\s\S])*\x60?`;
const SLASHES = String.raw`\/\/[^\n]*|\/\*[\s\S]*?(?:\*\/|$)`;
const HASH = String.raw`#[^\n]*`;

function language(
  comment: string,
  string: string,
  keywords: string,
  options: { literals?: string; types?: boolean; anyCase?: boolean; keys?: boolean; word?: string } = {},
): Language {
  return {
    pattern: new RegExp(`(${comment})|(${string})|(${NUMBER})|(${options.word ?? WORD})`, 'g'),
    keywords: words(keywords),
    literals: words(options.literals ?? 'true false null'),
    types: options.types ?? true,
    ...(options.anyCase === true ? { anyCase: true } : {}),
    ...(options.keys === true ? { keys: true } : {}),
  };
}

const SCRIPT = language(
  SLASHES,
  `${DOUBLE}|${SINGLE}|${BACKTICK}`,
  'abstract as async await break case catch class const continue debugger declare default delete do else enum export extends finally for from function get if implements import in instanceof interface keyof let namespace new of private protected public readonly return satisfies set static super switch this throw try type typeof var void while yield',
  { literals: 'true false null undefined NaN Infinity' },
);

const C_LIKE = language(
  SLASHES,
  `${DOUBLE}|${SINGLE}`,
  'abstract as auto bool boolean break byte case catch char class const constexpr continue default defer delete do double else enum explicit extends extern final finally float for foreach func fun go goto if implements import in inline instanceof int interface internal is long map namespace new operator out override package private protected public range readonly ref return sealed select short signed sizeof static struct super switch template this throw throws try typedef typename union unsigned using val var virtual void volatile when while',
  { literals: 'true false null nil nullptr NULL iota' },
);

const RUST = language(
  SLASHES,
  String.raw`b?${DOUBLE}|b?'(?:[^'\\\n]|\\.)'`,
  'as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait type unsafe use where while',
  { literals: 'true false None Some Ok Err' },
);

const PYTHON = language(
  HASH,
  String.raw`[rbfuRBFU]{0,2}(?:"""[\s\S]*?(?:"""|$)|'''[\s\S]*?(?:'''|$)|${DOUBLE}|${SINGLE})`,
  'and as assert async await break case class continue def del elif else except finally for from global if import in is lambda match nonlocal not or pass raise return try while with yield',
  { literals: 'True False None self cls' },
);

const SHELL = language(
  String.raw`(?<![\w$\\])#[^\n]*`,
  String.raw`${DOUBLE}|'[^']*'?|\$\{[^}\n]*\}?|\$[\w@#?*!-]+`,
  'if then else elif fi for while until do done case esac in function select time return exit export local readonly declare unset source alias set shift break continue',
  { literals: 'true false', types: false, word: String.raw`[A-Za-z_][\w-]*` },
);

const DATA = language(HASH, `${DOUBLE}|${SINGLE}`, '', { literals: 'true false null yes no on off', types: false, keys: true });

const JSON_LIKE = language(SLASHES, DOUBLE, '', { types: false, keys: true });

const SQL = language(
  String.raw`--[^\n]*|\/\*[\s\S]*?(?:\*\/|$)`,
  String.raw`'(?:[^']|'')*'?|${DOUBLE}`,
  'add all alter and as asc begin between by case check column commit constraint create cross database default delete desc distinct drop else end exists foreign from full group having if in index inner insert into is join key left like limit not offset on or order outer primary references returning right rollback select set table then union unique update values view when where with',
  { literals: 'true false null', types: false, anyCase: true },
);

const CSS = language(
  String.raw`\/\*[\s\S]*?(?:\*\/|$)`,
  `${DOUBLE}|${SINGLE}`,
  '',
  { literals: '', types: false, word: String.raw`@[\w-]+|#[\da-fA-F]{3,8}\b|--[\w-]+|[A-Za-z_][\w-]*` },
);

const LANGUAGES: Readonly<Record<string, Language>> = {
  javascript: SCRIPT, js: SCRIPT, jsx: SCRIPT, mjs: SCRIPT, cjs: SCRIPT, typescript: SCRIPT, ts: SCRIPT, tsx: SCRIPT,
  c: C_LIKE, h: C_LIKE, cpp: C_LIKE, 'c++': C_LIKE, cc: C_LIKE, csharp: C_LIKE, cs: C_LIKE, java: C_LIKE, kotlin: C_LIKE, kt: C_LIKE,
  go: C_LIKE, golang: C_LIKE, swift: C_LIKE, php: C_LIKE, dart: C_LIKE, scala: C_LIKE,
  rust: RUST, rs: RUST,
  python: PYTHON, py: PYTHON,
  bash: SHELL, sh: SHELL, shell: SHELL, zsh: SHELL, fish: SHELL, console: SHELL, powershell: SHELL, ps1: SHELL, dockerfile: SHELL, makefile: SHELL,
  yaml: DATA, yml: DATA, toml: DATA, ini: DATA, env: DATA, properties: DATA,
  json: JSON_LIKE, jsonc: JSON_LIKE, json5: JSON_LIKE,
  sql: SQL, postgres: SQL, postgresql: SQL, mysql: SQL, sqlite: SQL,
  css: CSS, scss: CSS, less: CSS,
};

const MARKUP = new Set(['html', 'xml', 'svg', 'vue', 'xhtml']);
const SHELLS = new Set(['bash', 'sh', 'shell', 'zsh', 'fish', 'console', 'powershell', 'ps1', 'cmd', 'bat']);

/** A block in one of these is a command, which a terminal can take. */
export function isShell(lang: string): boolean {
  return SHELLS.has(lang.toLowerCase());
}

/** The name a block is headed by: the language as written, or `text` where none was given. */
export function languageLabel(lang: string): string {
  return lang === '' ? 'text' : lang.toLowerCase();
}

/** Endings of file names that are not themselves the name of a language here. */
const ENDINGS: Readonly<Record<string, string>> = { mts: 'ts', cts: 'ts', hpp: 'cpp', hh: 'cpp', cxx: 'cpp', htm: 'html', xsd: 'xml', bash: 'sh', psm1: 'ps1', sass: 'scss', pyi: 'py', mk: 'makefile', cfg: 'ini', conf: 'ini', lock: 'toml' };

/** The language a file is written in, by its name: for colouring its lines. Empty where the name does not say. */
export function languageOf(path: string): string {
  const name = (path.split(/[\\/]/).pop() ?? '').toLowerCase();
  if (/^(?:dockerfile|containerfile)(?:\.|$)/.test(name) || /^(?:gnu)?makefile$/.test(name)) {
    return name.includes('makefile') ? 'makefile' : 'dockerfile';
  }
  if (/^\.env(?:\.|$)/.test(name)) {
    return 'env';
  }
  const ending = /\.([a-z0-9+]+)$/.exec(name)?.[1] ?? '';
  const lang = ENDINGS[ending] ?? ending;
  return Object.hasOwn(LANGUAGES, lang) || MARKUP.has(lang) ? lang : '';
}

function push(out: Token[], text: string, kind?: TokenKind): void {
  if (text === '') {
    return;
  }
  const last = out[out.length - 1];
  if (last !== undefined && last.kind === kind) {
    out[out.length - 1] = kind === undefined ? { text: last.text + text } : { text: last.text + text, kind };
  } else {
    out.push(kind === undefined ? { text } : { text, kind });
  }
}

function diff(source: string): Token[] {
  const out: Token[] = [];
  source.split('\n').forEach((line, index, lines) => {
    const kind: TokenKind | undefined =
      /^(?:@@|diff |index |--- |\+\+\+ )/.test(line) ? 'meta' : line.startsWith('+') ? 'added' : line.startsWith('-') ? 'removed' : undefined;
    push(out, index < lines.length - 1 ? `${line}\n` : line, kind);
  });
  return out;
}

const TAG = /(<!--[\s\S]*?(?:-->|$))|(<\/?[A-Za-z][\w:.-]*|\/?>)|("[^"]*"?|'[^']*'?)|([A-Za-z_:@][\w:.-]*)(?==)/g;

function markup(source: string): Token[] {
  const out: Token[] = [];
  let at = 0;
  let inTag = false;
  for (const match of source.matchAll(TAG)) {
    const [whole, comment, tag, string, attribute] = match;
    const from = match.index;
    // Outside a tag a quote or a name is the text of the page.
    if ((string !== undefined || attribute !== undefined) && !inTag) {
      continue;
    }
    push(out, source.slice(at, from));
    at = from + whole.length;
    if (comment !== undefined) {
      push(out, whole, 'comment');
    } else if (tag !== undefined) {
      inTag = tag.startsWith('<');
      push(out, whole, 'keyword');
    } else {
      push(out, whole, string !== undefined ? 'string' : 'property');
    }
  }
  push(out, source.slice(at));
  return out;
}

function scan(source: string, lang: Language): Token[] {
  const out: Token[] = [];
  let at = 0;
  for (const match of source.matchAll(lang.pattern)) {
    const [whole, comment, string, number, word] = match;
    const from = match.index;
    push(out, source.slice(at, from));
    at = from + whole.length;
    const after = source.slice(at, at + 24);
    if (comment !== undefined) {
      push(out, whole, 'comment');
    } else if (string !== undefined) {
      push(out, whole, lang.keys === true && /^\s*:/.test(after) ? 'property' : 'string');
    } else if (number !== undefined) {
      push(out, whole, 'number');
    } else if (word !== undefined) {
      const name = lang.anyCase === true ? word.toLowerCase() : word;
      const kind: TokenKind | undefined = lang.keywords.has(name)
        ? 'keyword'
        : lang.literals.has(name)
          ? 'literal'
          : /^[@#]|^--/.test(word)
            ? 'keyword'
            : lang.keys === true && /^\s*[:=](?!=)/.test(after) && /(^|\n)[ \t-]*$/.test(source.slice(Math.max(0, from - 80), from))
              ? 'property'
              : /^\(/.test(after)
                ? 'function'
                : lang.types && /^[A-Z][\w$]*[a-z]/.test(word)
                  ? 'type'
                  : undefined;
      push(out, whole, kind);
    }
  }
  push(out, source.slice(at));
  return out;
}

/** The code in pieces, each with what it is. Joined, the pieces are the code, unchanged. */
export function highlight(source: string, lang: string): Token[] {
  const name = lang.toLowerCase();
  if (source === '') {
    return [];
  }
  if (source.length > MAX_HIGHLIGHT_CHARS) {
    return [{ text: source }];
  }
  if (name === 'diff' || name === 'patch') {
    return diff(source);
  }
  if (MARKUP.has(name)) {
    return markup(source);
  }
  const known = LANGUAGES[name];
  return known === undefined ? [{ text: source }] : scan(source, known);
}
