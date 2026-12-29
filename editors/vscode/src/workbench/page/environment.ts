// The environment: a few questions about where pipelines run, with what was recognised
// already filled in. The answers decide what the map calls blocked and what the checks warn
// about. They hold for this repository or for a whole folder of them, and every value says
// where it comes from.

import type { Environment, EnvironmentRules, Origin } from '../../shared/workbench';
import type { Intent } from '../../shared/workbenchMessages';
import { environment as readEnvironment } from '../../shared/workbenchRead';
import { ORIGIN_WORDS } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set } from '../../webview/dom';
import { field, input, segmented } from '../../webview/parts';
import { Asks, calledOff, failureOf } from './host';
import { block, Drawn, type Part, partHead, reading, type Shell, tag, unread } from './shell';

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

export class EnvironmentPart implements Part {
  readonly element = h('div', { class: 'part environment-part' });
  private data: Environment | undefined;
  /** The folder the answers are kept for; `undefined` is this repository. */
  private target: string | undefined;
  private draft: { internet: 'yes' | 'no' | 'proxy' | undefined; registries: string; reachable: string; name: string; notes: string } | undefined;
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
    if (this.visible && this.draft === undefined) {
      void this.load();
    }
  }

  intent(intent: Intent): void {
    if (intent.kind === 'change') {
      this.shell.change(intent.request, this.slot);
    }
  }

  private head(): HTMLElement {
    return partHead('Environment', 'Where the pipelines of this repository run. A few answers, and the map and the checks know what will work there.');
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

  private draw(): void {
    const data = this.data;
    if (data === undefined) {
      return;
    }
    const path = this.path();
    this.draft ??= this.start(data);
    const draft = this.draft;
    const around = path === undefined ? [] : foldersAround(path);
    const known = data.layers.map((layer) => layer.folder).filter((folder) => folder !== path && !around.includes(folder));
    const places = [{ value: '', name: 'This repository' }, ...[...around, ...known].map((folder) => ({ value: folder, name: `Everything in ${baseName(folder)}`, description: folder }))];
    const save = button('Look at What Is Saved', { class: 'primary' }, () => {
      const folder = this.target ?? path;
      if (folder !== undefined) {
        this.shell.change({ kind: 'repo.saveEnvironment', folder, rules: this.rules() }, this.slot, () => {
          this.draft = undefined;
        });
      }
    });
    const typed = (key: 'registries' | 'reachable' | 'name' | 'notes', control: HTMLInputElement | HTMLTextAreaElement): typeof control => {
      control.addEventListener('input', () => {
        draft[key] = control.value;
      });
      return control;
    };
    const notes = h('textarea', { class: 'env-notes', rows: '2', spellcheck: 'true' });
    notes.value = draft.notes;
    const reachable = field('Which hosts do jobs reach all the same?', typed('reachable', input(draft.reachable, { placeholder: 'packages.example.com' })), 'A package index or a mirror inside your network, for example. Separate several with commas.', { note: this.origin(data, 'reachable') || h('span', {}) });
    reachable.hidden = draft.internet === 'yes';
    const form = h(
        'section',
        { class: 'block env-form' },
        places.length > 1 &&
          field(
            'These answers are for',
            segmented('Where the answers hold', places, this.target ?? '', (value) => {
              this.target = value === '' ? undefined : value;
              this.draft = undefined;
              this.draw();
            }),
            'A folder passes its answers on to every repository below it. The repository itself wins where it says something else.',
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
              reachable.hidden = draft.internet === 'yes';
            },
          ),
          draft.internet === undefined ? 'Not answered yet. Until then nothing is called blocked.' : undefined,
          { note: this.origin(data, 'internet') || h('span', {}) },
        ),
        field('Which registries may images come from?', typed('registries', input(draft.registries, { placeholder: 'registry.example.com' })), ['Separate several with commas. ', h('code', {}, 'docker.io'), ' stands for images written without an address.'], { note: this.origin(data, 'registries') || h('span', {}) }),
        reachable,
        field('What is this environment called?', typed('name', input(draft.name, { placeholder: 'Build network' })), 'Optional. It appears on the map.', { note: this.origin(data, 'name') || h('span', {}) }),
        field('Anything colleagues and the agent should know?', typed('notes', notes), 'A sentence or two, such as where the mirror for packages is.', { note: this.origin(data, 'notes') || h('span', {}) }),
        h(
          'div',
          { class: 'form-actions' },
          save,
          button('Share with the Team', { class: 'secondary', title: 'Writes the answers into a file of the repository, for everybody who works in it' }, () => this.shell.change({ kind: 'repo.shareProfile', rules: this.rules() }, this.slot)),
        ),
        h('p', { class: 'muted' }, 'Saved for you alone, in your own settings. Shared, they are written to ', h('code', {}, '.codevello/repository.json'), ' and go into the repository with your next commit.'),
        this.slot,
      );
    const layers =
      data.layers.length > 0 &&
        block(
          'Where the answers come from',
          h('p', { class: 'muted' }, 'From the outermost folder to this repository. The nearer one wins, value by value.'),
          h(
            'ol',
            { class: 'layers' },
            ...data.layers.map((layer) => {
              const said = [layer.rules.internet === undefined ? '' : `internet: ${layer.rules.internet}`, layer.rules.registries === undefined ? '' : `registries: ${layer.rules.registries.join(', ')}`, layer.rules.reachable === undefined ? '' : `reachable: ${layer.rules.reachable.join(', ')}`, layer.rules.name === undefined ? '' : `called ${layer.rules.name}`].filter((part) => part !== '');
              return h('li', {}, icon('folder'), h('div', {}, h('code', { title: layer.folder }, exact(layer.folder === path ? 'This repository' : layer.folder)), tag(ORIGIN_WORDS[layer.origin], ORIGIN_SIGN[layer.origin]), h('div', { class: 'muted' }, said.length === 0 ? 'Says nothing of its own.' : exact(said.join(' \u00b7 ')))));
            }),
          ),
        );
    set(this.element, this.head(), h('div', { class: 'env-body' }, form, layers));
  }
}
