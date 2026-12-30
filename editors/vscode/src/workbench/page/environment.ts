// The environment: where the jobs of this repository run. First one sentence about the state
// and what needs attention, then a picture of what is within reach and what lies behind the
// border, drawn with the signs and colours of the map. Below it what jobs need from outside,
// and folded away the few rules all of this follows from: they hold for this repository or
// for a whole folder of them, and every value says where it comes from.
//
// Nothing is drawn that the program did not say. What is a conclusion is called a guess, and
// of a variable there is only ever its name.

import type { Around, AroundPlace, Environment, EnvironmentRules, Origin } from '../../shared/workbench';
import type { Intent } from '../../shared/workbenchMessages';
import { environment as readEnvironment } from '../../shared/workbenchRead';
import { environmentSaid, INTERNET_WORDS, listed, rulesSaid, sides, unsaid, variablesBy } from '../../shared/tabWords';
import { ORIGIN_WORDS, plural } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set, worded } from '../../webview/dom';
import { field, input, segmented } from '../../webview/parts';
import { Asks, calledOff, failureOf } from './host';
import { Drawn, type Part, placeLink, reading, type Shell, tag, unread } from './shell';
import { folded, group, guess, tabHead } from './tabs';

const ABOUT = 'Where the jobs of this repository run: what they can reach, and what they need from outside.';

/** The signs of the map: a registry is a server, packages are a box, the web a globe. */
const PLACE_SIGN: Readonly<Record<AroundPlace['kind'], IconName>> = { registry: 'server', index: 'box', web: 'globe' };
const PLACE_WORD: Readonly<Record<AroundPlace['kind'], string>> = {
  registry: 'a registry: where images are kept',
  index: 'a package index: packages come from here',
  web: 'the server fetches a pipeline file from here',
};
const REACH_WORD: Readonly<Record<AroundPlace['reach'], string>> = { yes: 'Within reach', no: 'Out of reach', unknown: 'Nobody said' };

const ORIGIN_SIGN: Readonly<Record<Origin, IconName>> = { private: 'user', shared: 'repo', guessed: 'question' };

/** The hosts in a line of text: one per comma, space or line; an address is cut to its host. */
export function hosts(typed: string): string[] {
  const all = typed
    .split(/[\s,;]+/)
    .map((entry) => entry.trim().replace(/^[a-z]+:\/\//i, '').replace(/\/.*$/, '').toLowerCase())
    .filter((entry) => entry !== '');
  return [...new Set(all)];
}

/** The folders around a path, nearest first, as far as it is sensible to keep a rule for. */
export function foldersAround(path: string, most = 2): string[] {
  const separator = path.includes('\\') && !path.includes('/') ? '\\' : '/';
  const parts = path.split(separator);
  const around: string[] = [];
  // Never the root and never the folder just below it: a rule there would hold for everything.
  while (parts.length > 3 && around.length < most) {
    parts.pop();
    around.push(parts.join(separator));
  }
  return around;
}

const baseName = (path: string): string => path.split(/[\\/]/).filter((part) => part !== '').pop() ?? path;

/** How many of the jobs only a runner with a tag takes, in a few words. */
function tagged(around: Around): string {
  if (around.jobs === 0) {
    return 'no pipeline file';
  }
  if (around.runners.length === 0) {
    return 'run on any runner';
  }
  const some = around.untagged === 0 ? 'all' : String(Math.max(1, around.jobs - around.untagged));
  return `${some} only on a runner tagged ${listed(around.runners.map((asked) => asked.tag))}`;
}

export class EnvironmentPart implements Part {
  readonly element = h('div', { class: 'part environment-part' });
  private data: Environment | undefined;
  /** The folder the answers are kept for; `undefined` is this repository. */
  private target: string | undefined;
  private draft: { internet: 'yes' | 'no' | 'proxy' | undefined; registries: string; reachable: string; name: string; notes: string } | undefined;
  /** Somebody began to answer: what is typed is not replaced by something that changed elsewhere. */
  private touched = false;
  /** Whether the rules are unfolded. Until somebody says, they are where nothing was said yet. */
  private rulesOpen: boolean | undefined;
  private old = true;
  private visible = false;
  private seq = 0;
  private readonly drawn = new Drawn();
  private readonly slot = h('div', { class: 'change-slot' });

  private readonly asks = new Asks();

  constructor(
    private readonly shell: Shell,
    private readonly path: () => string | undefined,
  ) {}

  show(): void {
    this.visible = true;
    if (this.data === undefined || this.old) {
      void this.load();
    }
  }

  hide(): void {
    this.visible = false;
    this.leave();
  }

  /** Nobody looks any more: what is still asked is called off, and asked again when shown. */
  private leave(): void {
    if (this.asks.size > 0) {
      this.seq += 1;
      this.old = true;
      this.asks.drop();
    }
  }

  stale(): void {
    this.old = true;
    // Answers that are being typed are not thrown away by something that changed elsewhere.
    if (this.visible && !this.touched) {
      void this.load();
    }
  }

  intent(intent: Intent): void {
    if (intent.kind === 'change') {
      this.shell.change(intent.request, this.slot);
    }
  }

  private head(): HTMLElement {
    return tabHead('Environment', ABOUT, undefined);
  }

  private async load(): Promise<void> {
    const seq = ++this.seq;
    this.old = false;
    if (this.data === undefined) {
      set(this.element, this.head(), reading('the environment'));
    }
    try {
      const data = readEnvironment(await this.asks.read('repo/environment'));
      if (seq !== this.seq) {
        return;
      }
      // The same facts again: every question and button stays the one it was.
      if (this.drawn.changed(data)) {
        this.data = data;
        this.draft = undefined;
        this.touched = false;
        this.draw();
      }
    } catch (error) {
      if (calledOff(error)) {
        // Called off, by leaving or by the editor: nothing is said, and it is asked again when shown.
        this.old = true;
      } else if (seq === this.seq) {
        this.data = undefined;
        this.drawn.forget();
        set(this.element, this.head(), unread(this.shell, failureOf(error), () => void this.load(), 'the environment'));
      }
    }
  }

  /** What the questions start with for the folder chosen: its own answers, else what holds or was recognised. */
  private start(data: Environment): NonNullable<EnvironmentPart['draft']> {
    const own = this.target === undefined ? undefined : data.layers.find((layer) => layer.folder === this.target)?.rules;
    const from = (key: 'registries' | 'reachable'): string => (own?.[key] ?? data.rules[key] ?? data.suggested[key] ?? []).join(', ');
    const internet = own?.internet ?? data.rules.internet ?? data.suggested.internet;
    return { internet, registries: from('registries'), reachable: from('reachable'), name: own?.name ?? data.rules.name ?? '', notes: own?.notes ?? data.rules.notes ?? '' };
  }

  /** Where the value shown for a question comes from, said beside it. */
  private origin(data: Environment, key: keyof EnvironmentRules): HTMLElement | false {
    const origin: Origin | undefined = data.origins[key] ?? (data.rules[key] === undefined && data.suggested[key] !== undefined ? 'guessed' : undefined);
    if (origin === undefined) {
      return false;
    }
    const layer = [...data.layers].reverse().find((entry) => entry.rules[key] !== undefined);
    const where = origin === 'guessed' ? 'Recognised in the files, not confirmed' : layer === undefined || layer.folder === this.path() ? ORIGIN_WORDS[origin] : `${ORIGIN_WORDS[origin]}, for everything in ${baseName(layer.folder)}`;
    return h('span', { class: `certainty ${origin === 'guessed' ? 'guessed' : 'stated'} origin` }, icon(ORIGIN_SIGN[origin]), h('span', {}, where));
  }

  private rules(): EnvironmentRules {
    const draft = this.draft;
    if (draft === undefined) {
      return {};
    }
    const [registries, reachable] = [hosts(draft.registries), hosts(draft.reachable)];
    return {
      ...(draft.name.trim() === '' ? {} : { name: draft.name.trim() }),
      ...(draft.internet === undefined ? {} : { internet: draft.internet }),
      ...(registries.length === 0 ? {} : { registries }),
      ...(reachable.length === 0 || draft.internet === 'yes' ? {} : { reachable }),
      ...(draft.notes.trim() === '' ? {} : { notes: draft.notes.trim() }),
    };
  }

  /** The files give a hint about what jobs reach, and nobody confirmed or replaced it yet. */
  private hinted(data: Environment): boolean {
    return unsaid(data.rules) && (data.suggested.internet !== undefined || data.suggested.registries !== undefined || data.suggested.reachable !== undefined);
  }

  /**
   * The one main thing to do. A job that fails and a change that settles it come first; then
   * confirming what the files show; else saving the answers.
   */
  private mainIs(data: Environment): 'fix' | 'confirm' | 'save' {
    if ((data.around?.findings ?? []).some((finding) => finding.fix !== undefined)) {
      return 'fix';
    }
    return this.hinted(data) ? 'confirm' : 'save';
  }

  /**
   * Shows what would be saved: the answers as they stand, or `rules` for this repository.
   * Nothing is saved before that is confirmed.
   */
  private offer(rules?: EnvironmentRules): void {
    const folder = rules === undefined ? (this.target ?? this.path()) : this.path();
    if (folder !== undefined) {
      this.shell.change({ kind: 'repo.saveEnvironment', folder, rules: rules ?? this.rules() }, this.slot, () => {
        this.draft = undefined;
        this.touched = false;
        void this.load();
      });
    }
  }

  /** What the files show, in a few words, beside the button that confirms it. */
  private hint(data: Environment): string {
    const { internet, registries, reachable } = data.suggested;
    return [internet === undefined ? '' : `jobs run ${INTERNET_WORDS[internet].short}`, registries === undefined ? '' : `images come from ${listed(registries)}`, reachable === undefined ? '' : `jobs reach ${listed(reachable)}`].filter((part) => part !== '').join(', ');
  }

  // ----- the picture -----

  /** One place the files name, as a box of its kind, with what is taken from there. */
  private place(place: AroundPlace): HTMLElement {
    const blocked = place.takes.filter((taken) => taken.blocked);
    const taken = place.takes.length + place.more;
    const said = place.kind === 'registry' && taken > 0 ? `${plural(taken, 'image')} taken from here` : PLACE_WORD[place.kind];
    return h(
      'li',
      { class: `reach-place place-${place.kind} is-${place.reach}`, title: place.why },
      icon(PLACE_SIGN[place.kind]),
      h(
        'div',
        { class: 'reach-words' },
        h('span', { class: 'reach-name' }, h('span', { class: 'visually-hidden' }, `${REACH_WORD[place.reach]}: `), exact(place.name)),
        h('span', { class: 'reach-sub' }, said),
        ...blocked.slice(0, 3).map((image) => h('span', { class: 'reach-taken blocked' }, icon('noEntry'), h('code', {}, exact(image.name)), image.place !== undefined && placeLink(this.shell, image.place, 'where'))),
        blocked.length > 3 && h('span', { class: 'reach-sub' }, `and ${blocked.length - 3} more out of reach`),
      ),
    );
  }

  private places(all: readonly AroundPlace[], none: string): HTMLElement {
    return all.length === 0 ? h('p', { class: 'muted reach-none' }, none) : h('ul', { class: 'reach-places' }, ...all.map((place) => this.place(place)));
  }

  /** What is inside and what lies behind the border: the same border, signs and colours as on the map. */
  private picture(data: Environment): HTMLElement {
    const { rules, around } = data;
    const { inside, outside, unknown } = sides(around);
    const internet = rules.internet;
    const closed = internet === 'no' || internet === 'proxy';
    const runs =
      around !== undefined &&
      h(
        'div',
        { class: 'reach-jobs' },
        icon('stages'),
        h('div', { class: 'reach-words' }, h('span', { class: 'reach-name' }, around.jobs === 0 ? 'No jobs' : plural(around.jobs, 'job')), h('span', { class: 'reach-sub' }, tagged(around))),
      );
    const targets = around?.targets ?? [];
    const delivers =
      targets.length > 0 &&
      h(
        'div',
        { class: 'reach-targets' },
        h('span', { class: 'eyebrow' }, icon('toEnd'), 'Jobs deliver to'),
        h(
          'ul',
          {},
          ...targets.slice(0, 8).map((target) => {
            const how = [target.jobs.length > 0 ? `by ${listed(target.jobs, target.more, 1)}` : '', target.stacks.length > 0 ? `Terraform in ${listed(target.stacks, 0, 1)}` : ''].filter((part) => part !== '').join(' \u00b7 ');
            return h('li', { class: `reach-target${target.certainty === 'guessed' ? ' guessed' : ''}` }, h('strong', {}, exact(target.name)), how !== '' && h('span', { class: 'reach-sub' }, exact(how)), target.certainty === 'guessed' && guess('A guess', 'Only a name says so: no job names it as the environment it delivers to.'));
          }),
          targets.length > 8 && h('li', { class: 'reach-sub' }, `and ${targets.length - 8} more`),
        ),
        h('span', { class: 'reach-sub' }, 'An environment is a place a job delivers to. Whether jobs get there is not read here.'),
      );
    const border = h(
      'div',
      { class: `reach-border ${internet ?? 'unsaid'}`, role: 'img', 'aria-label': internet === undefined ? 'Nobody said whether jobs reach the internet' : INTERNET_WORDS[internet].border },
      h('span', { class: 'reach-line' }),
      h('span', { class: 'reach-border-word' }, icon(internet === 'yes' ? 'check' : internet === undefined ? 'question' : 'noEntry'), internet === 'yes' ? 'open' : internet === 'no' ? 'no internet' : internet === 'proxy' ? 'proxy only' : 'not said'),
    );
    const within = h(
      'section',
      { class: 'reach-zone reach-inside', 'aria-labelledby': 'reach-inside-name' },
      h('h3', { id: 'reach-inside-name' }, h('span', { class: 'eyebrow' }, 'Within reach'), h('span', { class: 'reach-zone-name' }, exact(rules.name ?? 'Where the jobs run'))),
      h('div', { class: 'reach-row' }, runs, this.places(inside, around === undefined || around.places.length === 0 ? '' : 'Nothing the files name is known to be within reach.')),
    );
    const beyond = h(
      'section',
      { class: `reach-zone reach-outside${closed ? ' hatched' : ''}`, 'aria-labelledby': 'reach-outside-name' },
      h('h3', { id: 'reach-outside-name' }, h('span', { class: 'eyebrow' }, closed ? 'Behind the border' : 'Outside'), h('span', { class: 'reach-zone-name' }, internet === 'yes' ? 'The internet, open to jobs' : internet === 'no' ? 'The internet' : internet === 'proxy' ? 'What the proxy does not let through' : 'The internet')),
      this.places(outside, closed ? 'Nothing the files name lies here.' : internet === 'yes' ? 'Jobs get everywhere.' : 'Nobody said whether jobs get here.'),
    );
    const open =
      unknown.length > 0 &&
      h(
        'section',
        { class: 'reach-zone reach-unknown', 'aria-labelledby': 'reach-unknown-name' },
        h('h3', { id: 'reach-unknown-name' }, h('span', { class: 'eyebrow' }, icon('question'), 'Nobody said'), h('span', { class: 'muted' }, 'The files name these, and no rule says whether jobs get there.')),
        this.places(unknown, ''),
      );
    return h('div', { class: 'reach', role: 'group', 'aria-label': 'What jobs reach, and what lies behind the border' }, within, border, beyond, delivers, open);
  }

  // ----- what jobs need from outside -----

  private runners(around: Around): HTMLElement {
    const rows = around.runners.map((asked) => h('li', {}, h('code', {}, exact(asked.tag)), h('span', { class: 'muted' }, `${plural(asked.jobs.length + asked.more, 'job')}: ${listed(asked.jobs, asked.more)}`)));
    return h(
      'div',
      { class: 'need' },
      h('h4', {}, icon('terminal'), 'Runners'),
      h('p', { class: 'muted' }, 'A runner is the machine that runs a job. A job with a tag only takes a runner that has it.'),
      around.runners.length > 0 && h('ul', { class: 'need-rows' }, ...rows),
      h('p', {}, around.runners.length === 0 ? 'No job asks for a tag: any runner takes them.' : around.untagged > 0 ? `${plural(around.untagged, 'job')} ${around.untagged === 1 ? 'asks' : 'ask'} for no tag.` : ''),
      around.runners.length > 0 && h('p', { class: 'muted' }, 'Which runners there are is not read here.'),
    );
  }

  private variables(around: Around): HTMLElement {
    const { nowhere, given } = variablesBy(around);
    const row = (variable: Around['variables'][number]): HTMLElement =>
      h('li', {}, h('code', {}, exact(variable.name)), h('span', { class: 'muted' }, `used by ${listed(variable.jobs, variable.more, 2)}`), variable.place !== undefined && placeLink(this.shell, variable.place, 'where it is set'));
    return h(
      'div',
      { class: 'need' },
      h('h4', {}, icon('key'), 'Variables'),
      h('p', { class: 'muted' }, 'A variable is a named value a job is given, such as an address or a password. Only names are read, never a value.'),
      nowhere.length > 0 && h('p', {}, h('strong', {}, `${nowhere.length} ${nowhere.length === 1 ? 'is' : 'are'} set in no file.`), ' ', guess()),
      nowhere.length > 0 && h('ul', { class: 'need-rows' }, ...nowhere.map(row)),
      nowhere.length > 0 && h('p', { class: 'muted' }, 'So they have to come from outside: the settings of the project or group on the server, or the image. Whether they are set there is not read here.'),
      nowhere.length === 0 && h('p', {}, given.length === 0 ? 'No job uses one that has to come from outside.' : 'Every variable the jobs use is set in a file.'),
      given.length > 0 && h('details', { class: 'fold-part' }, h('summary', {}, icon('chevron'), h('span', {}, `${given.length} set in the pipeline files`)), h('div', { class: 'fold-body' }, h('ul', { class: 'need-rows' }, ...given.map(row)))),
    );
  }

  // ----- the rules -----

  private form(data: Environment): HTMLElement {
    const path = this.path();
    this.draft ??= this.start(data);
    const draft = this.draft;
    const around = path === undefined ? [] : foldersAround(path);
    const known = data.layers.map((layer) => layer.folder).filter((folder) => folder !== path && !around.includes(folder));
    const places = [{ value: '', name: 'This repository' }, ...[...around, ...known].map((folder) => ({ value: folder, name: `Everything in ${baseName(folder)}`, description: folder }))];
    // One main thing to do on the page: where something stands above that is it, this is one way among others.
    const save = button('Look at What Would Be Saved', { class: this.mainIs(data) === 'save' ? 'primary' : 'secondary' }, () => this.offer());
    const typed = (key: 'registries' | 'reachable' | 'name' | 'notes', control: HTMLInputElement | HTMLTextAreaElement): typeof control => {
      control.addEventListener('input', () => {
        draft[key] = control.value;
        this.touched = true;
      });
      return control;
    };
    const notes = h('textarea', { class: 'env-notes', rows: '2', spellcheck: 'true' });
    notes.value = draft.notes;
    const reachable = field('Which other hosts do jobs reach?', typed('reachable', input(draft.reachable, { placeholder: 'packages.example.com' })), 'A host is the name of a server. Name those inside your network that jobs get packages from. Separate several with commas.', { note: this.origin(data, 'reachable') || h('span', {}) });
    reachable.hidden = draft.internet === 'yes';
    return h(
      'div',
      { class: 'block env-form' },
      places.length > 1 &&
        field(
          'These answers are for',
          segmented('Where the answers hold', places, this.target ?? '', (value) => {
            this.target = value === '' ? undefined : value;
            this.draft = undefined;
            this.draw();
          }),
          'A folder passes its answers on to every repository in it. A repository can still say something else.',
        ),
      field(
        'Do jobs reach the internet?',
        segmented(
          'Internet',
          [
            { value: 'yes', name: 'Yes', description: 'Images and packages come from anywhere' },
            { value: 'proxy', name: 'Through a proxy', description: 'Only what the proxy lets through' },
            { value: 'no', name: 'No', description: 'Only what is inside your network' },
          ],
          draft.internet ?? '',
          (value) => {
            draft.internet = value === 'yes' || value === 'no' || value === 'proxy' ? value : undefined;
            this.touched = true;
            reachable.hidden = draft.internet === 'yes';
          },
        ),
        draft.internet === undefined ? 'Not answered yet. Until then nothing is called out of reach.' : undefined,
        { note: this.origin(data, 'internet') || h('span', {}) },
      ),
      field('Which registries may images come from?', typed('registries', input(draft.registries, { placeholder: 'registry.example.com' })), ['A registry is a server that keeps images, the packed programs jobs run in. Separate several with commas. ', h('code', {}, 'docker.io'), ' stands for images written without an address.'], { note: this.origin(data, 'registries') || h('span', {}) }),
      reachable,
      field('What is this place called?', typed('name', input(draft.name, { placeholder: 'Build network' })), 'Optional. The name appears here and on the map.', { note: this.origin(data, 'name') || h('span', {}) }),
      field('Anything colleagues and the agent should know?', typed('notes', notes), 'A sentence or two, such as where packages are mirrored.', { note: this.origin(data, 'notes') || h('span', {}) }),
      h(
        'div',
        { class: 'form-actions' },
        save,
        button('Share with the Team\u2026', { class: 'secondary', title: 'Writes the answers into a file of the repository, for everybody who works in it' }, () => this.shell.change({ kind: 'repo.shareProfile', rules: this.rules() }, this.slot)),
      ),
      h('p', { class: 'muted' }, 'Saved for you alone, in your own settings. Shared, they are written to ', h('code', {}, '.codevello/repository.json'), ' and go into the repository with your next commit.'),
    );
  }

  private layers(data: Environment): HTMLElement | false {
    const path = this.path();
    return (
      data.layers.length > 0 &&
      folded(
        'env-layers',
        'Where the rules come from',
        undefined,
        'From the outermost folder to this repository. The nearer one wins, value by value.',
        false,
        h(
          'ol',
          { class: 'layers' },
          ...data.layers.map((layer) => {
            const said = [layer.rules.internet === undefined ? '' : `internet: ${layer.rules.internet}`, layer.rules.registries === undefined ? '' : `registries: ${layer.rules.registries.join(', ')}`, layer.rules.reachable === undefined ? '' : `reachable: ${layer.rules.reachable.join(', ')}`, layer.rules.name === undefined ? '' : `called ${layer.rules.name}`].filter((part) => part !== '');
            return h('li', {}, icon('folder'), h('div', {}, h('code', { title: layer.folder }, exact(layer.folder === path ? 'This repository' : layer.folder)), tag(ORIGIN_WORDS[layer.origin], ORIGIN_SIGN[layer.origin]), h('div', { class: 'muted' }, said.length === 0 ? 'Says nothing of its own.' : exact(said.join(' \u00b7 ')))));
          }),
        ),
      )
    );
  }

  private draw(): void {
    const data = this.data;
    if (data === undefined) {
      return;
    }
    const around = data.around;
    const first = unsaid(data.rules);
    const held = rulesSaid(data.rules);
    const main = this.mainIs(data);
    const rules = folded('env-rules', first ? 'Say what jobs can reach' : 'Change the rules', undefined, first ? 'A few answers, with what the files show already filled in. The map and the checks follow them.' : h('span', {}, ...worded(held)), this.rulesOpen ?? first, this.form(data));
    // Only a choice counts: unfolded as it would be anyway, the rules fold again once they are answered.
    rules.addEventListener('toggle', () => {
      this.rulesOpen = rules.open === first ? undefined : rules.open;
    });
    const confirm =
      main === 'confirm' &&
      h(
        'div',
        { class: 'template-align' },
        button('Confirm What the Files Show\u2026', { class: 'primary', 'aria-describedby': 'env-hint' }, () => this.offer(data.suggested)),
        h('span', { class: 'muted', id: 'env-hint' }, `A guess from the files: ${this.hint(data)}. You see what would be saved first, and can answer differently below.`),
      );
    const failing = around?.findings ?? [];
    const needs = around !== undefined && around.jobs > 0 && group('env-needs', 'What jobs need from outside', undefined, undefined, h('div', { class: 'needs' }, this.runners(around), this.variables(around)));
    set(
      this.element,
      tabHead('Environment', ABOUT, environmentSaid(data), confirm),
      failing.length > 0 &&
        h(
          'ul',
          { class: 'tab-attention', 'aria-label': 'What fails as things are' },
          ...failing.slice(0, 12).map((finding, index) => {
            const fix = finding.fix;
            return h(
              'li',
              {},
              icon('cross'),
              h('p', {}, ...worded(finding.text)),
              h('div', { class: 'attention-ways' }, fix !== undefined && button(fix.label, { class: index === 0 ? 'primary' : 'secondary small', title: 'One exact change to a file. You see it before it is made.' }, () => this.shell.change(fix, this.slot)), finding.place !== undefined && placeLink(this.shell, finding.place)),
            );
          }),
          failing.length > 12 && h('li', {}, icon('cross'), h('p', { class: 'muted' }, `and ${failing.length - 12} more of the same kind`)),
        ),
      this.slot,
      this.picture(data),
      around === undefined && h('p', { class: 'muted' }, 'The codevello program on this machine is older than this page: it does not say yet what the files name around the jobs. The rules below work as before.'),
      around?.incomplete === true && h('p', { class: 'muted' }, 'A file the pipeline includes could not be read, so there may be more than is shown here.'),
      // Where nobody answered yet, the questions come before everything that follows from them.
      first ? rules : needs,
      first ? needs : rules,
      this.layers(data),
    );
  }
}
