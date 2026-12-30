// `pyproject.toml` as the program tells it, and what the view beside the text and its page
// say to each other. The program reads the file; nothing here knows TOML. A field that is
// missing or of another type is treated as absent.

import { count, defined, isRecord, list, record, text, texts } from './read';

export interface Told {
  readonly text: string;
  readonly says?: string;
  readonly line: number;
}

export type Held = 'fixed' | 'bounded' | 'open' | 'any' | 'elsewhere' | 'unknown';
export type UseState = 'current' | 'outdated' | 'moving' | 'missing';

export interface Dependency {
  readonly name: string;
  readonly extras: readonly string[];
  readonly written?: string;
  readonly means: string;
  readonly held: Held;
  readonly only?: string;
  readonly from?: string;
  readonly locked?: string;
  readonly state?: UseState;
  readonly newest?: string;
  /** The id a change of the version is asked for by. */
  readonly use?: string;
  readonly line: number;
}

export type GroupKind = 'main' | 'optional' | 'group' | 'environment';

export interface Group {
  readonly kind: GroupKind;
  readonly name: string;
  readonly origin: string;
  readonly how?: string;
  readonly includes: readonly string[];
  readonly items: readonly Dependency[];
  readonly more: number;
  readonly line: number;
}

export type SourceKind = 'index' | 'publish' | 'git' | 'folder' | 'file' | 'workspace';

export interface Source {
  readonly kind: SourceKind;
  readonly name: string;
  readonly address?: string;
  /** The address signs in. That part of it never leaves the program. */
  readonly hidden: boolean;
  readonly says: string;
  readonly packages: readonly string[];
  readonly line: number;
}

export type CommandKind = 'script' | 'gui' | 'plugin' | 'task';

export interface Command {
  readonly kind: CommandKind;
  readonly name: string;
  readonly runs: string;
  readonly says: string;
  readonly how?: string;
  readonly origin: string;
  readonly line: number;
}

export interface Setting {
  readonly name: string;
  readonly value: string;
  readonly line: number;
}

export interface Tool {
  readonly key: string;
  readonly name: string;
  readonly known: boolean;
  readonly does?: string;
  readonly says: string;
  readonly settings: readonly Setting[];
  readonly count: number;
  readonly untold: number;
  readonly line: number;
}

export interface Build {
  readonly backend?: string;
  readonly says: string;
  readonly requires: readonly Dependency[];
  readonly line: number;
}

export interface FilePlace {
  readonly path: string;
  readonly line?: number;
}

export type Does = 'install' | 'test' | 'lint' | 'format' | 'types' | 'check' | 'build' | 'publish' | 'run';
export type PartKind = 'group' | 'extra' | 'tool' | 'command' | 'build' | 'project';

export interface JobUse {
  readonly job: string;
  readonly does: Does;
  readonly says: string;
  readonly runs?: string;
  /** `guessed`: only a name says so. Nothing is done on a guess. */
  readonly certainty: 'read' | 'guessed';
  readonly place?: FilePlace;
  readonly from?: string;
  readonly about: readonly { readonly kind: PartKind; readonly name: string }[];
}

export interface Pipeline {
  readonly entry: FilePlace;
  readonly incomplete: boolean;
  readonly uses: readonly JobUse[];
  readonly more: number;
}

export interface Rest {
  readonly name: string;
  readonly says: string;
  readonly line: number;
}

export interface Broken {
  readonly text: string;
  readonly line: number;
  readonly column: number;
}

export interface Pyproject {
  readonly broken?: Broken;
  readonly about: {
    readonly name?: Told;
    readonly version?: Told;
    readonly description?: Told;
    readonly python?: Told;
    readonly more: readonly Told[];
  };
  readonly writtenFor: readonly string[];
  readonly groups: readonly Group[];
  readonly lock?: { readonly name: string; readonly place: FilePlace };
  readonly sources: readonly Source[];
  readonly commands: readonly Command[];
  readonly tools: readonly Tool[];
  readonly build?: Build;
  readonly pipeline?: Pipeline;
  readonly rest: readonly Rest[];
}

function optional<K extends string, V>(key: K, value: V | undefined): { readonly [P in K]?: V } {
  return (value === undefined ? {} : { [key]: value }) as { readonly [P in K]?: V };
}

function oneOf<T extends string>(known: readonly T[], value: unknown): T | undefined {
  return known.find((entry) => entry === value);
}

function many<T>(value: unknown, read: (entry: unknown) => T | undefined, most = 500): T[] {
  return list(value).slice(0, most).map(read).filter(defined);
}

function lineOf(value: unknown): number {
  const line = count(value);
  return line === undefined || line < 1 ? 1 : Math.floor(line);
}

function place(value: unknown): FilePlace | undefined {
  const path = text(record(value)['path']);
  const line = count(record(value)['line']);
  return path === undefined || path === '' ? undefined : { path, ...(line !== undefined && line >= 1 ? { line: Math.floor(line) } : {}) };
}

function told(value: unknown): Told | undefined {
  const entry = record(value);
  const said = text(entry['text']);
  return said === undefined ? undefined : { text: said, ...optional('says', text(entry['says'])), line: lineOf(entry['line']) };
}

const HELD = ['fixed', 'bounded', 'open', 'any', 'elsewhere', 'unknown'] as const;
const STATES = ['current', 'outdated', 'moving', 'missing'] as const;

function dependency(value: unknown): Dependency | undefined {
  const entry = record(value);
  const name = text(entry['name']);
  if (name === undefined) {
    return undefined;
  }
  return {
    name,
    extras: texts(entry['extras']).slice(0, 20),
    ...optional('written', text(entry['written'])),
    means: text(entry['means']) ?? '',
    held: oneOf(HELD, entry['held']) ?? 'unknown',
    ...optional('only', text(entry['only'])),
    ...optional('from', text(entry['from'])),
    ...optional('locked', text(entry['locked'])),
    ...optional('state', oneOf(STATES, entry['state'])),
    ...optional('newest', text(entry['newest'])),
    ...optional('use', text(entry['use'])),
    line: lineOf(entry['line']),
  };
}

function group(value: unknown): Group | undefined {
  const entry = record(value);
  const kind = oneOf(['main', 'optional', 'group', 'environment'] as const, entry['kind']);
  if (kind === undefined) {
    return undefined;
  }
  return {
    kind,
    name: text(entry['name']) ?? '',
    origin: text(entry['origin']) ?? '',
    ...optional('how', text(entry['how'])),
    includes: texts(entry['includes']).slice(0, 50),
    items: many(entry['items'], dependency),
    more: count(entry['more']) ?? 0,
    line: lineOf(entry['line']),
  };
}

function source(value: unknown): Source | undefined {
  const entry = record(value);
  const kind = oneOf(['index', 'publish', 'git', 'folder', 'file', 'workspace'] as const, entry['kind']);
  if (kind === undefined) {
    return undefined;
  }
  return {
    kind,
    name: text(entry['name']) ?? '',
    ...optional('address', text(entry['address'])),
    hidden: entry['hidden'] === true,
    says: text(entry['says']) ?? '',
    packages: texts(entry['packages']).slice(0, 100),
    line: lineOf(entry['line']),
  };
}

function command(value: unknown): Command | undefined {
  const entry = record(value);
  const kind = oneOf(['script', 'gui', 'plugin', 'task'] as const, entry['kind']);
  const name = text(entry['name']);
  if (kind === undefined || name === undefined) {
    return undefined;
  }
  return {
    kind,
    name,
    runs: text(entry['runs']) ?? '',
    says: text(entry['says']) ?? '',
    ...optional('how', text(entry['how'])),
    origin: text(entry['origin']) ?? '',
    line: lineOf(entry['line']),
  };
}

function tool(value: unknown): Tool | undefined {
  const entry = record(value);
  const key = text(entry['key']);
  if (key === undefined) {
    return undefined;
  }
  const settings = many(entry['settings'], (one): Setting | undefined => {
    const name = text(record(one)['name']);
    return name === undefined ? undefined : { name, value: text(record(one)['value']) ?? '', line: lineOf(record(one)['line']) };
  });
  return {
    key,
    name: text(entry['name']) ?? key,
    known: entry['known'] === true,
    ...optional('does', text(entry['does'])),
    says: text(entry['says']) ?? '',
    settings,
    count: count(entry['count']) ?? settings.length,
    untold: count(entry['untold']) ?? 0,
    line: lineOf(entry['line']),
  };
}

const DOES = ['install', 'test', 'lint', 'format', 'types', 'check', 'build', 'publish', 'run'] as const;
const PART_KINDS = ['group', 'extra', 'tool', 'command', 'build', 'project'] as const;

function jobUse(value: unknown): JobUse | undefined {
  const entry = record(value);
  const [job, does] = [text(entry['job']), oneOf(DOES, entry['does'])];
  if (job === undefined || does === undefined) {
    return undefined;
  }
  return {
    job,
    does,
    says: text(entry['says']) ?? '',
    ...optional('runs', text(entry['runs'])),
    // Anything the program does not call read is taken for the weaker of the two.
    certainty: entry['certainty'] === 'read' ? 'read' : 'guessed',
    ...optional('place', place(entry['place'])),
    ...optional('from', text(entry['from'])),
    about: many(entry['about'], (part) => {
      const kind = oneOf(PART_KINDS, record(part)['kind']);
      return kind === undefined ? undefined : { kind, name: text(record(part)['name']) ?? '' };
    }),
  };
}

function pipeline(value: unknown): Pipeline | undefined {
  const entry = record(value);
  const at = place(entry['entry']);
  if (at === undefined) {
    return undefined;
  }
  return { entry: at, incomplete: entry['incomplete'] === true, uses: many(entry['uses'], jobUse), more: count(entry['more']) ?? 0 };
}

/** Reads what the program answered to `repo/pyproject`. */
export function pyproject(value: unknown): Pyproject | undefined {
  if (!isRecord(value)) {
    return undefined;
  }
  const about = record(value['about']);
  const broken = record(value['broken']);
  const why = text(broken['text']);
  const build = record(value['build']);
  const lock = record(value['lock']);
  const [lockName, lockPlace] = [text(lock['name']), place(lock['place'])];
  return {
    ...(why === undefined ? {} : { broken: { text: why, line: lineOf(broken['line']), column: lineOf(broken['column']) } }),
    about: {
      ...optional('name', told(about['name'])),
      ...optional('version', told(about['version'])),
      ...optional('description', told(about['description'])),
      ...optional('python', told(about['python'])),
      more: many(about['more'], told, 20),
    },
    writtenFor: texts(value['writtenFor']).slice(0, 10),
    groups: many(value['groups'], group, 200),
    ...(lockName === undefined || lockPlace === undefined ? {} : { lock: { name: lockName, place: lockPlace } }),
    sources: many(value['sources'], source, 200),
    commands: many(value['commands'], command, 300),
    tools: many(value['tools'], tool, 200),
    ...(isRecord(value['build'])
      ? { build: { ...optional('backend', text(build['backend'])), says: text(build['says']) ?? '', requires: many(build['requires'], dependency, 100), line: lineOf(build['line']) } }
      : {}),
    ...optional('pipeline', pipeline(value['pipeline'])),
    rest: many(value['rest'], (one): Rest | undefined => {
      const name = text(record(one)['name']);
      return name === undefined ? undefined : { name, says: text(record(one)['says']) ?? '', line: lineOf(record(one)['line']) };
    }),
  };
}

/** Every file the answer names besides the one it is about: only these are opened on a click. */
export function placesOf(answer: Pyproject): FilePlace[] {
  const jobs = (answer.pipeline?.uses ?? []).map((use) => use.place).filter(defined);
  return [...(answer.lock === undefined ? [] : [answer.lock.place]), ...(answer.pipeline === undefined ? [] : [answer.pipeline.entry]), ...jobs];
}

// ----- how it is said -----

/** How firmly a version is held, in a word that stands beside the constraint. */
export const HELD_WORDS: Readonly<Record<Held, string>> = {
  fixed: 'Pinned',
  bounded: 'Range',
  open: 'Open',
  any: 'Any',
  elsewhere: 'Elsewhere',
  unknown: '',
};

/** The few words that stand beside a sign where the signs are explained. */
export const HELD_LEGEND: Readonly<Record<Held, string>> = {
  fixed: 'one version',
  bounded: 'a range',
  open: 'this or newer',
  any: 'any version',
  elsewhere: 'not by version',
  unknown: '',
};

/** The same for whoever rests on the word. */
export const HELD_HELP: Readonly<Record<Held, string>> = {
  fixed: 'Exactly this version is installed, until somebody changes the line.',
  bounded: 'Newer versions are taken by themselves, up to the limit that is written.',
  open: 'There is no upper limit: every newer version is taken, also one that breaks something.',
  any: 'No version is asked for: whatever is newest when it is installed.',
  elsewhere: 'Not taken from an index by version.',
  unknown: 'Written in a way that is shown as it stands.',
};

export const GROUP_WORDS: Readonly<Record<GroupKind, readonly [string, string]>> = {
  main: ['Always installed', 'Whoever installs the project gets these.'],
  optional: ['Optional part', 'Installed only when somebody asks for it by name.'],
  group: ['Development group', 'For those who work on the project. Never part of what is published.'],
  environment: ['Hatch environment', 'An environment Hatch sets up for one kind of work.'],
};

export const DOES_WORDS: Readonly<Record<Does, string>> = {
  install: 'Installs',
  test: 'Tests',
  lint: 'Lints',
  format: 'Formats',
  types: 'Checks types',
  check: 'Checks',
  build: 'Builds',
  publish: 'Publishes',
  run: 'Runs',
};

export function plural(number: number, one: string, many_: string): string {
  return `${number} ${number === 1 ? one : many_}`;
}

/** What a finding says about a dependency, or nothing where there is none worth a line. */
export function findingWords(entry: Pick<Dependency, 'state' | 'newest' | 'written'>): { readonly tone: 'warn' | 'err'; readonly words: string } | undefined {
  switch (entry.state) {
    case 'outdated':
      return { tone: 'warn', words: entry.newest === undefined ? 'A newer version is published.' : `Behind: ${entry.newest} is published.` };
    case 'missing':
      return { tone: 'err', words: entry.newest === undefined ? 'This version does not exist.' : `This version does not exist. The newest is ${entry.newest}.` };
    case 'moving':
      return { tone: 'warn', words: 'Moves by itself: what is installed can change without this line changing.' };
    default:
      return undefined;
  }
}

/** The dependencies with a finding, for the line at the top that says how many there are. */
export function findings(answer: Pyproject): Dependency[] {
  return answer.groups.flatMap((entry) => entry.items).filter((entry) => findingWords(entry) !== undefined);
}

/** The line of the entry the cursor is in: the last one that starts at or before it. */
export function entryAt(lines: readonly number[], cursor: number): number | undefined {
  let found: number | undefined;
  for (const line of lines) {
    if (line <= cursor && (found === undefined || line > found)) {
      found = line;
    }
  }
  return found;
}

// ----- between the view and its page -----

export type PyprojectCommand = 'manageTrust' | 'restart' | 'showLog';

export interface PyprojectState {
  /** The file as the user knows it: its path in the workspace. */
  readonly file: string;
  /** Why nothing can be read at the moment, and what helps. */
  readonly why?: string;
  readonly whyAction?: PyprojectCommand;
  /** Whether a version can be changed from here. */
  readonly canChange: boolean;
}

export type ToPyproject =
  | { readonly type: 'state'; readonly state: PyprojectState }
  /** What the program read. `serial` counts up with every text that was asked about. */
  | { readonly type: 'answer'; readonly serial: number; readonly answer: unknown }
  | { readonly type: 'failure'; readonly reason: 'unsupported' | 'stopped' | 'tooLarge' | 'other'; readonly message: string }
  | { readonly type: 'cursor'; readonly line: number }
  /** The text changed and is being read again. */
  | { readonly type: 'reading' };

export type FromPyproject =
  | { readonly type: 'ready' }
  /** A line of the file the view is about. */
  | { readonly type: 'open'; readonly line: number }
  /** Another file the answer named. */
  | { readonly type: 'openPlace'; readonly path: string; readonly line?: number }
  | { readonly type: 'changeVersion'; readonly use: string }
  | { readonly type: 'command'; readonly name: PyprojectCommand };

const MAX_PATH_CHARS = 4096;
const COMMANDS: readonly PyprojectCommand[] = ['manageTrust', 'restart', 'showLog'];

/** Reads a message of the page. Anything that is none is `undefined`. */
export function fromPyprojectPage(raw: unknown): FromPyproject | undefined {
  if (!isRecord(raw)) {
    return undefined;
  }
  const line = count(raw['line']);
  const whole = line !== undefined && Number.isInteger(line) && line >= 1 && line <= 10_000_000 ? line : undefined;
  switch (raw['type']) {
    case 'ready':
      return { type: 'ready' };
    case 'open':
      return whole === undefined ? undefined : { type: 'open', line: whole };
    case 'openPlace': {
      const path = text(raw['path']);
      return path === undefined || path === '' || path.length > MAX_PATH_CHARS ? undefined : { type: 'openPlace', path, ...(whole === undefined ? {} : { line: whole }) };
    }
    case 'changeVersion': {
      const use = text(raw['use']);
      return use === undefined || use === '' || use.length > MAX_PATH_CHARS ? undefined : { type: 'changeVersion', use };
    }
    case 'command': {
      const name = COMMANDS.find((known) => known === raw['name']);
      return name === undefined ? undefined : { type: 'command', name };
    }
    default:
      return undefined;
  }
}
