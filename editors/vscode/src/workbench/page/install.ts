// Using something of the map in a repository: a component, a package, or a file of another
// repository. Chosen in the map, it says who uses it already, what it needs and whether jobs
// here reach it. Nothing is changed from this form: it ends in the look at what would happen,
// which shows every task for an agent word for word.

import type { ActionRequest, MapNode, ModuleAnswer, ModuleInput } from '../../shared/workbench';
import type { Failure } from '../../shared/workbenchMessages';
import { moduleAnswer } from '../../shared/workbenchRead';
import { plural } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set, worded } from '../../webview/dom';
import { openMenu, picker } from '../../webview/menu';
import { field, fold, input, status } from '../../webview/parts';
import { Asks, calledOff, failureOf } from './host';
import { Drawn, KIND_SIGN, placeLink, reading, type Shell, unread } from './shell';

/** The program takes this many repositories at once. */
const MAX_TARGETS = 20;

const KIND_WORDS: Readonly<Record<ModuleAnswer['kind'], string>> = { component: 'Component', include: 'File to include', package: 'Package', terraform: 'Terraform module' };

/** What names where a value comes from in Terraform, and is not a value itself: `var.region`. */
const REFERENCE = /^(var|local|module|data)\.[A-Za-z_][A-Za-z0-9_.\-[\]"]*$/;

const REACH: Readonly<Record<ModuleAnswer['reach']['state'], readonly [IconName, string, string]>> = {
  yes: ['check', 'ok', 'Jobs here reach it'],
  no: ['noEntry', 'err', 'Jobs here do not reach it'],
  unknown: ['question', 'warn', 'Not known whether jobs here reach it'],
};

/**
 * What can be used in a repository: what the program can say that about. A module of
 * Terraform only if it is another repository's, which its id then names.
 */
export function installable(node: MapNode, home: MapNode | undefined): boolean {
  if (node.kind === 'module') {
    const own = home === undefined ? undefined : home.id.replace(/^repository:/, '');
    return own === undefined || !(node.id === `module:${own}` || node.id.startsWith(`module:${own}//`));
  }
  return node.kind === 'component' || node.kind === 'package' || (node.kind === 'repository' && node.id !== home?.id);
}

export interface InstallHost {
  /** The form was put away. */
  closed(): void;
  /** The repositories on this machine that the map shows. */
  repositories(): readonly MapNode[];
  home(): MapNode | undefined;
}

/** A row to tick: a button that says whether it is chosen, for keys and a screen reader alike. */
function tick(label: string, on: boolean, change: (on: boolean) => void, ...more: (Node | string | false)[]): HTMLButtonElement {
  const row = button(label, { class: 'tick-row', role: 'checkbox', 'aria-checked': String(on) }, () => {
    const next = row.getAttribute('aria-checked') !== 'true';
    row.setAttribute('aria-checked', String(next));
    change(next);
  }, h('span', { class: 'tick-box' }, icon('check')), ...more);
  return row;
}

export class Install {
  readonly element = h('section', { class: 'install', 'aria-label': 'Use it in a repository' });
  private node: MapNode | undefined;
  private answer: ModuleAnswer | undefined;
  private failure: Failure | undefined;
  private version: string | undefined;
  private file: string | undefined;
  private readonly values = new Map<string, string>();
  /** Folders of the repositories chosen; `''` is this one. */
  private readonly targets = new Set<string>(['']);
  private readonly slot = h('div', { class: 'change-slot' });
  private readonly ways = h('div', { class: 'install-ways' });
  private readonly asks = new Asks();
  private seq = 0;
  private readonly drawn = new Drawn();

  constructor(
    private readonly shell: Shell,
    private readonly host: InstallHost,
  ) {
    this.element.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && !event.defaultPrevented && !(event.target instanceof HTMLInputElement && event.target.value !== '')) {
        event.preventDefault();
        this.close();
      }
    });
  }

  get isOpen(): boolean {
    return this.node !== undefined;
  }

  open(node: MapNode): void {
    this.node = node;
    this.answer = undefined;
    this.failure = undefined;
    this.version = undefined;
    this.file = undefined;
    this.values.clear();
    this.targets.clear();
    this.targets.add('');
    this.slot.replaceChildren();
    void this.load(true);
  }

  close(): void {
    this.seq += 1;
    this.asks.drop();
    this.node = undefined;
    this.answer = undefined;
    this.host.closed();
  }

  /** Something changed: what is told about it is read again, and what was typed stays. */
  stale(): void {
    if (this.isOpen) {
      void this.load(false);
    }
  }

  private async load(fresh: boolean): Promise<void> {
    const node = this.node;
    if (node === undefined) {
      return;
    }
    const seq = ++this.seq;
    this.asks.drop();
    // A refresh that takes the place of the first question brings the first answer.
    fresh ||= this.answer === undefined && this.failure === undefined;
    if (fresh || this.answer === undefined) {
      this.draw();
    }
    try {
      const answer = moduleAnswer(await this.asks.read('repo/module', { module: node.id, ...(this.file === undefined ? {} : { file: this.file }), ...(this.version === undefined ? {} : { version: this.version }) }));
      if (seq !== this.seq) {
        return;
      }
      if (answer === undefined) {
        this.failure = { reason: 'other', message: 'The program did not say what it takes to use this.' };
      } else {
        this.failure = undefined;
        this.answer = answer;
        if (fresh && answer.installed !== undefined) {
          // Here already: the question is then who else should have it.
          this.targets.delete('');
        }
      }
    } catch (error) {
      if (seq !== this.seq || calledOff(error)) {
        return;
      }
      this.failure = failureOf(error);
    }
    // Read again with the same answer: the form stays as it is, with what was typed and the focus.
    if (this.drawn.changed(node.id, this.version, this.file, this.answer, this.failure) || fresh) {
      this.draw();
    }
    if (fresh) {
      this.element.querySelector<HTMLElement>('.install-close')?.focus({ preventScroll: true });
    }
  }

  private crumbs(): HTMLElement {
    const node = this.node;
    return h(
      'nav',
      { class: 'inside-crumbs', 'aria-label': 'Where you are on the map' },
      h('ol', {}, h('li', {}, button('Back to the map', { class: 'link crumb' }, () => this.close(), icon('graph'), h('span', {}, 'Map'))), h('li', {}, h('span', { class: 'crumb' }, exact(node?.label ?? ''))), h('li', {}, h('span', { class: 'crumb here', 'aria-current': 'location' }, 'Use it in a repository'))),
      button('Close', { class: 'icon-btn install-close' }, () => this.close(), icon('cross')),
    );
  }

  private draw(): void {
    const node = this.node;
    if (node === undefined) {
      return;
    }
    const failure = this.failure;
    if (failure !== undefined) {
      const refused = failure.reason === 'invalid_value' || failure.reason === 'blocked' || failure.reason === 'refused';
      set(
        this.element,
        this.crumbs(),
        refused ? h('div', { class: 'notice' }, status('info', ...worded(failure.message.split('\n')[0] ?? '')), h('div', { class: 'form-actions' }, button('Back to the Map', { class: 'secondary' }, () => this.close()))) : unread(this.shell, failure, () => void this.load(true), 'what it takes to use this'),
      );
      return;
    }
    const answer = this.answer;
    if (answer === undefined) {
      set(this.element, this.crumbs(), reading(`what it takes to use ${node.label}`));
      return;
    }
    // The look at what would happen takes the place of the form, beside what is told about the
    // thing: one decision in sight at a time, as with the forms of a branch.
    set(this.element, this.crumbs(), this.head(answer, node), h('div', { class: 'install-body' }, this.about(answer), this.form(answer), this.slot));
    this.drawWays();
  }

  private head(answer: ModuleAnswer, node: MapNode): HTMLElement {
    const installed = answer.installed;
    return h(
      'header',
      { class: 'install-head' },
      icon(KIND_SIGN[node.kind]),
      h(
        'div',
        {},
        h('h3', {}, exact(answer.name)),
        h('p', { class: 'readout-facts' }, h('span', {}, KIND_WORDS[answer.kind]), answer.project !== undefined && answer.project !== answer.name && h('code', {}, exact(answer.project)), answer.folder !== undefined && h('span', { class: 'muted' }, 'its repository is on this machine')),
        answer.source !== undefined && h('p', { class: 'muted' }, 'A call names it ', h('code', {}, exact(answer.source)), '.'),
        answer.description !== undefined && h('p', {}, ...worded(answer.description)),
        installed !== undefined && h('p', { class: 'state ok' }, icon('check'), h('span', {}, installed.version === undefined ? 'Used in this repository already.' : `Used in this repository already, at ${installed.version}.`), placeLink(this.shell, installed.place)),
      ),
    );
  }

  /** What it is and how far it can be trusted to work here: reach, what is in the way, who uses it. */
  private about(answer: ModuleAnswer): HTMLElement {
    const [sign, tone, words] = REACH[answer.reach.state];
    const users = answer.users;
    // An input that needs a value is a field of the form beside this, marked as one that must
    // be given, and the line above the button names what is still open. Said here as well it
    // would read as an obstacle, and stay after the value was typed.
    const inWay = answer.missing.filter((one) => one.id !== 'input');
    return h(
      'div',
      { class: 'install-about' },
      h(
        'section',
        { 'aria-label': 'Whether jobs reach it' },
        h('p', { class: `state ${tone} install-reach` }, icon(sign), h('strong', {}, words)),
        answer.reach.reasons.length > 0 && h('ul', { class: 'reach-why' }, ...answer.reach.reasons.map((reason) => h('li', { class: reason.state }, icon(REACH[reason.state][0]), h('span', {}, ...worded(reason.text))))),
      ),
      inWay.length > 0 &&
        h(
          'section',
          { class: 'install-missing', 'aria-label': 'What stands in the way' },
          h('h4', {}, `${plural(inWay.length, 'thing stands', 'things stand')} in the way`),
          h('ul', {}, ...inWay.map((one) => h('li', {}, icon('problem'), h('span', {}, ...worded(one.text)), one.place !== undefined && placeLink(this.shell, one.place)))),
        ),
      h(
        'section',
        { 'aria-label': 'Who uses it' },
        h('h4', {}, users.length === 0 ? 'No repository on this machine uses it yet' : `Used by ${plural(users.length, 'repository', 'repositories')} on this machine`),
        users.length > 0 &&
          h(
            'ul',
            { class: 'install-users' },
            ...users.slice(0, 12).map((user) => {
              const given = Object.entries(user.inputs);
              return h(
                'li',
                {},
                h('div', { class: 'user-line' }, icon('repo'), h('span', { class: 'user-name' }, exact(user.project)), user.version !== undefined && h('code', {}, exact(user.version)), user.version !== undefined && user.version === answer.newest && h('span', { class: 'muted' }, 'newest'), placeLink(this.shell, user.place)),
                given.length > 0 && h('div', { class: 'user-inputs muted' }, answer.kind === 'terraform' && h('span', {}, 'takes from'), ...given.slice(0, 8).map(([name, value]) => h('code', {}, exact(answer.kind === 'terraform' ? `${name} = ${value}` : `${name}: ${value}`)))),
              );
            }),
          ),
        users.length > 12 && h('p', { class: 'muted' }, `and ${users.length - 12} more`),
      ),
    );
  }

  private choose(anchor: HTMLElement, label: string, entries: readonly { value: string; meta?: string }[], current: string | undefined, pick: (value: string) => void): void {
    openMenu({
      label,
      anchor,
      groups: [{ name: '', entries: entries.map((entry) => ({ value: entry.value, name: entry.value, ...(entry.meta === undefined ? {} : { meta: entry.meta }) })) }],
      ...(current === undefined ? {} : { current }),
      onPick: pick,
    });
  }

  private inputField(one: ModuleInput): HTMLElement {
    const value = this.values.get(one.name) ?? '';
    const give = (next: string): void => {
      if (next === '') {
        this.values.delete(one.name);
      } else {
        this.values.set(one.name, next);
      }
      this.drawWays();
    };
    const help: (Node | string | false)[] = [
      one.description !== undefined && h('span', {}, ...worded(one.description), ' '),
      h('span', {}, one.required ? 'Must be given. ' : one.default !== undefined ? 'Left empty, it is ' : 'Can be left empty. ', !one.required && one.default !== undefined && h('code', {}, exact(one.default)), !one.required && one.default !== undefined && '. '),
    ];
    const label = `${one.name}${one.required ? ' *' : ''}`;
    if (one.sensitive === true) {
      // A secret is named by where it comes from. What does not look like a name is not kept
      // for a moment: it could be the secret itself, and would end up in the task of an agent.
      const control = input(value, { placeholder: 'var.name', 'data-input': one.name, ...(one.required ? { 'aria-required': 'true' } : {}) });
      const said = h('span', { class: 'state err', hidden: true }, icon('lock'), h('span', {}, 'Not taken: this is not the name of a variable. A secret is never written here.'));
      control.addEventListener('input', () => {
        const typed = control.value.trim();
        const fits = typed === '' || REFERENCE.test(typed);
        control.setAttribute('aria-invalid', String(!fits));
        said.hidden = fits;
        give(fits ? typed : '');
      });
      return field(label, control, [one.description !== undefined && h('span', {}, ...worded(one.description), ' '), h('span', {}, icon('lock'), ' A secret: name the variable it comes from, such as ', h('code', {}, 'var.db_password'), '. Its value is never written or shown.')], { note: h('p', { class: 'field-help' }, said) });
    }
    if (one.options.length > 0) {
      const control: HTMLButtonElement = picker(one.name, value === '' ? (one.required ? 'Choose\u2026' : (one.default ?? 'Not given')) : value, false, (anchor) =>
        this.choose(anchor, one.name, [...(one.required ? [] : [{ value: '', meta: 'not given' }]), ...one.options.map((option) => ({ value: option, ...(option === one.usual ? { meta: 'most give this' } : option === one.default ? { meta: 'default' } : {}) }))].filter((entry) => entry.value !== '' || !one.required), value, (picked) => {
          give(picked);
          this.draw();
        }),
        'field-like',
      );
      control.dataset['input'] = one.name;
      return field(label, control, help);
    }
    const control = input(value, { placeholder: one.default ?? one.usual ?? '', 'data-input': one.name, ...(one.required ? { 'aria-required': 'true' } : {}) });
    control.addEventListener('input', () => give(control.value.trim()));
    const usual = one.usual;
    const fill =
      usual !== undefined && usual !== one.default
        ? button(`Use ${usual}, as most do`, { class: 'link small' }, () => {
            control.value = usual;
            give(usual);
          }, 'Most give it ', h('code', {}, exact(usual)))
        : undefined;
    return field(label, control, help, fill === undefined ? {} : { note: h('p', { class: 'field-help' }, fill) });
  }

  private form(answer: ModuleAnswer): HTMLElement {
    const home = this.host.home();
    const others = this.host.repositories().filter((node) => node.id !== home?.id && node.folder !== undefined && node.folder !== answer.folder);
    const usedBy = new Map(answer.users.map((user) => [user.folder, user]));
    const version = this.version ?? answer.version;
    const versions = answer.available;
    const versionPicker =
      versions.length > 0 || version !== undefined
        ? field(
            'Version',
            picker('Version', version ?? 'Not known', false, (anchor) => this.choose(anchor, 'Version', versions.map((one) => ({ value: one, ...(one === answer.newest ? { meta: 'newest' } : {}) })), version, (picked) => {
              this.version = picked;
              void this.load(false);
            }), 'field-like'),
            [version !== undefined && version === answer.newest ? 'The newest. ' : answer.newest !== undefined ? h('span', {}, 'The newest is ', h('code', {}, exact(answer.newest)), '. ') : false, answer.versionCertainty === 'guessed' && 'Known only from what others use: its repository is not here to ask.'],
          )
        : false;
    const filePicker =
      answer.kind === 'include' && (answer.files.length > 0 || answer.file !== undefined)
        ? field(
            'File',
            picker('File', this.file ?? answer.file ?? 'Choose\u2026', false, (anchor) => this.choose(anchor, 'File to include', answer.files.map((one, index) => ({ value: one, ...(index === 0 ? { meta: 'most used' } : {}) })), this.file ?? answer.file, (picked) => {
              this.file = picked;
              void this.load(false);
            }), 'field-like'),
            'The file of that repository whose jobs are taken over.',
          )
        : false;
    const count = h('span', { class: 'muted' });
    const drawCount = (): void => {
      count.textContent = `${this.targets.size} of at most ${MAX_TARGETS}`;
    };
    drawCount();
    const target = (key: string, name: string, facts: string): HTMLElement =>
      h(
        'li',
        {},
        tick(`${name}${facts === '' ? '' : `, ${facts}`}`, this.targets.has(key), (on) => {
          if (on && this.targets.size >= MAX_TARGETS) {
            // More than the program takes at once: the tick does not stay.
            this.draw();
            return;
          }
          if (on) {
            this.targets.add(key);
          } else {
            this.targets.delete(key);
          }
          drawCount();
          this.drawWays();
        }, icon('repo'), h('span', { class: 'tick-name' }, exact(name)), facts !== '' && h('span', { class: 'muted tick-facts' }, facts)),
      );
    return h(
      'div',
      { class: 'install-form' },
      (versionPicker !== false || filePicker !== false) && h('div', { class: 'install-pick' }, filePicker, versionPicker),
      h(
        'section',
        { 'aria-label': 'What it needs' },
        h('h4', {}, answer.inputs.length === 0 ? 'It needs nothing to be given' : `It takes ${plural(answer.inputs.length, 'input')}`, answer.inputs.some((one) => one.required) && h('span', { class: 'muted' }, '* must be given')),
        !answer.inputsComplete && status('warn', 'Its file could not be read in this version, so it may take more than this.'),
        ...answer.inputs.filter((one) => one.required).map((one) => this.inputField(one)),
        answer.inputs.some((one) => !one.required) && fold(`${plural(answer.inputs.filter((one) => !one.required).length, 'more input')}, each with a default`, ...answer.inputs.filter((one) => !one.required).map((one) => this.inputField(one))),
      ),
      h(
        'section',
        { 'aria-label': 'Where to use it' },
        h('h4', {}, 'Where', count),
        h(
          'ul',
          { class: 'tick-list' },
          target('', home?.label ?? 'This repository', answer.installed === undefined ? 'this repository' : `this repository \u00b7 has it${answer.installed.version === undefined ? '' : ` at ${answer.installed.version}`}`),
          ...others.map((node) => {
            const user = usedBy.get(node.folder ?? '');
            return target(node.folder ?? '', node.label, user === undefined ? '' : `has it${user.version === undefined ? '' : ` at ${user.version}`}`);
          }),
        ),
        others.length === 0 && h('p', { class: 'muted' }, 'Other repositories can be chosen once the map shows the whole folder.'),
      ),
      this.ways,
    );
  }

  /** What is asked of the program, from what is chosen. */
  private request(answer: ModuleAnswer): { readonly request: ActionRequest; readonly direct: boolean } {
    const module = this.node?.id ?? answer.id;
    const file = this.file ?? answer.file;
    const version = this.version ?? answer.version;
    const base = { module, ...(file === undefined ? {} : { file }), ...(version === undefined ? {} : { version }) };
    const onlyHere = this.targets.size === 1 && this.targets.has('');
    if (answer.direct && onlyHere && this.values.size === 0) {
      return { request: { kind: 'repo.addInclude', ...base }, direct: true };
    }
    const targets = [...this.targets].filter((folder) => folder !== '');
    const home = this.shell.path() ?? this.host.home()?.folder;
    // This repository is the one the program stands in; it is named only beside others.
    const folders = targets.length === 0 ? undefined : [...(this.targets.has('') && home !== undefined ? [home] : []), ...targets];
    return { request: { kind: 'repo.install', ...base, ...(this.values.size === 0 ? {} : { inputs: Object.fromEntries(this.values) }), ...(folders === undefined ? {} : { targets: folders }) }, direct: false };
  }

  /** How it would be done, and the one button that looks at it. */
  private drawWays(): void {
    const answer = this.answer;
    if (answer === undefined) {
      return;
    }
    const missing = answer.inputs.filter((one) => one.required && one.default === undefined && (this.values.get(one.name) ?? '') === '').map((one) => one.name);
    const none = this.targets.size === 0;
    const needsFile = answer.kind === 'include' && (this.file ?? answer.file) === undefined;
    const { request, direct } = this.request(answer);
    const whyNot = none ? 'Choose at least one repository.' : needsFile ? 'Choose the file to include.' : missing.length > 0 ? `Still to give: ${missing.join(', ')}.` : '';
    const go = button('Look at What Would Happen', { class: 'primary', disabled: whyNot !== '', 'aria-describedby': 'install-how' }, () => this.shell.change(request, this.slot));
    const blocked = answer.reach.state === 'no';
    // Why one entry is not enough. An input that had to be given is a field above, filled in by
    // now: named here once more it would read as still open.
    const why = answer.direct || answer.missing.some((one) => one.id === 'input' && one.text === answer.whyNot) ? '' : (answer.whyNot ?? '');
    set(
      this.ways,
      h(
        'p',
        { class: 'install-how', id: 'install-how' },
        whyNot !== ''
          ? h('span', { class: 'state warn' }, icon('info'), h('span', {}, whyNot))
          : direct
            ? h('span', {}, icon('file'), ' One entry is added to the pipeline file of this repository. Nothing else changes.')
            : h(
                'span',
                {},
                icon('chat'),
                ` An agent does it, in ${this.targets.size === 1 ? 'a chat' : `${this.targets.size} chats, one for each repository`}. You read every word it is told first. `,
                answer.kind === 'terraform' ? 'It writes the call and never applies: only the plan of the pipeline shows what it would build. ' : '',
                ...worded(why),
              ),
      ),
      blocked && whyNot === '' && h('p', { class: 'state err' }, icon('noEntry'), h('span', {}, 'Jobs here do not reach it, so a pipeline that uses it will fail until that changes.')),
      h('div', { class: 'form-actions' }, go, button('Cancel', { class: 'quiet' }, () => this.close())),
    );
  }
}
