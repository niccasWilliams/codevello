// The inside of a Terraform stack or module, one step further into the map: first its groups
// with one small square for every resource, then one group with every resource by name. A
// stack of several hundred resources stays calm that way: at no step is everything named.
//
// The picture is built from buttons, so keys and a screen reader reach all of it. What a plan
// would change can lie over it; values are never part of either.

import { ACTION_WORDS, countsShort, type Laid, resourceKey, tally, tallyWords, worst } from '../../shared/planWords';
import type { MapNode, PipelinePlan, PlannedChange, Terraform, TerraformCall, TerraformGroup, TerraformModule, TerraformResource, TerraformType } from '../../shared/workbench';
import type { Failure } from '../../shared/workbenchMessages';
import { CERTAINTY_WORDS, plural } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set, worded } from '../../webview/dom';
import { fold, status } from '../../webview/parts';
import { failureOf } from './host';
import { actionMark, changeRow } from './planned';
import { certaintyMark, Drawn, findingRow, placeLink, reading, serviceSign, type Shell, soundsLikeProduction, tag, unread } from './shell';

/** Squares drawn for one type of resource; the number beside them says the rest. */
const MAX_SQUARES = 24;
/** Lines drawn from a picked resource to what it hangs on. More would be a carpet. */
const MAX_ARCS = 16;
const SVG = 'http://www.w3.org/2000/svg';

const ROLE_WORD: Readonly<Record<TerraformModule['role'], string>> = { stack: 'Terraform stack', module: 'Terraform module', example: 'Example' };

const GROUP_WORDS: Readonly<Record<TerraformGroup['kind'], { readonly word: string; readonly means: string }>> = {
  resourceGroup: { word: 'Resource group', means: 'A resource group of Azure. Deleting it deletes everything in it.' },
  project: { word: 'Project', means: 'A project of Google Cloud.' },
  namespace: { word: 'Namespace', means: 'A namespace of Kubernetes.' },
  service: { word: 'By purpose', means: 'The files name no group for these, so they stand together by what they are for.' },
};

const BY_WORDS: Readonly<Record<TerraformModule['environments'][number]['by'], string>> = {
  folder: 'a folder of its own',
  variables: 'the same files, with a file of variables each',
  workspace: 'the same files, in a workspace each',
  backend: 'the same files, with a state of its own each',
};

export interface InsideHost {
  /** Back to the map, where `pick` is picked if it is on it. */
  leave(pick?: string): void;
  /** The plan that lies over a stack, if one does. */
  laid(stack: string): { readonly plan: PipelinePlan; readonly laid: Laid } | undefined;
  /** The node of the map with this id. */
  node(id: string): MapNode | undefined;
  /** What is shown changed: the words beside the picture follow. */
  changed(): void;
}

/** The name of a resource without its type: `azurerm_mssql_database.orders` is `orders`. */
export function shortName(address: string): string {
  const cut = address.lastIndexOf('.');
  return cut < 0 ? address : address.slice(cut + 1);
}

const still = (): boolean => window.matchMedia('(prefers-reduced-motion: reduce)').matches;

export class Inside {
  readonly element = h('div', { class: 'inside', role: 'group', 'aria-label': 'Inside of the stack' });
  private readonly crumbs = h('nav', { class: 'inside-crumbs', 'aria-label': 'Where you are on the map' });
  private readonly scene = h('div', { class: 'inside-scene' });
  private readonly arcs = document.createElementNS(SVG, 'svg');
  private readonly watcher = new ResizeObserver(() => this.drawArcs());
  private repo: { label: string; node?: string; folder?: string } = { label: '' };
  private data: Terraform | undefined;
  /** From the stack to the module in sight: a stack, and the modules of its own one went into. */
  private trail: TerraformModule[] = [];
  private group: TerraformGroup | undefined;
  private picked: string | undefined;
  private query = '';
  private mode: 'picture' | 'list' = 'picture';
  private seq = 0;
  private readonly drawn = new Drawn();
  private failure: Failure | undefined;
  private wanted: string | undefined;

  constructor(
    private readonly shell: Shell,
    private readonly host: InsideHost,
  ) {
    this.arcs.setAttribute('class', 'res-arcs');
    this.arcs.setAttribute('aria-hidden', 'true');
    this.element.append(this.crumbs, this.scene);
    this.element.addEventListener('keydown', (event) => this.key(event));
  }

  get isOpen(): boolean {
    return this.wanted !== undefined;
  }

  /** The module in sight. */
  get module(): TerraformModule | undefined {
    return this.trail[this.trail.length - 1];
  }

  /** The stack one went into, whatever of it is in sight. */
  get stack(): TerraformModule | undefined {
    return this.trail[0];
  }

  /** Goes into a stack or module of the map. `folder` is its repository, if that is another one. */
  async open(id: string, repo: { label: string; node?: string; folder?: string }, from?: DOMRect): Promise<void> {
    const seq = ++this.seq;
    this.wanted = id;
    this.repo = repo;
    this.data = undefined;
    this.failure = undefined;
    this.trail = [];
    this.group = undefined;
    this.picked = undefined;
    // From here on it says that it reads. A refresh may be the one to bring the answer, and has to
    // draw it, also if it is what was drawn when one was here before.
    this.drawn.forget();
    this.draw();
    try {
      const data = await this.shell.terraform(repo.folder);
      if (seq !== this.seq) {
        return;
      }
      this.data = data;
      this.drawn.changed(id, data);
      const found = data.modules.find((module) => module.id === id);
      this.trail = found === undefined ? [] : [found];
    } catch (error) {
      if (seq !== this.seq) {
        return;
      }
      this.failure = failureOf(error);
      this.drawn.forget();
    }
    this.draw(from);
    this.host.changed();
    this.focusFirst();
  }

  /** Reads again what is shown, as after a file was saved, and stays where it was. */
  async refresh(): Promise<void> {
    const id = this.wanted;
    if (id === undefined) {
      return;
    }
    const seq = ++this.seq;
    let first = false;
    try {
      const data = await this.shell.terraform(this.repo.folder);
      if (seq !== this.seq) {
        return;
      }
      // The same files again: every box stays the one it was.
      if (!this.drawn.changed(id, data)) {
        return;
      }
      const again = (old: TerraformModule): TerraformModule | undefined => data.modules.find((module) => module.id === old.id);
      // Read again before the first answer was there, or after it failed: then nothing was found yet.
      const trail = this.trail.length === 0 ? [data.modules.find((module) => module.id === id)] : this.trail.map(again);
      first = this.data === undefined;
      this.data = data;
      this.trail = trail.every((module): module is TerraformModule => module !== undefined) ? trail : trail[0] === undefined ? [] : [trail[0]];
      this.group = this.module?.groups.find((group) => group.id === this.group?.id);
      if (this.picked !== undefined && this.resource(this.picked) === undefined) {
        this.picked = undefined;
      }
      this.failure = undefined;
    } catch (error) {
      if (seq !== this.seq) {
        return;
      }
      this.failure = failureOf(error);
      this.drawn.forget();
    }
    this.draw();
    this.host.changed();
    if (first) {
      // Whoever went in is still waiting for it.
      this.focusFirst();
    }
  }

  close(): void {
    this.seq += 1;
    this.wanted = undefined;
    this.data = undefined;
    this.trail = [];
    this.group = undefined;
    this.picked = undefined;
    this.watcher.disconnect();
  }

  show(mode: 'picture' | 'list'): void {
    if (mode !== this.mode) {
      this.mode = mode;
      this.draw();
    }
  }

  /** Narrows what is lit to what matches; says how many do. */
  find(query: string): number {
    this.query = query;
    return this.mark();
  }

  /** Moves the keys to the first match. */
  focusHit(): void {
    this.scene.querySelector<HTMLElement>('.tile.hit')?.focus();
  }

  /** The plan over this stack was laid or taken off. */
  overlaid(): void {
    if (this.isOpen) {
      this.draw();
    }
  }

  // ----- where one is -----

  private up(): void {
    if (this.picked !== undefined) {
      const was = this.picked;
      this.picked = undefined;
      this.draw();
      this.host.changed();
      return this.focusTile(`[data-address="${CSS.escape(was)}"]`);
    }
    if (this.group !== undefined) {
      const was = this.group.id;
      this.group = undefined;
      this.draw();
      this.host.changed();
      return this.focusTile(`[data-group="${CSS.escape(was)}"]`);
    }
    if (this.trail.length > 1) {
      this.trail.pop();
      this.draw();
      this.host.changed();
      return this.focusFirst();
    }
    this.host.leave(this.wanted);
  }

  private into(module: TerraformModule, from?: DOMRect): void {
    this.trail.push(module);
    this.group = undefined;
    this.picked = undefined;
    this.draw(from);
    this.host.changed();
    this.focusFirst();
  }

  private enter(group: TerraformGroup, from?: DOMRect, type?: string): void {
    this.group = group;
    this.picked = undefined;
    this.draw(from);
    this.host.changed();
    if (type !== undefined) {
      const block = this.scene.querySelector<HTMLElement>(`[data-type="${CSS.escape(type)}"]`);
      block?.scrollIntoView({ block: 'nearest' });
      (block?.querySelector<HTMLElement>('.tile') ?? this.scene.querySelector<HTMLElement>('.tile'))?.focus({ preventScroll: true });
    } else {
      this.focusFirst();
    }
  }

  private pick(address: string | undefined): void {
    this.picked = address === this.picked ? undefined : address;
    for (const tile of this.scene.querySelectorAll<HTMLElement>('.res')) {
      const own = tile.dataset['address'] === this.picked;
      tile.classList.toggle('sel', own);
      tile.setAttribute('aria-pressed', String(own));
    }
    this.markUses();
    this.drawArcs();
    this.host.changed();
  }

  /** Shows a resource wherever in the module it is. */
  private jump(address: string): void {
    const module = this.module;
    const group = module?.groups.find((candidate) => candidate.types.some((type) => type.resources.some((resource) => resource.address === address)));
    if (group === undefined) {
      return;
    }
    if (group.id !== this.group?.id) {
      this.group = group;
      this.picked = undefined;
      this.draw();
    }
    if (this.picked !== address) {
      this.pick(address);
    }
    this.focusTile(`[data-address="${CSS.escape(address)}"]`);
  }

  private focusFirst(): void {
    this.scene.querySelector<HTMLElement>('.tile')?.focus({ preventScroll: true });
  }

  private focusTile(selector: string): void {
    (this.scene.querySelector<HTMLElement>(`.tile${selector}`) ?? this.scene.querySelector<HTMLElement>('.tile'))?.focus({ preventScroll: true });
  }

  private key(event: KeyboardEvent): void {
    if (event.ctrlKey || event.metaKey || event.altKey) {
      return;
    }
    if (event.key === 'Escape' || (event.key === 'Backspace' && !(event.target instanceof HTMLInputElement))) {
      event.preventDefault();
      event.stopPropagation();
      return this.up();
    }
    const step: Readonly<Record<string, readonly [number, number]>> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
    const way = step[event.key];
    const from = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>('.tile') : null;
    if (way === undefined || from === null) {
      return;
    }
    event.preventDefault();
    // The nearest tile in that direction, where being off to the side counts more: the same
    // rule as on the map, so the arrows mean the same at every depth.
    const here = from.getBoundingClientRect();
    const [x, y] = [here.left + here.width / 2, here.top + here.height / 2];
    let best: { tile: HTMLElement; cost: number } | undefined;
    for (const tile of this.scene.querySelectorAll<HTMLElement>('.tile')) {
      if (tile === from) {
        continue;
      }
      const box = tile.getBoundingClientRect();
      const [dx, dy] = [box.left + box.width / 2 - x, box.top + box.height / 2 - y];
      const along = dx * way[0] + dy * way[1];
      if (along <= 1) {
        continue;
      }
      const cost = along + 2.5 * Math.abs(dx * way[1] + dy * way[0]);
      if (best === undefined || cost < best.cost) {
        best = { tile, cost };
      }
    }
    if (best !== undefined) {
      from.tabIndex = -1;
      best.tile.tabIndex = 0;
      best.tile.focus();
    }
  }

  // ----- what a plan would change here -----

  private over(): { readonly plan: PipelinePlan; readonly laid: Laid } | undefined {
    const stack = this.stack;
    return stack === undefined ? undefined : this.host.laid(stack.id);
  }

  private changesOf(module: TerraformModule, resources: readonly TerraformResource[]): PlannedChange[] {
    const over = this.over();
    return over === undefined ? [] : resources.flatMap((resource) => over.laid.byResource.get(resourceKey(module.id, resource.address)) ?? []);
  }

  private planBadge(changes: readonly PlannedChange[]): HTMLElement | false {
    if (changes.length === 0) {
      return false;
    }
    const counts = tally(changes);
    const danger = changes.some((change) => change.danger !== undefined);
    return h('span', { class: `plan-badge act-${worst(changes)}${danger ? ' danger' : ''}`, title: `The plan: ${tallyWords(counts)}${danger ? '. Data would be lost.' : ''}` }, danger && icon('problem'), h('span', { 'aria-hidden': 'true' }, countsShort(counts)), h('span', { class: 'visually-hidden' }, `The plan: ${tallyWords(counts)}${danger ? ', data would be lost' : ''}`));
  }

  // ----- drawing -----

  private crumb(): void {
    const stack = this.stack;
    const parts: (HTMLElement | string)[] = [button('Back to the map', { class: 'link crumb' }, () => this.host.leave(this.wanted), icon('graph'), h('span', {}, 'Map'))];
    const repo = this.repo;
    if (repo.label !== '') {
      parts.push(button(repo.label, { class: 'link crumb' }, () => this.host.leave(repo.node)));
    }
    this.trail.forEach((module, index) => {
      const last = index === this.trail.length - 1 && this.group === undefined;
      parts.push(
        last
          ? h('span', { class: 'crumb here', 'aria-current': 'location' }, exact(module.name))
          : button(module.name, { class: 'link crumb' }, () => {
              this.trail = this.trail.slice(0, index + 1);
              this.group = undefined;
              this.picked = undefined;
              this.draw();
              this.host.changed();
              this.focusFirst();
            }),
      );
    });
    if (stack === undefined && this.wanted !== undefined) {
      parts.push(h('span', { class: 'crumb here', 'aria-current': 'location' }, exact(this.host.node(this.wanted)?.label ?? '')));
    }
    if (this.group !== undefined) {
      parts.push(h('span', { class: 'crumb here', 'aria-current': 'location' }, exact(this.group.name)));
    }
    set(this.crumbs, h('ol', {}, ...parts.map((part) => h('li', {}, part))), h('span', { class: 'muted crumb-hint' }, 'Esc goes back'));
  }

  private draw(from?: DOMRect): void {
    this.crumb();
    this.watcher.disconnect();
    const module = this.module;
    if (this.failure !== undefined) {
      set(this.scene, unread(this.shell, this.failure, () => void this.refresh(), 'Terraform'));
      return;
    }
    if (this.data === undefined) {
      set(this.scene, reading('the Terraform files'));
      return;
    }
    if (module === undefined) {
      const node = this.wanted === undefined ? undefined : this.host.node(this.wanted);
      set(
        this.scene,
        h('div', { class: 'notice' }, status('info', `The files of ${node?.label ?? 'this'} are not on this machine, so there is no inside to show.`), h('p', { class: 'muted' }, 'What the map says about it is read from the repositories that use it.'), h('div', { class: 'form-actions' }, button('Back to the Map', { class: 'secondary' }, () => this.host.leave(this.wanted)))),
      );
      return;
    }
    const content = this.mode === 'list' ? this.listing(module) : this.group === undefined ? this.moduleScene(module) : this.groupScene(module, this.group);
    set(this.scene, content);
    this.rove();
    this.mark();
    if (from !== undefined && !still()) {
      // The step further in starts where it was asked for, so that the eye can follow it.
      const box = this.scene.getBoundingClientRect();
      content.style.transformOrigin = `${Math.round(from.left + from.width / 2 - box.left)}px ${Math.round(from.top + from.height / 2 - box.top)}px`;
      content.classList.add('zoom');
      content.addEventListener('animationend', () => content.classList.remove('zoom'), { once: true });
    }
    if (this.group !== undefined && this.mode === 'picture') {
      this.watcher.observe(this.scene);
      this.markUses();
      this.drawArcs();
    }
  }

  /** One tile takes the Tab key, the arrows move between them: hundreds of stops would be no way through. */
  private rove(): void {
    const tiles = [...this.scene.querySelectorAll<HTMLElement>('.tile')];
    tiles.forEach((tile, index) => {
      tile.tabIndex = index === 0 ? 0 : -1;
    });
  }

  private mark(): number {
    const query = this.query;
    let hits = 0;
    for (const tile of this.scene.querySelectorAll<HTMLElement>('.tile[data-words]')) {
      const hit = query !== '' && (tile.dataset['words'] ?? '').includes(query);
      tile.classList.toggle('hit', hit);
      hits += hit ? 1 : 0;
    }
    this.scene.classList.toggle('has-query', query !== '');
    return hits;
  }

  private environments(module: TerraformModule): HTMLElement | false {
    if (module.environments.length === 0 && !module.usesWorkspaces) {
      return false;
    }
    const ways = [...new Set(module.environments.map((environment) => environment.by))];
    return h(
      'p',
      { class: 'inside-envs' },
      h('span', { class: 'muted' }, 'Run for'),
      ...module.environments.map((environment) => {
        const guessed = environment.certainty === 'guessed';
        const production = soundsLikeProduction(environment.name);
        const title = `${guessed ? 'A guess: only its name sounds like an environment' : 'Named as an environment in a file'}. Told apart by ${BY_WORDS[environment.by].replace(' each', '')}.`;
        const chip = h('span', { class: `env-chip${production ? ' prod' : ''}${guessed ? ' guessed' : ''}`, title }, production && icon('problem'), exact(environment.name), guessed && h('span', { class: 'env-guess' }, '?'), h('span', { class: 'visually-hidden' }, `${production ? ', production by its name' : ''}${guessed ? ', a guess' : ''}`));
        const place = environment.place;
        return place === undefined ? chip : button(`${environment.name}: open what tells it apart`, { class: 'env-open', title }, () => this.shell.open(place), chip);
      }),
      ways.length > 0 && h('span', { class: 'muted' }, ways.map((way) => BY_WORDS[way]).join('; ')),
      module.usesWorkspaces && h('span', { class: 'muted' }, 'It asks which workspace it runs in, so there may be more.'),
    );
  }

  private explain(module: TerraformModule): string {
    const resources = plural(module.counts.resources, 'resource');
    if (module.role === 'stack') {
      const state = module.backend === undefined ? '' : module.backend.state === undefined ? ` What it knows about them is kept in a state on \`${module.backend.kind}\`.` : ` What it knows about them is kept in the state \`${module.backend.state}\` on \`${module.backend.kind}\`.`;
      return `Terraform is run in this folder. It looks after ${resources}.${state}`;
    }
    if (module.role === 'module') {
      return `A building block that stacks call. Each call makes its ${resources} once more.`;
    }
    return `Shows how a module is used. Nothing runs it. It names ${resources}.`;
  }

  private takes(module: TerraformModule): HTMLElement | false {
    if (module.reads.length === 0 && module.calls.length === 0) {
      return false;
    }
    const byId = new Map((this.data?.modules ?? []).map((one) => [one.id, one]));
    const call = (one: TerraformCall): HTMLElement => {
      const own = one.module === undefined ? undefined : byId.get(one.module);
      const onMap = one.module === undefined ? undefined : this.host.node(one.module);
      const where = one.from === 'local' ? 'a folder of this repository' : one.from === 'git' ? 'from Git' : one.from === 'registry' ? 'from a registry' : 'from elsewhere';
      const version = one.from === 'local' ? '' : one.version === undefined ? 'no version: the newest at every init' : one.version;
      const facts = [where, version, own === undefined ? '' : plural(own.counts.resources, 'resource')].filter((part) => part !== '').join(' \u00b7 ');
      const words = `Module ${one.name}, ${facts}`;
      const moving = one.from !== 'local' && one.version === undefined;
      const inner = [icon('blocks'), h('span', { class: 'take-name' }, exact(one.name)), h('span', { class: `take-facts${moving ? ' moving' : ''}` }, moving && icon('problem'), exact(facts))];
      if (own !== undefined && own.id !== module.id) {
        return button(`${words}. Look inside`, { class: 'take tile', 'data-words': `${one.name} ${one.source}`.toLowerCase() }, (event) => this.into(own, (event.currentTarget as HTMLElement).getBoundingClientRect()), ...inner);
      }
      if (onMap !== undefined) {
        return button(`${words}. Show on the map`, { class: 'take tile', 'data-words': `${one.name} ${one.source}`.toLowerCase() }, () => this.host.leave(onMap.id), ...inner);
      }
      return h('span', { class: 'take', title: one.source }, ...inner);
    };
    return h(
      'section',
      { class: 'inside-takes', 'aria-label': 'What it takes from elsewhere' },
      h('h4', {}, 'Takes from elsewhere'),
      h(
        'div',
        { class: 'takes' },
        ...module.reads.map((read) => {
          const node = read.stack === undefined ? undefined : this.host.node(read.stack);
          const guessed = read.certainty === 'guessed';
          const facts = [`reads the outputs of this state${guessed ? ', a guess' : ''}`, read.state ?? ''].filter((part) => part !== '').join(' \u00b7 ');
          const name = node?.label ?? read.name;
          const inner = [icon('database'), h('span', { class: 'take-name' }, exact(name)), h('span', { class: 'take-facts' }, exact(facts)), guessed && h('span', { class: 'take-guess', 'aria-hidden': 'true' }, '?')];
          return node === undefined
            ? h('span', { class: `take state${guessed ? ' guessed' : ''}`, title: 'The stack that writes this state is not on the map.' }, ...inner)
            : button(`${name}: ${facts}. Show on the map`, { class: `take state tile${guessed ? ' guessed' : ''}`, 'data-words': name.toLowerCase() }, () => this.host.leave(node.id), ...inner);
        }),
        ...module.calls.map(call),
      ),
    );
  }

  private squares(module: TerraformModule, type: TerraformType): HTMLElement {
    const over = this.over();
    const shown = type.resources.slice(0, MAX_SQUARES);
    // What a plan changes comes first: it must not hide among those that are left out.
    const changed = over === undefined ? [] : type.resources.filter((resource) => over.laid.byResource.has(resourceKey(module.id, resource.address)));
    const ordered = [...changed, ...shown.filter((resource) => !changed.includes(resource))].slice(0, MAX_SQUARES);
    return h(
      'span',
      { class: 'squares', 'aria-hidden': 'true' },
      ...ordered.map((resource) => {
        const changes = over?.laid.byResource.get(resourceKey(module.id, resource.address)) ?? [];
        const action = changes.length === 0 ? undefined : worst(changes);
        return h('i', { class: `sq${action === undefined ? '' : ` act-${action}`}${changes.some((change) => change.danger !== undefined) ? ' danger' : ''}${resource.many ? ' many' : ''}` });
      }),
    );
  }

  private moduleScene(module: TerraformModule): HTMLElement {
    const over = this.over();
    const sign: IconName = module.role === 'stack' ? 'cloud' : 'blocks';
    const groups = module.groups;
    const unplaced = over !== undefined && this.trail.length === 1 ? over.laid.unplaced : [];
    return h(
      'div',
      { class: 'inside-level inside-module' },
      h(
        'header',
        { class: 'inside-head' },
        h('div', { class: 'inside-title' }, icon(sign), h('h3', {}, exact(module.name)), h('span', { class: 'muted' }, ROLE_WORD[module.role]), module.roleCertainty === 'guessed' && certaintyMark('guessed'), placeLink(this.shell, module.place, module.folder === '' ? 'the top folder' : module.folder)),
        h('p', { class: 'inside-explain' }, ...worded(this.explain(module))),
        this.environments(module),
        module.incomplete && status('warn', 'A file here is being written or cannot be read, so there may be more than this.'),
      ),
      this.takes(module),
      h(
        'section',
        { class: 'inside-groups', 'aria-label': 'What it looks after' },
        h('h4', {}, 'Looks after', h('span', { class: 'muted' }, groups.length === 0 ? '' : `${plural(module.counts.resources, 'resource')} in ${plural(groups.length, 'group')}`)),
        groups.length === 0 && h('p', { class: 'muted' }, 'No resource is written in this folder itself.'),
        h(
          'div',
          { class: 'districts' },
          ...groups.map((group) => {
            const words = GROUP_WORDS[group.kind];
            const guessed = group.certainty === 'guessed';
            const all = group.types.flatMap((type) => type.resources);
            const badge = this.planBadge(this.changesOf(module, all));
            const said = `${words.word} ${group.name}, ${plural(group.count, 'resource')}${guessed ? ', a guess' : ''}. Look inside`;
            return h(
              'section',
              { class: `district${guessed ? ' guessed' : ''}`, 'aria-label': `${words.word} ${group.name}` },
              button(
                said,
                { class: 'district-head tile', 'data-group': group.id, 'data-words': group.name.toLowerCase(), title: `${words.means}${guessed ? ` ${CERTAINTY_WORDS.guessed}: its resources hang on something that names this group.` : ''}` },
                (event) => this.enter(group, (event.currentTarget as HTMLElement).getBoundingClientRect()),
                icon(group.kind === 'service' ? serviceSign(group.name) : 'folder'),
                h('span', { class: 'district-name' }, exact(group.name)),
                guessed && h('span', { class: 'district-guess', 'aria-hidden': 'true' }, '?'),
                badge,
                h('span', { class: 'district-count' }, String(group.count)),
                h('span', { class: 'district-kind' }, guessed ? `${words.word}, a guess` : words.word),
              ),
              h(
                'ul',
                { class: 'district-types' },
                ...group.types.map((type) => {
                  const changes = this.changesOf(module, type.resources);
                  const typeBadge = this.planBadge(changes);
                  const label = `${type.name}, ${plural(type.resources.length, 'resource')}${type.holdsData ? ', holds data' : ''}. Look inside`;
                  return h(
                    'li',
                    {},
                    button(
                      label,
                      { class: 'type-row tile', 'data-words': `${type.name} ${type.type} ${type.resources.map((resource) => resource.address).join(' ')}`.toLowerCase(), title: `${type.type}${type.holdsData ? '. Holds data: deleting one loses it.' : ''}` },
                      (event) => this.enter(group, (event.currentTarget as HTMLElement).getBoundingClientRect(), type.type),
                      icon(serviceSign(type.service)),
                      h('span', { class: 'type-name' }, exact(type.name)),
                      type.holdsData && h('span', { class: 'holds', title: 'Holds data' }, icon('database')),
                      this.squares(module, type),
                      typeBadge,
                      h('span', { class: 'type-count' }, String(type.resources.length)),
                    ),
                  );
                }),
              ),
            );
          }),
          unplaced.length > 0 &&
            h(
              'section',
              { class: 'district only-plan', 'aria-label': 'In the plan, not in the files here' },
              h('div', { class: 'district-head' }, icon('question'), h('span', { class: 'district-name' }, 'Only in the plan'), h('span', { class: 'district-count' }, String(unplaced.length)), h('span', { class: 'district-kind' }, 'Not written in the files here: on another branch, or gone from them already')),
              h('ul', { class: 'district-types' }, ...unplaced.slice(0, 40).map((change) => h('li', { class: 'only-plan-row' }, actionMark(change.action), h('code', {}, exact(change.address)), change.danger !== undefined && h('span', { class: 'state err' }, icon('problem'), h('span', {}, 'loses data'))))),
              unplaced.length > 40 && h('p', { class: 'muted' }, `and ${unplaced.length - 40} more`),
            ),
        ),
      ),
    );
  }

  private groupScene(module: TerraformModule, group: TerraformGroup): HTMLElement {
    const words = GROUP_WORDS[group.kind];
    const guessed = group.certainty === 'guessed';
    const body = h(
      'div',
      { class: 'group-body' },
      ...group.types.map((type) =>
        h(
          'section',
          { class: 'type-block', 'data-type': type.type, 'aria-label': `${type.name}, ${plural(type.resources.length, 'resource')}` },
          h('h4', {}, icon(serviceSign(type.service)), h('span', {}, exact(type.name)), h('code', { class: 'muted' }, exact(type.type)), type.holdsData && tag('holds data', 'database', 'holds'), h('span', { class: 'muted' }, String(type.resources.length))),
          h(
            'div',
            { class: 'res-grid' },
            ...type.resources.map((resource) => {
              const changes = this.changesOf(module, [resource]);
              const action = changes.length === 0 ? undefined : worst(changes);
              const danger = changes.some((change) => change.danger !== undefined);
              const name = shortName(resource.address);
              const said = [resource.address, type.name, resource.many ? 'several or none' : '', action === undefined ? '' : `the plan: ${ACTION_WORDS[action].word.toLowerCase()}`, danger ? 'data would be lost' : ''].filter((part) => part !== '').join(', ');
              return button(
                said,
                { class: `res tile${action === undefined ? '' : ` act-${action}`}${danger ? ' danger' : ''}${resource.address === this.picked ? ' sel' : ''}`, 'data-address': resource.address, 'data-words': `${resource.address} ${type.name}`.toLowerCase(), 'aria-pressed': String(resource.address === this.picked) },
                () => this.pick(resource.address),
                action !== undefined && actionMark(action),
                h('span', { class: 'res-name' }, exact(name)),
                resource.many && h('span', { class: 'res-many', title: 'Written with count or for_each: there can be several, or none' }, '\u00d7n'),
                danger && icon('problem'),
              );
            }),
          ),
        ),
      ),
      this.arcs,
    );
    return h(
      'div',
      { class: 'inside-level inside-group' },
      h(
        'header',
        { class: 'inside-head' },
        h('div', { class: 'inside-title' }, icon(group.kind === 'service' ? serviceSign(group.name) : 'folder'), h('h3', {}, exact(group.name)), h('span', { class: 'muted' }, words.word), guessed && certaintyMark('guessed'), this.planBadge(this.changesOf(module, group.types.flatMap((type) => type.resources)))),
        h('p', { class: 'inside-explain' }, guessed ? `${words.means} The files do not name it for these: they hang on something that does.` : words.means, ` ${plural(group.count, 'resource')} of ${plural(group.types.length, 'kind')}.`),
      ),
      body,
    );
  }

  /** The same as the picture, as rows: every resource with its place. */
  private listing(module: TerraformModule): HTMLElement {
    const groups = this.group === undefined ? module.groups : [this.group];
    return h(
      'div',
      { class: 'inside-level inside-list' },
      h('header', { class: 'inside-head' }, h('div', { class: 'inside-title' }, icon(module.role === 'stack' ? 'cloud' : 'blocks'), h('h3', {}, exact(module.name)), h('span', { class: 'muted' }, `${ROLE_WORD[module.role]}, ${plural(module.counts.resources, 'resource')}`))),
      ...groups.map((group) => {
        const rows = h('ul', { class: 'rows res-rows' });
        const fill = (): void => {
          if (rows.childElementCount > 0) {
            return;
          }
          for (const type of group.types) {
            for (const resource of type.resources) {
              const changes = this.changesOf(module, [resource]);
              rows.append(
                h(
                  'li',
                  { class: 'row' },
                  h('div', { class: 'row-main' }, h('div', { class: 'row-title' }, changes.length > 0 && actionMark(worst(changes), true), h('code', { class: 'row-name' }, exact(resource.address))), h('div', { class: 'row-facts' }, h('span', {}, exact(type.name)), type.holdsData && h('span', { class: 'muted' }, 'holds data'), resource.many && h('span', { class: 'muted' }, 'several or none'), placeLink(this.shell, resource.place))),
                ),
              );
            }
          }
        };
        const part = h('details', { class: 'fold-part list-fold' }, h('summary', {}, icon('chevron'), h('span', {}, exact(group.name)), h('span', { class: 'muted' }, `${GROUP_WORDS[group.kind].word}${group.certainty === 'guessed' ? ', a guess' : ''} \u00b7 ${group.count}`)), rows);
        part.addEventListener('toggle', () => {
          if (part.open) {
            fill();
          }
        });
        // A few are open at once; many open when asked for.
        if (groups.length === 1 || module.counts.resources <= 60) {
          part.open = true;
          fill();
        }
        return part;
      }),
    );
  }

  // ----- what a picked resource hangs on -----

  private resource(address: string): { readonly resource: TerraformResource; readonly type: TerraformType; readonly group: TerraformGroup } | undefined {
    for (const group of this.module?.groups ?? []) {
      for (const type of group.types) {
        const resource = type.resources.find((candidate) => candidate.address === address);
        if (resource !== undefined) {
          return { resource, type, group };
        }
      }
    }
    return undefined;
  }

  private usersOf(address: string): TerraformResource[] {
    return (this.module?.groups ?? []).flatMap((group) => group.types.flatMap((type) => type.resources.filter((resource) => resource.uses.includes(address))));
  }

  private markUses(): void {
    const picked = this.picked === undefined ? undefined : this.resource(this.picked);
    const uses = new Set(picked?.resource.uses ?? []);
    const users = new Set(this.picked === undefined ? [] : this.usersOf(this.picked).map((resource) => resource.address));
    this.scene.classList.toggle('has-pick', picked !== undefined);
    for (const tile of this.scene.querySelectorAll<HTMLElement>('.res')) {
      const address = tile.dataset['address'] ?? '';
      tile.classList.toggle('uses', uses.has(address));
      tile.classList.toggle('user', users.has(address));
    }
  }

  /** Draws lines from what is picked to what it hangs on, and from what hangs on it. */
  private drawArcs(): void {
    this.arcs.replaceChildren();
    const body = this.arcs.parentElement;
    const from = this.picked === undefined ? null : this.scene.querySelector<HTMLElement>(`.res[data-address="${CSS.escape(this.picked)}"]`);
    if (body === null || from === null) {
      return;
    }
    const frame = body.getBoundingClientRect();
    const centre = (tile: HTMLElement): readonly [number, number] => {
      const box = tile.getBoundingClientRect();
      return [box.left + box.width / 2 - frame.left, box.top + box.height / 2 - frame.top];
    };
    const [x1, y1] = centre(from);
    let drawn = 0;
    for (const tile of this.scene.querySelectorAll<HTMLElement>('.res.uses, .res.user')) {
      if (drawn >= MAX_ARCS) {
        break;
      }
      drawn += 1;
      const [x2, y2] = centre(tile);
      // A bow, so that a line along a row does not hide behind the tiles between.
      const bend = Math.min(60, Math.hypot(x2 - x1, y2 - y1) / 3);
      const path = document.createElementNS(SVG, 'path');
      path.setAttribute('d', `M${x1} ${y1}Q${(x1 + x2) / 2 + (y2 === y1 ? 0 : bend / 2)} ${(y1 + y2) / 2 - bend} ${x2} ${y2}`);
      path.setAttribute('class', tile.classList.contains('uses') ? 'arc uses' : 'arc user');
      this.arcs.appendChild(path);
    }
  }

  // ----- the words beside the picture -----

  /** One line below the picture: where one is, and what the next step does. */
  caption(): (Node | string | false)[] {
    const module = this.module;
    if (module === undefined) {
      return [h('span', { class: 'muted caption-rest' }, this.data === undefined ? 'Reading\u2026' : '')];
    }
    const picked = this.picked === undefined ? undefined : this.resource(this.picked);
    if (picked !== undefined) {
      return [icon(serviceSign(picked.type.service)), h('strong', { class: 'caption-name' }, exact(picked.resource.address)), h('span', { class: 'muted caption-facts' }, [picked.type.name, picked.resource.uses.length > 0 ? `hangs on ${picked.resource.uses.length}` : ''].filter((part) => part !== '').join(' \u00b7 '))];
    }
    return [h('span', { class: 'muted caption-rest' }, this.group === undefined ? 'A square is one resource. Pick a group or a kind to see them by name.' : 'Pick a resource to see what it hangs on and where it is written.')];
  }

  /** What is told about what is in sight: the picked resource, the group, or the stack. */
  describe(): (Node | false)[] {
    const module = this.module;
    if (module === undefined) {
      return [];
    }
    const picked = this.picked === undefined ? undefined : this.resource(this.picked);
    if (picked !== undefined) {
      return this.describeResource(module, picked.resource, picked.type, picked.group);
    }
    if (this.group !== undefined) {
      return this.describeGroup(module, this.group);
    }
    return this.describeModule(module);
  }

  private describeResource(module: TerraformModule, resource: TerraformResource, type: TerraformType, group: TerraformGroup): (Node | false)[] {
    const users = this.usersOf(resource.address);
    const changes = this.changesOf(module, [resource]);
    const link = (address: string): HTMLElement => h('li', {}, button(address, { class: 'link map-jump' }, () => this.jump(address), icon(serviceSign(this.resource(address)?.type.service ?? '')), h('code', {}, exact(address))));
    return [
      h('header', { class: 'readout-head' }, icon(serviceSign(type.service)), h('h3', {}, h('code', {}, exact(resource.address)))),
      h('p', { class: 'readout-facts' }, h('span', {}, exact(type.name)), h('span', { class: 'muted' }, exact(type.service)), placeLink(this.shell, resource.place)),
      type.holdsData && h('p', { class: 'state warn' }, icon('database'), h('span', {}, 'Holds data. Deleting or replacing it loses what is in it.')),
      resource.many && h('p', { class: 'muted' }, 'Written with ', h('code', {}, 'count'), ' or ', h('code', {}, 'for_each'), ': there can be several of it, or none.'),
      h('p', { class: 'muted' }, `In ${GROUP_WORDS[group.kind].word.toLowerCase()} `, h('code', {}, exact(group.name)), group.certainty === 'guessed' ? ', a guess.' : '.'),
      ...(changes.length === 0 ? [] : [h('h4', {}, 'What the plan would do'), ...changes.map((change) => changeRow(change, true))]),
      ...(resource.uses.length === 0 ? [] : [h('h4', {}, `Hangs on ${resource.uses.length}`), h('ul', { class: 'readout-edges' }, ...resource.uses.slice(0, 40).map(link))]),
      ...(users.length === 0 ? [h('p', { class: 'muted' }, 'Nothing in this folder refers to it.')] : [h('h4', {}, `${plural(users.length, 'resource refers', 'resources refer')} to it`), h('ul', { class: 'readout-edges' }, ...users.slice(0, 40).map((user) => link(user.address)))]),
      h('p', { class: 'readout-foot' }, button('Back to the group', { class: 'link' }, () => this.up())),
    ];
  }

  private describeGroup(module: TerraformModule, group: TerraformGroup): (Node | false)[] {
    const words = GROUP_WORDS[group.kind];
    const holding = group.types.filter((type) => type.holdsData);
    const changes = this.changesOf(module, group.types.flatMap((type) => type.resources));
    return [
      h('header', { class: 'readout-head' }, icon(group.kind === 'service' ? serviceSign(group.name) : 'folder'), h('h3', {}, exact(group.name))),
      h('p', { class: 'readout-facts' }, h('span', {}, words.word), h('span', {}, plural(group.count, 'resource')), certaintyMark(group.certainty)),
      // The picture says what such a group is above its resources; the list does not.
      this.mode === 'list' && h('p', { class: 'muted' }, words.means),
      holding.length > 0 && h('p', { class: 'state warn' }, icon('database'), h('span', {}, `Holds data: ${holding.map((type) => `${type.resources.length} ${type.name}`).join(', ')}.`)),
      ...(changes.length === 0 ? [] : [h('h4', {}, `What the plan would do here: ${tallyWords(tally(changes))}`), ...changes.slice(0, 30).map((change) => changeRow(change, change.danger !== undefined)), changes.length > 30 && h('p', { class: 'muted' }, `and ${changes.length - 30} more`)]),
      h('p', { class: 'readout-foot' }, button(`Back to ${module.name}`, { class: 'link' }, () => this.up())),
    ];
  }

  private describeModule(module: TerraformModule): (Node | false)[] {
    const data = this.data;
    const over = this.over();
    const slot = h('div', { class: 'change-slot' });
    const variables = module.variables;
    const required = variables.filter((variable) => variable.required).length;
    return [
      h('header', { class: 'readout-head' }, icon(module.role === 'stack' ? 'cloud' : 'blocks'), h('h3', {}, exact(module.name))),
      h('p', { class: 'readout-facts' }, h('span', {}, ROLE_WORD[module.role]), certaintyMark(module.roleCertainty), module.requires !== undefined && h('span', { class: 'muted' }, 'Terraform ', h('code', {}, exact(module.requires)))),
      over !== undefined && h('p', { class: 'state info' }, icon('layers'), h('span', {}, `The plan of ${over.plan.job.name} lies over it: ${tallyWords(over.plan.counts) || 'no changes'}.`)),
      data !== undefined && data.findings.length > 0 && h('ul', { class: 'findings-list' }, ...data.findings.map((finding) => findingRow(this.shell, finding, () => slot))),
      slot,
      variables.length > 0 &&
        fold(
          `${plural(variables.length, 'input')}${required > 0 ? `, ${required} must be given` : ''}`,
          h(
            'ul',
            { class: 'tf-list' },
            ...variables.map((variable) =>
              h(
                'li',
                {},
                h('code', {}, exact(variable.name)),
                variable.type !== undefined && h('span', { class: 'muted' }, exact(variable.type)),
                variable.required && h('span', { class: 'tf-must' }, 'must be given'),
                variable.sensitive ? h('span', { class: 'attr-note' }, icon('lock'), 'secret, never shown') : variable.default !== undefined && h('span', { class: 'muted' }, 'default ', h('code', {}, exact(variable.default))),
                placeLink(this.shell, variable.place),
                variable.description !== undefined && h('span', { class: 'muted tf-about' }, exact(variable.description)),
              ),
            ),
          ),
        ),
      module.outputs.length > 0 &&
        fold(
          `${plural(module.outputs.length, 'output')}, for others to read`,
          h('ul', { class: 'tf-list' }, ...module.outputs.map((output) => h('li', {}, h('code', {}, exact(output.name)), output.sensitive && h('span', { class: 'attr-note' }, icon('lock'), 'secret'), placeLink(this.shell, output.place), output.description !== undefined && h('span', { class: 'muted tf-about' }, exact(output.description))))),
        ),
      module.providers.length > 0 &&
        fold(
          `${plural(module.providers.length, 'provider')}: the plug-ins that talk to a cloud`,
          h(
            'ul',
            { class: 'tf-list' },
            ...module.providers.map((provider) =>
              h('li', {}, h('code', {}, exact(provider.source === '' ? provider.name : provider.source)), provider.written !== undefined && h('span', { class: 'muted' }, 'asks for ', h('code', {}, exact(provider.written))), provider.locked !== undefined ? h('span', { class: 'muted' }, 'held at ', h('code', {}, exact(provider.locked))) : h('span', { class: 'muted' }, 'not in the lock file'), placeLink(this.shell, provider.place)),
            ),
          ),
          h('p', { class: 'muted' }, button('See their versions', { class: 'link' }, () => this.shell.go('versions'))),
        ),
      data !== undefined && data.unread.length > 0 && h('p', { class: 'muted' }, 'Not understood, so not part of this: ', ...data.unread.slice(0, 6).flatMap((file, index) => [index > 0 && ', ', placeLink(this.shell, file.place, file.what)])),
      h('p', { class: 'readout-foot' }, button('Back to the map', { class: 'link' }, () => this.host.leave(this.wanted))),
    ];
  }
}
