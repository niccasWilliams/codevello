// What every part of the workbench shares: the way to the host, the signs for kinds and
// states, and what stands in place of something that could not be read.

import type { ActionRequest, Certainty, Finding, GitlabStatus, MapNode, Outcome, Overview, Place, RunState, SyncAnswer, Terraform } from '../../shared/workbench';
import type { Failure, Intent, WorkbenchPart } from '../../shared/workbenchMessages';
import { CERTAINTY_WORDS, RUN_WORDS } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, worded } from '../../webview/dom';
import { status } from '../../webview/parts';
import type { ChangeHost } from './change';
import { post } from './host';

export interface Shell extends ChangeHost {
  /** Shows a change in `slot`; `done` runs once it was made. Everything else looks again by itself. */
  /** `folder` is another repository the change is for; only a step of a plan names one. */
  change(request: ActionRequest, slot: HTMLElement, done?: (outcome: Outcome) => void, folder?: string): void;
  open(place: Place): void;
  gitlab(): GitlabStatus | undefined;
  overview(): Overview | undefined;
  go(part: WorkbenchPart, intent?: Intent): void;
  /**
   * The Terraform of this repository, or of another one whose folder the map names. Read once
   * and kept until something changes; several parts draw from it.
   */
  terraform(folder?: string): Promise<Terraform>;
  /** Where this repository lies on this machine. */
  path(): string | undefined;
  /**
   * How this checkout stands against its server. Asked once and shared by the head and the
   * parts; `again` asks anew whatever is known.
   */
  sync(again?: boolean): Promise<SyncAnswer>;
}

/**
 * What was drawn last. A look that brings the same facts leaves every element, the focus and an
 * open form as they are: a refresh can come at any time, and an element that is replaced while
 * the pointer is down on it gets no click.
 */
export class Drawn {
  private last: string | undefined;

  /** Whether these facts differ from the ones drawn last. They count as drawn from now on. */
  changed(...facts: readonly unknown[]): boolean {
    const now = JSON.stringify(facts.map((fact) => (fact === undefined ? null : fact)));
    if (now === this.last) {
      return false;
    }
    this.last = now;
    return true;
  }

  /** Something else stands there now: the next facts are drawn whatever they are. */
  forget(): void {
    this.last = undefined;
  }
}

/** One of the parts in the tab. It reads when it comes into sight, and again when told it is stale. */
export interface Part {
  readonly element: HTMLElement;
  /** Comes into sight. */
  show(): void;
  /** Goes out of sight: nothing is asked for until it is shown again. */
  hide(): void;
  /** What it shows may be old. */
  stale(): void;
  intent?(intent: Intent): void;
}

export const KIND_SIGN: Readonly<Record<MapNode['kind'] | 'group', IconName>> = {
  repository: 'repo',
  component: 'blocks',
  package: 'box',
  image: 'layers',
  registry: 'server',
  internet: 'globe',
  stack: 'cloud',
  module: 'blocks',
  group: 'folder',
};

/** The sign of what resources are for, by the name the program gives their service. */
export function serviceSign(service: string): IconName {
  const named = service.toLowerCase();
  const signs: readonly (readonly [RegExp, IconName])[] = [
    [/data|sql|cache|redis|cosmos/, 'database'],
    [/network|dns|gateway|firewall|traffic/, 'network'],
    [/storage|backup|archive/, 'archive'],
    [/container|kubernetes|registry/, 'box'],
    [/comput|machine|server|app|web|function/, 'server'],
    [/identit|access|role|user/, 'user'],
    [/secur|secret|vault|key|certificate/, 'key'],
    [/monitor|log|insight|alert|metric/, 'gauge'],
    [/messag|queue|event|bus|topic/, 'chat'],
  ];
  return signs.find(([words]) => words.test(named))?.[1] ?? 'blocks';
}

/** Whether the name of an environment sounds like the one customers use. */
export function soundsLikeProduction(name: string): boolean {
  return /(^|[^a-z])(prod|production|prd|live)([^a-z]|$)/i.test(name);
}

export const KIND_WORD: Readonly<Record<MapNode['kind'], string>> = {
  repository: 'Repository',
  component: 'Component',
  package: 'Package',
  image: 'Image',
  registry: 'Registry',
  internet: 'Internet',
  stack: 'Terraform stack',
  module: 'Terraform module',
};

const RUN_SIGN: Readonly<Record<RunState, IconName | 'spin'>> = {
  created: 'clock',
  waiting: 'clock',
  pending: 'clock',
  running: 'spin',
  success: 'check',
  failed: 'cross',
  canceled: 'noEntry',
  skipped: 'minus',
  manual: 'play',
};

/** How a run or a job stands: a sign and the word for it, never the colour alone. */
export function runState(state: RunState, words: string = RUN_WORDS[state]): HTMLElement {
  const sign = RUN_SIGN[state];
  return h('span', { class: `run-state ${state}` }, sign === 'spin' ? h('span', { class: 'spin' }) : icon(sign), h('span', {}, words));
}

/** How sure something is, said in a word next to its sign. */
export function certaintyMark(certainty: Certainty): HTMLElement {
  const sign: IconName = certainty === 'guessed' ? 'question' : certainty === 'stated' ? 'check' : 'file';
  return h('span', { class: `certainty ${certainty}` }, icon(sign), h('span', {}, CERTAINTY_WORDS[certainty]));
}

/** The sign of a state alone, for a row that says the word elsewhere. */
export function runSign(state: RunState | undefined): HTMLElement {
  const sign = state === undefined ? 'minus' : RUN_SIGN[state];
  return h('span', { class: `run-sign ${state ?? 'none'}`, 'aria-hidden': 'true' }, sign === 'spin' ? h('span', { class: 'spin' }) : icon(sign));
}

/** A place in a file as a link that opens it there. */
export function placeLink(shell: Shell, place: Place, label?: string): HTMLButtonElement {
  const name = place.path.split(/[\\/]/).pop() ?? place.path;
  const said = label ?? (place.line === undefined ? name : `${name}, line ${place.line}`);
  return button(said, { class: 'link place', title: `Open ${place.path}${place.line === undefined ? '' : ` at line ${place.line}`}` }, () => shell.open(place));
}

const SEVERITY: Readonly<Record<Finding['severity'], readonly [IconName, string, string]>> = {
  error: ['cross', 'err', 'Will fail'],
  warning: ['problem', 'warn', 'Worth a look'],
  note: ['info', 'info', 'Good to know'],
};

/** Something that needs attention: what it is, where, and the change that settles it. */
export function findingRow(shell: Shell, finding: Finding, slot: () => HTMLElement, alsoAt: readonly Place[] = []): HTMLElement {
  const [sign, tone, word] = SEVERITY[finding.severity];
  const fix = finding.fix;
  const first = finding.place;
  return h(
    'li',
    { class: `finding ${tone}` },
    icon(sign),
    h(
      'div',
      { class: 'finding-text' },
      h('span', { class: 'visually-hidden' }, `${word}: `),
      h('span', {}, ...worded(finding.text)),
      h(
        'span',
        { class: 'finding-ways' },
        first !== undefined && placeLink(shell, first),
        // The same thing in other places is said once, with every place to go to.
        ...alsoAt.map((place) => placeLink(shell, place, first !== undefined && place.path === first.path && place.line !== undefined ? `line ${String(place.line)}` : undefined)),
        fix !== undefined && button(fix.label, { class: 'link' }, () => shell.change(fix, slot())),
      ),
    ),
  );
}

export function findings(shell: Shell, all: readonly Finding[]): HTMLElement | false {
  if (all.length === 0) {
    return false;
  }
  const slot = h('div', { class: 'change-slot' });
  // What reads the same and offers no change of its own is one row with all of its places.
  const rows: { finding: Finding; alsoAt: Place[] }[] = [];
  for (const finding of all) {
    const same = finding.fix === undefined ? rows.find((row) => row.finding.fix === undefined && row.finding.severity === finding.severity && row.finding.text === finding.text) : undefined;
    if (same !== undefined && finding.place !== undefined) {
      same.alsoAt.push(finding.place);
    } else if (same === undefined) {
      rows.push({ finding, alsoAt: [] });
    }
  }
  return h('div', { class: 'findings' }, h('ul', {}, ...rows.map((row) => findingRow(shell, row.finding, () => slot, row.alsoAt))), slot);
}

/** A part that is being read. Said only once it takes long enough to be noticed. */
export function reading(what: string): HTMLElement {
  const line = status('busy', `Reading ${what}\u2026`);
  line.classList.add('late');
  return line;
}

/** Why a part could not be read, and the step that changes that. */
export function unread(shell: Shell, failure: Failure, again: () => void, what: string): HTMLElement {
  const way = (label: string, act: () => void, primary = true): HTMLElement => h('div', { class: 'form-actions' }, button(label, { class: primary ? 'primary' : 'secondary' }, act));
  switch (failure.reason) {
    case 'unsupported':
      return h('div', { class: 'notice' }, status('info', `The codevello program on this machine is older than this page and does not know ${what} yet.`), h('p', { class: 'muted' }, 'Everything else works as before. This part appears by itself once the program is updated.'));
    case 'signed_out':
      return h('div', { class: 'notice' }, status('info', `Sign in to ${shell.gitlab()?.host ?? 'GitLab'} to see ${what}.`), h('p', { class: 'muted' }, 'What is read from the files on this machine is shown without it.'), way('Sign In', () => shell.signIn()));
    case 'forbidden':
      return h(
        'div',
        { class: 'notice' },
        status('warn', ...worded(failure.message)),
        failure.scope !== undefined && h('p', { class: 'muted' }, 'A token with the scope ', h('code', {}, exact(failure.scope)), ' can do this.'),
        way('Use Another Token', () => shell.signIn()),
      );
    case 'offline':
      return h('div', { class: 'notice' }, status('warn', ...worded(failure.message)), h('p', { class: 'muted' }, 'What is read from the files on this machine is not affected.'), way('Try Again', again, false));
    case 'no_repository':
      return h(
        'div',
        { class: 'notice' },
        status('info', `This folder is not a Git repository, so there is nothing to read about ${what}.`),
        h('p', { class: 'muted' }, 'Run ', h('code', {}, 'git init'), ' in a terminal to make it one, or open a folder that is one.'),
        way('Open Folder', () => post({ type: 'command', name: 'openFolder' }), false),
      );
    case 'no_git':
      return h('div', { class: 'notice' }, status('info', ...worded(failure.message)), h('p', { class: 'muted' }, 'Branches need Git on this machine. Once it is installed and found, this part fills by itself.'), way('Try Again', again, false));
    case 'untrusted':
      return h('div', { class: 'notice' }, status('info', ...worded(failure.message)), h('p', { class: 'muted' }, 'In a folder that is not trusted, Codevello runs nothing, Git included.'), way('Manage Trust', () => post({ type: 'command', name: 'manageTrust' }), false));
    case 'no_remote':
      return h('div', { class: 'notice' }, status('info', `This repository has no remote on a server, so there is nothing to read about ${what} there.`), h('p', { class: 'muted' }, 'What the files on this machine say is shown without it.'));
    case 'not_found':
      return h('div', { class: 'notice' }, status('warn', ...worded(failure.message)), h('p', { class: 'muted' }, 'The token may belong to somebody who is not a member of this project.'), way('Use Another Token', () => shell.signIn(), false));
    case 'rate_limited':
      return h('div', { class: 'notice' }, status('info', ...worded(failure.message)), failure.retryAfter !== undefined && h('p', { class: 'muted' }, `The server takes requests again in about ${failure.retryAfter < 90 ? `${failure.retryAfter} seconds` : `${Math.ceil(failure.retryAfter / 60)} minutes`}.`), way('Try Again', again, false));
    case 'stopped':
      return h('div', { class: 'notice' }, status('busy', 'Waiting for the codevello program\u2026'));
    default:
      return h('div', { class: 'notice' }, status('err', ...worded(failure.message)), way('Try Again', again, false));
  }
}

/** A heading of a part, with a sentence that says what is on it and what can be done there. */
export function partHead(title: string, lead: string, ...actions: (Node | false | undefined)[]): HTMLElement {
  return h('header', { class: 'part-head' }, h('div', {}, h('h2', {}, title), h('p', { class: 'muted' }, lead)), h('div', { class: 'part-actions' }, ...actions));
}

/** A group within a part. */
export function block(title: string, ...children: (Node | string | false | undefined)[]): HTMLElement {
  return h('section', { class: 'block' }, h('h3', {}, title), ...children);
}

/** Nothing here, and that is fine: said so, with what would put something here. */
export function nothing(sign: IconName, text: string, ...more: (Node | false | undefined)[]): HTMLElement {
  return h('div', { class: 'nothing' }, icon(sign), h('div', {}, h('p', {}, text), ...more));
}

/** A small label next to a name. */
export function tag(text: string, sign?: IconName, extra = ''): HTMLElement {
  return h('span', { class: `tag ${extra}`.trim() }, sign !== undefined && icon(sign), text);
}
