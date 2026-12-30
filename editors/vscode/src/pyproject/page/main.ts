// The page beside a `pyproject.toml`: what the file says, most important first, in words.
// Every entry is a button that puts the cursor on its line. The page draws what the program
// read and knows nothing of the file itself; while the text cannot be read it keeps the
// last state that could, under a line that says where the text breaks.

import {
  type Broken,
  type Command,
  type Dependency,
  DOES_WORDS,
  entryAt,
  findings,
  findingWords,
  type FromPyproject,
  type Group,
  GROUP_WORDS,
  type Held,
  HELD_HELP,
  HELD_LEGEND,
  HELD_WORDS,
  type JobUse,
  type PartKind,
  plural,
  pyproject as readAnswer,
  type Pyproject,
  type PyprojectState,
  type Source,
  type SourceKind,
  type Told,
  type Tool,
  type ToPyproject,
} from '../../shared/pyproject';
import { isRecord } from '../../shared/read';
import { button, copyText, exact, h, icon, type IconName, iconButton, set, whenReleased, worded } from '../../webview/dom';
import { status } from '../../webview/parts';

interface VsCodeApi {
  postMessage(message: unknown): void;
  getState(): unknown;
  setState(state: unknown): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

const api = acquireVsCodeApi();
const post = (message: FromPyproject): void => api.postMessage(message);

type Child = Node | string | undefined | false;

let state: PyprojectState = { file: 'pyproject.toml', canChange: false };
/** The last answer that could be read, which stays while the text is broken. */
let good: Pyproject | undefined;
let broken: Broken | undefined;
/** Waits to say that the text is broken: a line that is half typed is whole again a moment later. */
let breaking: ReturnType<typeof setTimeout> | undefined;
const BREAK_AFTER_MS = 700;
let failure: Extract<ToPyproject, { type: 'failure' }> | undefined;
let reading = false;
let cursor: number | undefined;
let marked: number | undefined;
/** The tools whose settings were unfolded or folded by hand. */
const unfolded = new Map<string, boolean>();
const kept = api.getState();
if (isRecord(kept) && isRecord(kept['unfolded'])) {
  for (const [key, open] of Object.entries(kept['unfolded'])) {
    unfolded.set(key, open === true);
  }
}

/** Says that the text cannot be read once it stayed so for a moment. Until then the page is as it was. */
function breakSoon(found: Broken): void {
  clearTimeout(breaking);
  breaking = setTimeout(() => {
    broken = found;
    whenReleased(draw);
  }, BREAK_AFTER_MS);
}

const root = h('main', { class: 'pyproject' });
document.body.appendChild(root);

function capital(text: string): string {
  return text.slice(0, 1).toUpperCase() + text.slice(1);
}

function sentence(text: string): string {
  const said = capital(text.trim());
  return said === '' || /[.!?]$/.test(said) ? said : `${said}.`;
}

function mono(text: string, extra = ''): HTMLElement {
  const code = h('span', { class: `mono${extra === '' ? '' : ` ${extra}`}` });
  code.appendChild(exact(text));
  return code;
}

function lineNo(line: number | string): HTMLElement {
  return h('span', { class: 'line-no', 'aria-hidden': 'true' }, String(line));
}

/**
 * An entry that leads to its line in the text. What it says is its name for a screen
 * reader too; the line stands at its end.
 */
function jump(line: number, kind: string, ...children: Child[]): HTMLButtonElement {
  const entry = h('button', { type: 'button', class: `jump ${kind}`, 'data-line': String(line), tabindex: '-1', title: `Go to line ${line}` }, ...children, lineNo(line), h('span', { class: 'visually-hidden' }, `, line ${line}`));
  entry.addEventListener('click', () => post({ type: 'open', line }));
  return entry;
}

/** A command to type, with a button that copies it. */
function typed(command: string): HTMLElement {
  const copy = iconButton('Copy the command', 'copy', () => copyText(copy, command), { class: 'copy' });
  return h('span', { class: 'typed' }, mono(command), copy);
}

function part(id: string, title: string, sign: IconName, count: number | undefined, ...children: Child[]): HTMLElement {
  return h(
    'section',
    { class: 'part', id, 'aria-labelledby': `${id}-title` },
    h('h2', { class: 'part-title', id: `${id}-title` }, icon(sign), h('span', {}, title), count === undefined ? undefined : h('span', { class: 'count' }, String(count))),
    ...children,
  );
}

// ----- what the pipeline uses, told at the entry it is about -----

type Users = ReadonlyMap<string, readonly JobUse[]>;

function usersOf(answer: Pyproject): Users {
  const users = new Map<string, JobUse[]>();
  for (const use of answer.pipeline?.uses ?? []) {
    for (const about of use.about) {
      const key = `${about.kind}:${about.name}`;
      const known = users.get(key) ?? [];
      if (!known.some((one) => one.job === use.job)) {
        known.push(use);
      }
      users.set(key, known);
    }
  }
  return users;
}

function usedBy(users: Users, kind: PartKind, name: string): HTMLElement | undefined {
  const found = users.get(`${kind}:${name}`) ?? [];
  if (found.length === 0) {
    return undefined;
  }
  const sure = found.filter((use) => use.certainty === 'read');
  const line = h('p', { class: 'used-by muted' }, icon('stages'));
  const names = (uses: readonly JobUse[]): Child[] => uses.flatMap((use, index) => [index === 0 ? ' ' : ', ', mono(use.job)]);
  if (sure.length > 0) {
    line.append(h('span', {}, `Used in the pipeline by ${sure.length === 1 ? 'the job' : 'the jobs'}`, ...names(sure), '.'));
  } else {
    line.append(h('span', { class: 'guess' }, `Probably used in the pipeline by ${found.length === 1 ? 'the job' : 'the jobs'}`, ...names(found), '. A guess from the name.'));
  }
  return line;
}

// ----- the project -----

function fact(label: string, told: Told, written?: string): HTMLElement {
  const value = h('span', { class: 'fact-value' });
  value.append(...worded(told.says ?? told.text));
  const entry = jump(told.line, 'fact', h('span', { class: 'fact-label' }, label), value, written === undefined ? undefined : h('span', { class: 'visually-hidden' }, `, written ${written}`));
  if (written !== undefined) {
    // The text is right beside the page: what is written there is said, not drawn a second time.
    entry.title = `Written ${written}. Go to line ${told.line}`;
  }
  return entry;
}

/** The tools that manage the project; a standard it follows is no tool. */
function managed(writtenFor: readonly string[]): HTMLElement | undefined {
  const standards = writtenFor.filter((name) => name.startsWith('PEP '));
  const tools = writtenFor.filter((name) => !name.startsWith('PEP '));
  if (tools.length === 0 && standards.length === 0) {
    return undefined;
  }
  const words = tools.length > 0 ? `Managed with ${tools.length === 1 ? (tools[0] ?? '') : `${tools.slice(0, -1).join(', ')} and ${tools.at(-1) ?? ''}`}.` : 'Written the standard way, for no tool in particular.';
  const said = h('span', { class: 'managed' }, words);
  if (standards.length > 0) {
    said.title = `The project is described as ${standards.join(' and ')} say, the standard every tool reads.`;
  }
  return said;
}

function head(answer: Pyproject): HTMLElement {
  const about = answer.about;
  const isSetLater = about.version?.says !== undefined;
  const title = h('div', { class: 'title' });
  title.append(h('h1', {}, about.name === undefined ? h('span', { class: 'name unnamed' }, 'A project without a name') : jump(about.name.line, 'name', h('span', {}, exact(about.name.text)))));
  if (about.version !== undefined && !isSetLater) {
    title.append(jump(about.version.line, 'version', mono(about.version.text)));
  }
  const facts = h('div', { class: 'facts' });
  if (about.version !== undefined && isSetLater) {
    facts.append(fact('Version', { ...about.version, says: `${capital(about.version.text)}. ${about.version.says ?? ''}` }));
  }
  if (about.python !== undefined) {
    facts.append(fact('Python', about.python, about.python.says === undefined ? undefined : about.python.text));
  }
  for (const more of about.more) {
    facts.append(fact(more.text, { ...more, text: more.says ?? '', ...(more.says === undefined ? {} : { says: more.says }) }));
  }
  const meta = h('p', { class: 'meta muted' });
  const by = managed(answer.writtenFor);
  if (by !== undefined) {
    meta.append(by);
  }
  if (answer.lock !== undefined) {
    const lock = answer.lock;
    meta.append(' Installed versions are held in ', button(lock.name, { class: 'link mono' }, () => post({ type: 'openPlace', path: lock.place.path })), '.');
  }
  return h(
    'header',
    { class: 'head' },
    title,
    about.description === undefined ? undefined : jump(about.description.line, 'description', h('span', {}, exact(about.description.text))),
    // What needs a look comes before everything that is merely so.
    findingsLine(answer),
    facts.childElementCount > 0 ? facts : undefined,
    meta.childNodes.length > 0 ? meta : undefined,
  );
}

// ----- dependencies -----

/** How firmly a version is held, as a sign: a point, a stretch with two ends, one that runs on, anything. */
const HELD_SIGNS: Readonly<Record<Held, readonly [string, boolean]>> = {
  fixed: ['M8 5a3 3 0 1 0 0 6 3 3 0 1 0 0-6z', true],
  bounded: ['M3 4.5v7M13 4.5v7M3 8h10', false],
  open: ['M3 4.5v7M3 8h10.5M10 4.5 13.5 8 10 11.5', false],
  any: ['M8 3v10M3.7 5.5l8.6 5M12.3 5.5l-8.6 5', false],
  elsewhere: ['M6.5 3.5h-3v9h9v-3M9 3.5h3.5V7M12.5 3.5 7.5 8.5', false],
  unknown: ['M6 6.2a2 2 0 1 1 3 1.7c-.7.4-1 .9-1 1.6M8 12.3v.2', false],
};

function heldSign(held: Held): SVGSVGElement {
  const [d, filled] = HELD_SIGNS[held];
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('class', `icon held-sign ${held}`);
  svg.setAttribute('aria-hidden', 'true');
  const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  path.setAttribute('d', d);
  path.setAttribute('fill', filled ? 'currentColor' : 'none');
  path.setAttribute('stroke', 'currentColor');
  path.setAttribute('stroke-width', '1.5');
  path.setAttribute('stroke-linecap', 'round');
  path.setAttribute('stroke-linejoin', 'round');
  svg.appendChild(path);
  return svg;
}

/** The sign with its word for whoever rests on it, and for a screen reader. */
function heldMark(held: Held): HTMLElement {
  const word = HELD_WORDS[held];
  return h('span', { class: `held ${held}`, title: word === '' ? HELD_HELP[held] : `${word}. ${HELD_HELP[held]}` }, heldSign(held), word === '' ? undefined : h('span', { class: 'visually-hidden' }, `${word}: `));
}

/** What the signs of a part mean, once, for the ones that occur in it. */
function legend(groups: readonly Group[]): HTMLElement | undefined {
  const order: readonly Held[] = ['fixed', 'bounded', 'open', 'any', 'elsewhere'];
  const held = new Set(groups.flatMap((entry) => entry.items.map((item) => item.held)));
  const shown = order.filter((one) => held.has(one));
  if (shown.length === 0) {
    return undefined;
  }
  return h('p', { class: 'legend muted', 'aria-hidden': 'true' }, ...shown.map((one) => h('span', { class: 'legend-item', title: HELD_HELP[one] }, heldSign(one), HELD_LEGEND[one])));
}

function dependency(entry: Dependency): HTMLElement {
  const name = h('span', { class: 'dep-name' }, mono(entry.name), entry.extras.length > 0 ? h('span', { class: 'extras mono', title: 'Optional parts of the package that are asked for' }, `[${entry.extras.join(', ')}]`) : undefined);
  const means = h('span', { class: 'dep-means' });
  means.append(...worded(entry.means));
  if (entry.only !== undefined) {
    means.append(h('span', { class: 'dep-note' }, ' \u00b7 ', ...worded(entry.only)));
  }
  // A repository is named by what the line means already.
  if (entry.from !== undefined && entry.from !== 'Git') {
    means.append(h('span', { class: 'dep-note' }, ' \u00b7 from ', mono(entry.from)));
  }
  const installed = entry.locked === undefined ? undefined : h('span', { class: 'dep-installed', title: 'The version the lock file holds: what is installed' }, h('span', { class: 'visually-hidden' }, ', '), h('span', { class: 'dep-installed-word' }, 'installed '), mono(entry.locked));
  const written = entry.written === undefined ? undefined : h('span', { class: 'visually-hidden' }, `, written ${entry.written}, `);
  const main = jump(entry.line, 'dep-main', heldMark(entry.held), name, installed, written, means);
  if (entry.written !== undefined) {
    // The text is right beside the page: what is written there is said, not drawn a second time.
    main.title = `Written ${entry.written}. Go to line ${entry.line}`;
  }
  const found = findingWords(entry);
  const row = h('div', { class: `dep${found === undefined ? '' : ` has-finding ${found.tone}`}`, role: 'listitem' }, main);
  if (found !== undefined) {
    const use = entry.use;
    row.append(
      h(
        'div',
        { class: `finding state ${found.tone}` },
        icon(found.tone === 'err' ? 'cross' : 'problem'),
        h('span', {}, found.words),
        use !== undefined && state.canChange ? button('Change\u2026', { class: 'quiet small' }, () => post({ type: 'changeVersion', use })) : undefined,
      ),
    );
  }
  return row;
}

function group(entry: Group, users: Users): HTMLElement {
  const [title, help] = GROUP_WORDS[entry.kind];
  const sub = h('p', { class: 'group-sub muted' }, help);
  if (entry.how !== undefined) {
    sub.append(' Install with ', typed(entry.how));
  }
  const includes = entry.includes.length === 0 ? undefined : h('p', { class: 'group-sub muted' }, `Takes in ${entry.includes.length === 1 ? 'the group' : 'the groups'} `, ...entry.includes.flatMap((name, index) => [index === 0 ? '' : ', ', mono(name)]), ' whole.');
  const rows = h('div', { class: 'rows', role: 'list' }, ...entry.items.map(dependency));
  return h(
    'div',
    { class: 'group', 'data-part': `${entry.kind === 'optional' ? 'extra' : 'group'}:${entry.name}` },
    h('h3', {}, jump(entry.line, 'group-head', h('span', { class: 'group-word' }, title), entry.name === '' ? undefined : mono(entry.name, 'group-name'), h('span', { class: 'count' }, String(entry.items.length + entry.more)))),
    sub,
    includes,
    usedBy(users, entry.kind === 'optional' ? 'extra' : 'group', entry.name),
    entry.items.length > 0 ? rows : h('p', { class: 'muted empty' }, 'Nothing is named here.'),
    entry.more > 0 ? h('p', { class: 'muted' }, `And ${plural(entry.more, 'more entry', 'more entries')} that are not listed.`) : undefined,
  );
}

// ----- sources -----

const SOURCE_WORDS: Readonly<Record<SourceKind, readonly [string, IconName]>> = {
  index: ['Index', 'database'],
  publish: ['Publishes to', 'send'],
  git: ['Git repository', 'branch'],
  folder: ['Folder', 'folder'],
  file: ['File', 'file'],
  workspace: ['Workspace', 'layers'],
};

function source(entry: Source): HTMLElement {
  const [word, sign] = SOURCE_WORDS[entry.kind];
  const says = h('span', { class: 'src-says' });
  says.append(...worded(entry.says));
  if (entry.packages.length > 0) {
    says.append(' Used for ', ...entry.packages.flatMap((name, index) => [index === 0 ? '' : ', ', mono(name)]), '.');
  }
  return jump(
    entry.line,
    'src',
    h('span', { class: 'src-kind' }, icon(sign), word),
    entry.name === '' ? h('span', { class: 'src-name muted' }, 'without a name') : mono(entry.name, 'src-name'),
    entry.address === undefined ? undefined : mono(entry.address, 'src-address'),
    entry.hidden ? h('span', { class: 'src-hidden' }, icon('lock'), 'The address signs in. That part of it is not shown.') : undefined,
    says,
  );
}

// ----- commands -----

const COMMAND_WORDS: Readonly<Record<Command['kind'], string>> = { script: 'Program', gui: 'Window program', plugin: 'Plugin', task: 'Task' };

function command(entry: Command, users: Users): HTMLElement {
  const says = h('span', { class: 'cmd-says' });
  says.append(...worded(entry.says));
  const row = h('div', { class: 'cmd', 'data-part': `command:${entry.name}`, role: 'listitem' }, jump(entry.line, 'cmd-main', mono(entry.name, 'cmd-name'), h('span', { class: 'cmd-kind muted' }, COMMAND_WORDS[entry.kind]), mono(entry.runs, 'cmd-runs'), entry.says === '' ? undefined : says));
  const used = usedBy(users, 'command', entry.name);
  if (entry.how !== undefined || used !== undefined) {
    row.append(h('div', { class: 'cmd-how muted' }, entry.how === undefined ? undefined : h('span', {}, 'Start with ', typed(entry.how)), used));
  }
  return row;
}

// ----- tools -----

function tool(entry: Tool, users: Users): HTMLElement {
  const isTold = entry.says !== '';
  const open = unfolded.get(entry.key) ?? !isTold;
  const says = h('p', { class: 'tool-says' });
  says.append(...worded(entry.says));
  const summary = isTold
    ? entry.untold > 0
      ? `${entry.count === 1 ? 'The setting' : `All ${entry.count} settings`}, ${entry.untold} of them not in the sentence above`
      : entry.count === 1
        ? 'The setting as written'
        : `All ${entry.count} settings as written`
    : plural(entry.count, 'setting', 'settings');
  const details = h('details', { class: 'settings-list' }, h('summary', {}, summary));
  details.open = open;
  details.append(
    h(
      'div',
      { class: 'rows', role: 'list' },
      ...entry.settings.map((setting) => h('div', { role: 'listitem' }, jump(setting.line, 'setting', mono(setting.name, 'setting-name'), setting.value === '' ? h('span', { class: 'setting-value muted' }, 'a table') : mono(setting.value, 'setting-value')))),
    ),
  );
  if (entry.count > entry.settings.length) {
    details.append(h('p', { class: 'muted' }, `And ${plural(entry.count - entry.settings.length, 'more setting', 'more settings')} that are not listed.`));
  }
  details.addEventListener('toggle', () => {
    unfolded.set(entry.key, details.open);
    api.setState({ unfolded: Object.fromEntries(unfolded) });
  });
  return h(
    'div',
    { class: 'tool', 'data-part': `tool:${entry.key}` },
    h('h3', {}, jump(entry.line, 'tool-head', entry.known ? h('span', { class: 'tool-name' }, exact(entry.name)) : mono(entry.key, 'tool-name'), h('span', { class: 'tool-does muted' }, entry.known ? (entry.does ?? '') : 'Codevello does not know this tool. Its settings are listed as written.'))),
    isTold ? says : undefined,
    usedBy(users, 'tool', entry.key),
    entry.count > 0 ? details : h('p', { class: 'muted empty' }, 'Its table is empty.'),
  );
}

// ----- the pipeline -----

function scrollToPart(kind: PartKind, name: string): void {
  const key = kind === 'build' ? 'build' : kind === 'project' ? 'head' : `${kind}:${name}`;
  const found = key === 'build' ? document.getElementById('build') : key === 'head' ? root.querySelector<HTMLElement>('.head') : [...root.querySelectorAll<HTMLElement>('[data-part]')].find((entry) => entry.dataset['part'] === key);
  if (found === null || found === undefined) {
    return;
  }
  found.scrollIntoView({ block: 'center', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  found.querySelector<HTMLElement>('.jump')?.focus({ preventScroll: true });
  found.classList.remove('flash');
  // Measured once so that the class added next starts its animation anew.
  found.getBoundingClientRect();
  found.classList.add('flash');
}

const PART_WORDS: Readonly<Record<PartKind, string>> = { group: 'group', extra: 'optional part', tool: 'tool', command: 'command', build: 'build system', project: 'project' };

/** One use a job makes of the file. `again` is a further use of the job in the row above. */
function jobUse(use: JobUse, again: boolean): HTMLElement {
  const says = h('span', { class: 'use-says' });
  says.append(...worded(sentence(use.says)));
  const isGuess = use.certainty === 'guessed';
  const inside: Child[] = [
    mono(use.job, 'use-job'),
    h('span', { class: 'use-does' }, DOES_WORDS[use.does]),
    says,
    use.runs === undefined ? undefined : mono(use.runs, 'use-runs'),
    isGuess ? h('span', { class: 'certainty guessed' }, icon('question'), use.runs === undefined ? 'A guess: only the name of the job says so.' : 'A guess: the job does not work in the folder of this file for sure.') : undefined,
    use.from === undefined ? undefined : h('span', { class: 'use-from muted' }, 'The job comes from ', mono(use.from), '.'),
  ];
  const place = use.place;
  let main: HTMLElement;
  if (place === undefined) {
    main = h('div', { class: 'use-main' }, ...inside);
  } else {
    const where = place.line === undefined ? 'the pipeline file' : `line ${place.line} of the pipeline file`;
    const entry = h('button', { type: 'button', class: 'jump use-main', tabindex: '-1', title: `Go to ${where}` }, ...inside, lineNo(place.line ?? ''), h('span', { class: 'visually-hidden' }, `, ${where}`));
    entry.addEventListener('click', () => post({ type: 'openPlace', path: place.path, ...(place.line === undefined ? {} : { line: place.line }) }));
    main = entry;
  }
  const row = h('div', { class: `use${isGuess ? ' guessed' : ''}${again ? ' again' : ''}`, role: 'listitem' }, main);
  const named = use.about;
  if (named.length > 0) {
    row.append(
      h(
        'div',
        { class: 'use-about' },
        ...named.map((about) => button(about.name === '' ? `Show the ${PART_WORDS[about.kind]}` : `Show the ${PART_WORDS[about.kind]} ${about.name}`, { class: 'ghost small about' }, () => scrollToPart(about.kind, about.name), icon('toEnd'), h('span', {}, about.name === '' ? PART_WORDS[about.kind] : `${PART_WORDS[about.kind]} ${about.name}`))),
      ),
    );
  }
  return row;
}

function pipelinePart(answer: Pyproject): HTMLElement {
  const pipeline = answer.pipeline;
  if (pipeline === undefined) {
    return part('pipeline', 'Pipeline', 'stages', undefined, h('p', { class: 'muted empty' }, 'No ', mono('.gitlab-ci.yml'), ' was found in the repository of this file, so nothing can be said about jobs.'));
  }
  const name = pipeline.entry.path.split(/[\\/]/).pop() ?? pipeline.entry.path;
  const lead = h('p', { class: 'muted lead' }, 'What the jobs in ', button(name, { class: 'link mono' }, () => post({ type: 'openPlace', path: pipeline.entry.path })), ' use of this file, as far as their scripts show it. Anything else is marked as a guess.');
  return part(
    'pipeline',
    'Pipeline',
    'stages',
    pipeline.uses.length,
    lead,
    pipeline.incomplete ? status('warn', 'A file the pipeline includes could not be read, so there may be more jobs than these.') : undefined,
    pipeline.uses.length === 0 ? h('p', { class: 'muted empty' }, 'No job was seen to install from this file, run one of its tools, or build or publish the package.') : h('div', { class: 'rows', role: 'list' }, ...pipeline.uses.map((use, at) => jobUse(use, pipeline.uses[at - 1]?.job === use.job))),
    pipeline.more > 0 ? h('p', { class: 'muted' }, `And ${plural(pipeline.more, 'more use', 'more uses')} that are not listed.`) : undefined,
  );
}

// ----- the whole page -----

interface Named {
  readonly id: string;
  readonly title: string;
  readonly count?: number;
}

function parts(answer: Pyproject): { readonly nav: Named[]; readonly sections: HTMLElement[] } {
  const users = usersOf(answer);
  const nav: Named[] = [];
  const sections: HTMLElement[] = [];
  const add = (id: string, title: string, section: HTMLElement, count?: number): void => {
    nav.push({ id, title, ...(count === undefined ? {} : { count }) });
    sections.push(section);
  };
  const total = answer.groups.reduce((sum, entry) => sum + entry.items.length + entry.more, 0);
  add('dependencies', 'Dependencies', part('dependencies', 'Dependencies', 'box', total, legend(answer.groups), ...(answer.groups.length > 0 ? answer.groups.map((entry) => group(entry, users)) : [h('p', { class: 'muted empty' }, 'The file names no dependencies.')])), total);
  if (answer.sources.length > 0) {
    add('sources', 'Sources', part('sources', 'Sources', 'globe', answer.sources.length, h('p', { class: 'muted lead' }, 'Where packages come from, if not from PyPI alone.'), h('div', { class: 'rows', role: 'list' }, ...answer.sources.map((entry) => h('div', { role: 'listitem' }, source(entry))))), answer.sources.length);
  }
  if (answer.commands.length > 0) {
    add('commands', 'Commands', part('commands', 'Commands', 'terminal', answer.commands.length, h('div', { class: 'rows', role: 'list' }, ...answer.commands.map((entry) => command(entry, users)))), answer.commands.length);
  }
  if (answer.tools.length > 0) {
    add('tools', 'Tools', part('tools', 'Tools', 'sliders', answer.tools.length, ...answer.tools.map((entry) => tool(entry, users))), answer.tools.length);
  }
  if (answer.build !== undefined) {
    const build = answer.build;
    const says = h('span', { class: 'build-says' });
    says.append(...worded(build.says));
    add(
      'build',
      'Build',
      part(
        'build',
        'Build',
        'archive',
        undefined,
        jump(build.line, 'build-head', says, build.backend === undefined ? undefined : mono(build.backend, 'build-backend')),
        usedBy(users, 'build', ''),
        build.requires.length === 0 ? undefined : h('p', { class: 'muted lead' }, 'Needed to build it:'),
        build.requires.length === 0 ? undefined : h('div', { class: 'rows', role: 'list' }, ...build.requires.map(dependency)),
      ),
    );
  }
  add('pipeline', 'Pipeline', pipelinePart(answer), answer.pipeline?.uses.length);
  if (answer.rest.length > 0) {
    add(
      'rest',
      'Also in this file',
      part(
        'rest',
        'Also in this file',
        'list',
        answer.rest.length,
        h('p', { class: 'muted lead' }, 'What none of the parts above tells, so that nothing in the file goes unseen.'),
        h('div', { class: 'rows', role: 'list' }, ...answer.rest.map((entry) => h('div', { role: 'listitem' }, jump(entry.line, 'setting', mono(entry.name, 'setting-name'), h('span', { class: 'setting-value' }, exact(entry.says)))))),
      ),
      answer.rest.length,
    );
  }
  return { nav, sections };
}

function focusFirst(section: HTMLElement | null): void {
  section?.scrollIntoView({ block: 'start' });
  section?.querySelector<HTMLElement>('.jump')?.focus({ preventScroll: true });
}

function notices(): HTMLElement[] {
  const lines: HTMLElement[] = [];
  if (state.why !== undefined) {
    const action = state.whyAction;
    const words: Readonly<Record<NonNullable<PyprojectState['whyAction']>, string>> = { manageTrust: 'Manage Workspace Trust', restart: 'Start Again', showLog: 'Show the Log' };
    lines.push(h('div', { class: 'notice' }, status(state.why.endsWith('\u2026') ? 'busy' : 'info', state.why), action === undefined ? undefined : button(words[action], { class: 'quiet small' }, () => post({ type: 'command', name: action }))));
  } else if (failure !== undefined) {
    const words =
      failure.reason === 'unsupported'
        ? 'This version of the codevello program does not read `pyproject.toml` yet. A newer one does.'
        : failure.reason === 'stopped'
          ? 'The codevello program stopped. The file is read again once it runs.'
          : failure.message;
    lines.push(h('div', { class: 'notice' }, status(failure.reason === 'other' ? 'err' : 'info', words), failure.reason === 'stopped' ? button('Start Again', { class: 'quiet small' }, () => post({ type: 'command', name: 'restart' })) : undefined));
  } else if (reading && good === undefined && broken === undefined) {
    lines.push(h('div', { class: 'notice' }, status('busy', 'Reading the file\u2026')));
  }
  if (broken !== undefined) {
    const at = broken;
    lines.push(
      h(
        'div',
        { class: 'notice broken', role: 'alert' },
        h('div', { class: 'state err status-line' }, icon('problem'), h('span', {}, h('strong', {}, `The text cannot be read at line ${at.line}, column ${at.column}.`), ' ', exact(sentence(at.text)), good === undefined ? ' Nothing of the file can be shown until that is put right.' : ' Below is the file as it last read.')),
        button(`Go to Line ${at.line}`, { class: 'quiet small' }, () => post({ type: 'open', line: at.line })),
      ),
    );
  }
  return lines;
}

function findingsLine(answer: Pyproject): HTMLElement | undefined {
  const found = findings(answer);
  if (found.length === 0) {
    return undefined;
  }
  const worst = found.some((entry) => entry.state === 'missing') ? 'err' : 'warn';
  const line = h('div', { class: `state ${worst} status-line findings-line` }, icon(worst === 'err' ? 'cross' : 'problem'));
  const words = h('span', {}, `${plural(found.length, 'dependency needs', 'dependencies need')} a look: `);
  found.slice(0, 6).forEach((entry, index) => {
    words.append(...(index === 0 ? [] : [', ']), button(entry.name, { class: 'link mono' }, () => post({ type: 'open', line: entry.line })));
  });
  if (found.length > 6) {
    words.append(` and ${found.length - 6} more`);
  }
  words.append('.');
  line.append(words);
  return line;
}

function isEmpty(answer: Pyproject): boolean {
  const about = answer.about;
  return about.name === undefined && about.version === undefined && about.description === undefined && about.python === undefined && answer.groups.length === 0 && answer.tools.length === 0 && answer.commands.length === 0 && answer.build === undefined && answer.rest.length === 0 && answer.sources.length === 0;
}

function content(): Child[] {
  const top = h('div', { class: 'notices', 'aria-live': 'polite' }, ...notices());
  const file = h('p', { class: 'file eyebrow' }, state.file);
  if (good === undefined) {
    return [file, top];
  }
  if (isEmpty(good)) {
    return [file, top, h('p', { class: 'muted empty' }, 'Nothing is set in this file yet. As soon as it names a project, its dependencies or a tool, they are told here.')];
  }
  const { nav, sections } = parts(good);
  const bar = h(
    'nav',
    { class: 'parts-bar', 'aria-label': 'Parts of the file' },
    ...nav.map((entry) => button(entry.title, { class: 'ghost small' }, () => focusFirst(document.getElementById(entry.id)), h('span', {}, entry.title), entry.count === undefined ? undefined : h('span', { class: 'count' }, String(entry.count)))),
  );
  return [file, top, h('div', { class: `sheet${broken === undefined ? '' : ' is-old'}` }, head(good), bar, ...sections)];
}

/** The entries that lead to a line of the file itself, in the order they stand. */
function jumps(): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>('.jump')];
}

function markCursor(scroll: boolean): void {
  const entries = [...root.querySelectorAll<HTMLElement>('.jump[data-line]')];
  const at = cursor === undefined ? undefined : entryAt(entries.map((entry) => Number(entry.dataset['line'])), cursor);
  let first: HTMLElement | undefined;
  for (const entry of entries) {
    const isAt = at !== undefined && Number(entry.dataset['line']) === at;
    entry.classList.toggle('at-cursor', isAt);
    if (isAt) {
      entry.setAttribute('aria-current', 'location');
      first ??= entry;
    } else {
      entry.removeAttribute('aria-current');
    }
  }
  if (scroll && first !== undefined && at !== marked) {
    first.scrollIntoView({ block: 'nearest' });
  }
  marked = at;
}

/** One entry of every part can be reached with Tab; the arrows go on from there. */
function settleTabs(focused?: HTMLElement): void {
  for (const entry of jumps()) {
    entry.tabIndex = -1;
  }
  const containers = [root.querySelector<HTMLElement>('.head'), ...root.querySelectorAll<HTMLElement>('.part')];
  for (const container of containers) {
    const inside = container === null ? [] : [...container.querySelectorAll<HTMLElement>('.jump')];
    const stop = inside.find((entry) => entry === focused) ?? inside[0];
    if (stop !== undefined) {
      stop.tabIndex = 0;
    }
  }
}

function draw(): void {
  const active = document.activeElement instanceof HTMLElement && root.contains(document.activeElement) ? document.activeElement : undefined;
  const focusedAt = active?.classList.contains('jump') === true ? jumps().indexOf(active) : -1;
  set(root, ...content());
  const again = focusedAt < 0 ? undefined : jumps()[Math.min(focusedAt, jumps().length - 1)];
  settleTabs(again);
  again?.focus({ preventScroll: true });
  markCursor(false);
}

root.addEventListener('keydown', (event) => {
  const from = event.target instanceof HTMLElement && event.target.classList.contains('jump') ? event.target : undefined;
  if (from === undefined || event.altKey || event.ctrlKey || event.metaKey) {
    return;
  }
  const all = jumps();
  const at = all.indexOf(from);
  const to = event.key === 'ArrowDown' ? at + 1 : event.key === 'ArrowUp' ? at - 1 : event.key === 'Home' ? 0 : event.key === 'End' ? all.length - 1 : undefined;
  const next = to === undefined ? undefined : all[to];
  if (next === undefined) {
    return;
  }
  event.preventDefault();
  next.focus();
});

root.addEventListener('focusin', (event) => {
  if (event.target instanceof HTMLElement && event.target.classList.contains('jump')) {
    settleTabs(event.target);
  }
});

window.addEventListener('message', (event: MessageEvent<unknown>) => {
  const message = event.data as ToPyproject;
  if (!isRecord(message)) {
    return;
  }
  switch (message.type) {
    case 'state':
      if (message.state.file !== state.file) {
        // Another file: what was shown is not about it.
        clearTimeout(breaking);
        [good, broken, failure, reading, cursor, marked] = [undefined, undefined, undefined, false, undefined, undefined];
      }
      state = message.state;
      break;
    case 'reading':
      if (reading) {
        return;
      }
      reading = true;
      // Only the first reading is said: while typing the page stays as it is until the answer.
      if (good !== undefined || broken !== undefined) {
        return;
      }
      break;
    case 'answer': {
      reading = false;
      failure = undefined;
      const read = readAnswer(message.answer);
      if (read === undefined) {
        failure = { type: 'failure', reason: 'other', message: 'The program answered with something that cannot be shown.' };
      } else if (read.broken !== undefined) {
        if (good !== undefined && broken === undefined) {
          breakSoon(read.broken);
        } else {
          broken = read.broken;
        }
      } else {
        clearTimeout(breaking);
        broken = undefined;
        good = read;
      }
      break;
    }
    case 'failure':
      reading = false;
      failure = message;
      break;
    case 'cursor':
      cursor = message.line;
      markCursor(true);
      return;
    default:
      return;
  }
  // A press that began on an entry ends on it: what comes meanwhile waits.
  whenReleased(draw);
});

draw();
post({ type: 'ready' });
