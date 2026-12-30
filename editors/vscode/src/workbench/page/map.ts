// The map: what a repository, or a whole folder of them, takes from where. Three ways to look
// at the same answer, to choose between: a picture that tells it (one repository as works with
// a warehouse, a whole folder as a network of lines), the graph of everything that hangs on
// everything, and a list. All are searched by the same field and explain the same thing
// beside them when something is picked.
//
// The graph draws only what is in its window, moves on a spring, and sleeps when nothing
// moves. The border to the internet is part of it: what the environment blocks ends there.

import { layout as layOut, type Layout, NODE_HEIGHT, NODE_WIDTH, type Placed, reach, type Reach, type Routed, groupOf, touching } from '../../shared/mapLayout';
import { type LinesLayout, linesAsks, linesLayout, type LinesModel, linesModel, linesPath, linesWords } from '../../shared/mapLines';
import { environmentId, jobId, type Part as WorksPart, worksAsks, type WorksModel, worksModel, worksPath, worksWords } from '../../shared/mapWorks';
import { worksLayout, type WorksLayout } from '../../shared/mapWorksLayout';
import { worldDense } from '../../shared/mapWorld';
import { changed, commitWords, countsShort, lay, type Laid, laidWords, planSentence, planTone, tallyWords } from '../../shared/planWords';
import type { JobLink, MapEdge, MapNode, PipelinePlan, PlanAnswer, RepoMap, WorksJob } from '../../shared/workbench';
import type { Failure, Intent, PlanOf } from '../../shared/workbenchMessages';
import { gitStatus, mergeRequests, pipelineRuns, planAnswer, repoMap } from '../../shared/workbenchRead';
import { CERTAINTY_WORDS, plural, RUN_WORDS, since } from '../../shared/workbenchWords';
import { button, exact, h, icon, iconButton, set, worded } from '../../webview/dom';
import { openMenu } from '../../webview/menu';
import { fold, segmented, status, toggle } from '../../webview/parts';
import { Asks, calledOff, failureOf, keep, kept } from './host';
import { Inside } from './inside';
import { Install, installable } from './install';
import { type Extra, LinesView, type SceneHost, WorksView } from './scene';
import { WorldFrame } from './world';
import { certaintyMark, Drawn, findingRow, KIND_SIGN, KIND_WORD, nothing, type Part, partHead, placeLink, reading, type Shell, soundsLikeProduction, unread } from './shell';

const SVG = 'http://www.w3.org/2000/svg';
const MIN_SCALE = 0.1;
const MAX_SCALE = 2.2;
/** Below this the names are too small to read and are left out. */
const FAR_SCALE = 0.42;
/** Below this a name in the picture is too small to read. */
const READABLE = 0.72;
/** How much is shown beyond the border where a map starts: its name, and the edge of what stands there. */
const BEYOND = 132;
/** A map never starts smaller than this, whatever would then be in sight. */
const SMALLEST_START = 0.6;
/** Up to this many boxes, everything that depends on a picked thing is lit: it still reads well. */
const SMALL_MAP = 16;
/** More connections than this are drawn faint until one asks for some of them. */
const DENSE_FROM = 60;
/** A spring for what moves by itself: firm, and at rest without swinging. */
const SPRING = { stiffness: 100, damping: 18 };

const VERB: Readonly<Record<MapEdge['kind'], string>> = {
  includes: 'includes files of',
  component: 'uses the component',
  package: 'installs the package',
  image: 'runs jobs in the image',
  triggers: 'starts a pipeline in',
  publishes: 'publishes',
  reaches: 'comes from',
  stack: 'has the stack',
  module: 'calls the module',
  state: 'reads outputs of',
};

const INTERNET: Readonly<Record<'yes' | 'no' | 'proxy' | 'unknown', string>> = {
  yes: 'Jobs reach the internet',
  no: 'Jobs do not reach the internet',
  proxy: 'Jobs reach the internet through a proxy',
  unknown: 'Not said yet whether jobs reach the internet',
};

function svg<K extends keyof SVGElementTagNameMap>(tag: K, attributes: Readonly<Record<string, string | number>> = {}, ...children: (Node | string)[]): SVGElementTagNameMap[K] {
  const element = document.createElementNS(SVG, tag);
  for (const [name, value] of Object.entries(attributes)) {
    element.setAttribute(name, String(value));
  }
  for (const child of children) {
    element.appendChild(typeof child === 'string' ? document.createTextNode(child) : child);
  }
  return element;
}

/**
 * Cuts the names in a node that turned out wider than its box. How wide a letter is depends
 * on the font of the reader's editor, so the first cut is a guess and this one measures.
 */
function fitLabels(node: SVGGElement): void {
  for (const text of node.querySelectorAll<SVGTextElement>('text[data-room]')) {
    const room = Number(text.dataset['room']);
    const full = text.dataset['full'] ?? '';
    let most = text.textContent.length;
    for (let wide = text.getComputedTextLength(); wide > room && most > 4; wide = text.getComputedTextLength()) {
      most = Math.min(most - 1, Math.floor((most * room) / wide));
      text.textContent = fitted(full, most);
    }
  }
}

/** A name cut to the room there is. A path keeps its end, which says the most. */
export function fitted(text: string, most: number): string {
  if (text.length <= most) {
    return text;
  }
  return text.includes('/') ? `\u2026${text.slice(text.length - most + 1)}` : `${text.slice(0, most - 1)}\u2026`;
}

interface View {
  x: number;
  y: number;
  k: number;
}

const still = (): boolean => window.matchMedia('(prefers-reduced-motion: reduce)').matches;

/** Whether a file is inside a folder, whichever way the system writes its paths. */
function within(path: string, folder: string): boolean {
  const [file, dir] = [path.replaceAll('\\', '/'), folder.replaceAll('\\', '/').replace(/\/$/, '')];
  return file === dir || file.startsWith(`${dir}/`);
}

/** The plans of one pipeline, laid over the stacks of the map. */
interface Overlay {
  readonly of: PlanOf;
  /** What it is called where it was chosen: `!231` or `#8124`. */
  readonly label: string;
  answer?: PlanAnswer;
  /** The commit checked out here, to say when the plan is of another one. */
  head?: string;
  failure?: Failure;
  /** By the id of the stack a plan fits. */
  readonly byStack: Map<string, { readonly plan: PipelinePlan; readonly laid: Laid }>;
  /** Plans that fit no stack on this machine. */
  readonly loose: PipelinePlan[];
}

export class MapPart implements Part {
  readonly element = h('div', { class: 'part map-part' });
  private scope: 'repository' | 'folder' = kept()['mapScope'] === 'folder' ? 'folder' : 'repository';
  /**
   * `picture` tells it: the works of a repository, the lines of a folder. `world` is the works
   * of a repository once more, as a harbour in three dimensions. `graph` shows every connection.
   */
  private mode: 'picture' | 'world' | 'graph' | 'list' = kept()['mapMode'] === 'list' ? 'list' : kept()['mapMode'] === 'graph' ? 'graph' : 'picture';
  private works: WorksModel | undefined;
  private worksLaid: WorksLayout | undefined;
  private lines: LinesModel | undefined;
  private linesLaid: LinesLayout | undefined;
  /** What was unfolded in the picture, by the key of the fold. */
  private readonly opened = new Set<string>();
  private readonly worksView: WorksView;
  private readonly linesView: LinesView;
  private readonly world: WorldFrame;
  private readonly story = h('div', { class: 'map-story', 'aria-live': 'polite' });
  private readonly storyDrawn = new Drawn();
  private data: RepoMap | undefined;
  private laid: Layout | undefined;
  private web: Reach = reach([]);
  private readonly byId = new Map<string, MapNode>();
  private readonly folded = new Map<string, boolean>();
  private selected: string | undefined;
  private query = '';
  private loaded = false;
  private old = true;
  private seq = 0;
  private readonly drawn = new Drawn();
  private readonly laidDrawn = new Drawn();
  private readonly captionDrawn = new Drawn();

  private readonly body = h('div', { class: 'map-body' });
  private readonly stage = h('div', { class: 'map-stage', tabindex: '0', role: 'application', 'aria-roledescription': 'map' });
  private readonly canvas = svg('svg', { class: 'map-svg' });
  private readonly back = svg('g', { class: 'map-back' });
  private readonly edgeLayer = svg('g', { class: 'map-edges' });
  /** What is blocked lies above the other lines: it is what one came to see. */
  private readonly blockedLayer = svg('g', { class: 'map-edges map-blocked' });
  private readonly nodeLayer = svg('g', { class: 'map-nodes' });
  private readonly readout = h('aside', { class: 'map-readout', 'aria-live': 'polite' });
  /** One line below the picture: what the pointer rests on or what is picked, in full. */
  private readonly caption = h('div', { class: 'map-caption' });
  private readonly listing = h('div', { class: 'map-list' });
  private readonly found = h('span', { class: 'muted map-found', 'aria-live': 'polite' });
  private readonly search = h('input', { type: 'search', class: 'map-search', placeholder: 'Find a repository, image, component\u2026', 'aria-label': 'Find in the map', spellcheck: 'false' });
  private readonly nodeEls = new Map<string, SVGGElement>();
  private readonly edgeEls = new Map<string, SVGGElement>();
  private readonly drawnNodes = new Set<string>();
  private readonly drawnEdges = new Set<string>();
  private readonly view: View = { x: 0, y: 0, k: 1 };
  private goal: View | undefined;
  private speed: View = { x: 0, y: 0, k: 0 };
  private frame = 0;
  private last = 0;
  private size = { width: 0, height: 0 };
  /** The window the layers were chosen for. */
  private shape: { width: number; height: number } | undefined;
  private pointed: string | undefined;
  /** Whether what depends on the picked thing through others is lit like what uses it itself. */
  private everything = false;
  private fittedOnce = false;
  /** A map that was just read comes into sight from this repository outwards, once. */
  private entering = false;
  private readonly watcher = new ResizeObserver(() => this.resized());
  /** The environment the stacks are narrowed to, if one is chosen. */
  private env: string | undefined;
  /** One step further in than the picture: the inside of a stack or module. */
  private readonly inside: Inside;
  /** What it takes to use something of the map in a repository, in place of the picture. */
  private readonly install: Install;
  /** What a pipeline planned, over the stacks. */
  private over: Overlay | undefined;
  private overSeq = 0;
  /** Whether the lines of the plans are unfolded: kept while the same plan lies over the map. */
  private overOpen = false;
  private readonly banner = h('div', { class: 'map-over', role: 'status' });
  private readonly slot = h('div', { class: 'change-slot' });

  private readonly asks = new Asks();

  constructor(private readonly shell: Shell) {
    this.inside = new Inside(shell, {
      leave: (pick) => this.leaveInside(pick),
      laid: (stack) => this.over?.byStack.get(stack),
      node: (id) => this.byId.get(id),
      changed: () => {
        this.drawReadout();
        this.drawCaption();
      },
    });
    this.install = new Install(shell, {
      closed: () => {
        this.frameIn();
        this.resized();
        this.focusPicture();
      },
      repositories: () => (this.data?.nodes ?? []).filter((node) => node.kind === 'repository' && node.folder !== undefined),
      home: () => this.home(),
    });
    const scene: SceneHost = {
      pick: (id) => this.select(id, true),
      fold: (key) => this.foldScene(key),
      enter: (id) => this.open(id),
      search: () => this.search.focus(),
      refit: () => this.drawScene(true),
    };
    this.worksView = new WorksView(scene);
    this.linesView = new LinesView(scene);
    this.world = new WorldFrame({
      ...scene,
      works: () => {
        this.showAs('picture');
        this.focusPicture();
      },
    });
    this.canvas.append(
      svg(
        'defs',
        {},
        svg('pattern', { id: 'wb-hatch', width: 8, height: 8, patternUnits: 'userSpaceOnUse', patternTransform: 'rotate(45)' }, svg('line', { x1: 0, y1: 0, x2: 0, y2: 8, class: 'hatch-line' })),
        svg('marker', { id: 'wb-state', viewBox: '0 0 10 10', refX: 5, refY: 5, markerWidth: 9, markerHeight: 9, markerUnits: 'userSpaceOnUse' }, svg('circle', { cx: 5, cy: 5, r: 3.2, class: 'state-end' })),
        svg('marker', { id: 'wb-arrow', viewBox: '0 0 8 8', refX: 7, refY: 4, markerWidth: 9, markerHeight: 9, markerUnits: 'userSpaceOnUse', orient: 'auto-start-reverse' }, svg('path', { d: 'M1 1 7 4 1 7', class: 'arrow-head' })),
      ),
      this.back,
      this.edgeLayer,
      this.blockedLayer,
      this.nodeLayer,
    );
    // What the pointer rests on shows its own connections strongly, as what is picked does.
    this.nodeLayer.addEventListener('pointerover', (event) => {
      this.point(event.target instanceof Element ? event.target.closest<SVGGElement>('.node')?.dataset['id'] : undefined);
    });
    this.nodeLayer.addEventListener('pointerleave', () => this.point(undefined));
    // What has come into sight is like everything else again: put back later, it does not come in twice.
    this.canvas.addEventListener('animationend', (event) => {
      if (event.target instanceof SVGGElement) {
        event.target.classList.remove('enter');
        event.target.style.animationDelay = '';
      }
    });
    this.stage.append(this.canvas);
    this.watcher.observe(this.stage);
    this.search.addEventListener('input', () => {
      this.query = this.search.value.trim().toLowerCase();
      if (this.inside.isOpen) {
        const hits = this.inside.find(this.query);
        this.found.textContent = this.query === '' ? '' : hits === 0 ? 'Nothing found here' : `${hits} found`;
        return;
      }
      this.mark();
      this.drawList();
    });
    this.search.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' && this.inside.isOpen) {
        event.preventDefault();
        return this.inside.focusHit();
      }
      if (event.key === 'Enter') {
        const first = this.hits()[0];
        if (first !== undefined) {
          event.preventDefault();
          this.select(first, true);
        }
      }
    });
    this.wirePointer();
    this.stage.addEventListener('keydown', (event) => this.key(event));
    this.stage.addEventListener('dblclick', (event) => {
      const id = event.target instanceof Element ? event.target.closest<SVGGElement>('.node')?.dataset['id'] : undefined;
      if (id !== undefined && this.hasInside(id)) {
        this.enter(id);
      }
    });
  }

  intent(intent: Intent): void {
    if (intent.kind === 'change') {
      // A change proposed from elsewhere, such as by the chat: shown above the picture.
      this.shell.change(intent.request, this.slot);
    } else if (intent.kind === 'overlay') {
      void this.layOver(intent.of, 'pipeline' in intent.of ? `#${intent.of.pipeline}` : 'mergeRequest' in intent.of ? `!${intent.of.mergeRequest}` : 'one job');
    } else if (intent.kind === 'node') {
      this.wanted = intent.id;
      this.settle();
    }
  }

  /** Something to pick as soon as the map is read. */
  private wanted: string | undefined;

  private settle(): void {
    const id = this.wanted;
    if (id === undefined || !this.loaded || !this.knows(id)) {
      return;
    }
    this.wanted = undefined;
    if (this.inside.isOpen) {
      this.inside.close();
      this.frameIn();
      this.resized();
    }
    this.select(id, true);
  }

  show(): void {
    if (!this.loaded || this.old) {
      this.again();
    } else {
      this.resized();
    }
    // The world was given back when the map was left: it is built again for who comes back.
    if (this.loaded && this.mode === 'world' && this.world.element.isConnected && !this.world.isShown) {
      this.drawScene();
    }
  }

  hide(): void {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
    this.world.release();
    this.leave();
  }

  /** Whether the map is shown as a picture that tells it: works, lines, or the world. */
  private get told(): boolean {
    return this.mode === 'picture' || this.mode === 'world';
  }

  /** Shows the map another way. What is picked, searched for and narrowed to stays as it is. */
  private showAs(value: string): void {
    this.mode = value === 'list' ? 'list' : value === 'graph' ? 'graph' : value === 'world' && this.scope === 'repository' ? 'world' : 'picture';
    // The world is chosen each time: a page that is opened anew shows the works.
    keep({ mapMode: this.mode === 'world' ? 'picture' : this.mode });
    this.inside.show(this.mode === 'list' ? 'list' : 'picture');
    this.fittedOnce = false;
    this.frameIn();
    this.resized();
    if (this.mode !== 'world') {
      this.drawScene();
    }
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
    if (this.element.isConnected) {
      this.again();
    }
  }

  /** Reads the map again, and with it what is open inside it and laid over it. */
  private again(): void {
    void this.load();
    void this.inside.refresh();
    this.install.stale();
    const over = this.over;
    if (over !== undefined) {
      void this.layOver(over.of, over.label, true);
    }
  }

  private head(): HTMLElement {
    return partHead('Map', 'What this repository takes from where: other repositories, components, packages, images, and what Terraform builds.');
  }

  private async load(): Promise<void> {
    const seq = ++this.seq;
    // A map of a whole folder can take a while: one that is no longer wanted is called off.
    this.asks.drop();
    this.old = false;
    if (!this.loaded) {
      set(this.element, this.head(), reading('the map'));
    }
    try {
      const answer = repoMap(await this.asks.read('repo/map', { scope: this.scope }));
      if (seq !== this.seq) {
        return;
      }
      // The same map again: every box, row and button stays the one it was.
      if (this.drawn.changed(this.scope, answer)) {
        this.take(answer);
      } else {
        this.resized();
      }
    } catch (error) {
      if (calledOff(error)) {
        // Called off, by leaving or by the editor: nothing is said, and it is asked again when shown.
        this.old = true;
      } else if (seq === this.seq) {
        this.failed(failureOf(error));
      }
    }
  }

  private failed(failure: Failure): void {
    this.loaded = false;
    this.drawn.forget();
    set(this.element, this.head(), unread(this.shell, failure, () => void this.load(), 'the map'));
  }

  private take(map: RepoMap): void {
    this.data = map;
    this.byId.clear();
    for (const node of map.nodes) {
      this.byId.set(node.id, node);
    }
    this.works = map.scope === 'repository' ? worksModel(map, this.home()?.id) : undefined;
    this.lines = map.scope === 'folder' ? linesModel(map) : undefined;
    if (this.selected !== undefined && !this.knows(this.selected)) {
      this.selected = undefined;
    }
    if (!this.loaded) {
      this.fittedOnce = false;
    }
    this.entering = !this.fittedOnce && !still();
    this.loaded = true;
    if (this.env !== undefined && !this.environments().includes(this.env)) {
      this.env = undefined;
    }
    this.relay();
    this.frameIn();
    this.resized();
    this.settle();
  }

  /** The environments the stacks of the map are for, those that sound like production last. */
  private environments(): string[] {
    const names = new Set<string>();
    for (const node of this.data?.nodes ?? []) {
      for (const name of node.environments ?? []) {
        names.add(name);
      }
    }
    return [...names].sort((a, b) => Number(soundsLikeProduction(a)) - Number(soundsLikeProduction(b)) || a.localeCompare(b));
  }

  // ----- one step further in: a stack or a module -----

  private hasInside(id: string): boolean {
    const kind = this.byId.get(id)?.kind;
    return kind === 'stack' || kind === 'module';
  }

  /** The repository a stack or module is written in, if the map shows it on this machine. */
  private ownerOf(node: MapNode): MapNode | undefined {
    const nodes = this.data?.nodes ?? [];
    const has = this.data?.edges.find((edge) => edge.kind === 'stack' && edge.to === node.id);
    const byEdge = has === undefined ? undefined : this.byId.get(has.from);
    if (byEdge !== undefined) {
      return byEdge;
    }
    const path = node.place?.path;
    let best: MapNode | undefined;
    for (const candidate of nodes) {
      const folder = candidate.folder;
      if (path !== undefined && candidate.kind === 'repository' && folder !== undefined && within(path, folder) && folder.length > (best?.folder?.length ?? -1)) {
        best = candidate;
      }
    }
    return best;
  }

  /** Where the Terraform of a stack or module is read: `undefined` is this repository. */
  private folderOf(owner: MapNode | undefined): string | undefined {
    return owner === undefined || owner.id === this.home()?.id ? undefined : owner.folder;
  }

  private enter(id: string): void {
    const node = this.byId.get(id);
    if (node === undefined) {
      return;
    }
    const owner = this.ownerOf(node);
    const from = this.nodeEls.get(id)?.getBoundingClientRect();
    const folder = this.folderOf(owner);
    this.selected = id;
    this.search.value = '';
    this.query = '';
    this.found.textContent = '';
    void this.inside.open(id, { label: owner?.label ?? '', ...(owner === undefined ? {} : { node: owner.id }), ...(folder === undefined ? {} : { folder }) }, this.mode === 'graph' ? from : this.mode === 'picture' ? this.worksView.rectOf(id) : undefined);
    this.inside.show(this.mode === 'list' ? 'list' : 'picture');
    this.frameIn();
  }

  private leaveInside(pick?: string): void {
    this.inside.close();
    this.search.value = '';
    this.query = '';
    this.found.textContent = '';
    this.frameIn();
    this.resized();
    if (pick !== undefined && this.byId.has(pick)) {
      this.select(pick, true);
    }
    this.focusPicture();
  }

  // ----- what a pipeline planned, over the stacks -----

  /** Offers the merge requests and runs whose plans can be laid over the map. */
  private async choosePlan(anchor: HTMLElement): Promise<void> {
    if (this.shell.gitlab()?.signedIn !== true) {
      return this.shell.signIn();
    }
    anchor.classList.add('busy');
    const [requests, runs] = await Promise.all([this.asks.read('gitlab/mergeRequests').then(mergeRequests, () => []), this.asks.read('gitlab/pipelines', { limit: 12 }).then(pipelineRuns, () => [])]);
    anchor.classList.remove('busy');
    if (!anchor.isConnected) {
      return;
    }
    openMenu({
      label: 'Whose plan to lay over the map',
      anchor,
      groups: [
        { name: 'Merge requests', entries: requests.filter((request) => request.pipeline !== undefined).map((request) => ({ value: `mr:${request.number}`, name: `!${request.number} \u00b7 ${request.title}`, description: `${request.from} into ${request.to}`, meta: request.pipeline === undefined ? '' : RUN_WORDS[request.pipeline] })) },
        { name: 'Pipelines', entries: runs.map((run) => ({ value: `run:${run.id}`, name: `#${run.id} \u00b7 ${run.ref}`, description: run.title ?? '', meta: `${RUN_WORDS[run.state]} \u00b7 ${since(run.created, Date.now())}` })), ...(requests.length + runs.length === 0 ? { note: 'No pipeline has run for this project yet.' } : {}) },
      ],
      onPick: (value) => {
        const number = Number(value.slice(value.indexOf(':') + 1));
        void this.layOver(value.startsWith('mr:') ? { mergeRequest: number } : { pipeline: number }, value.startsWith('mr:') ? `!${number}` : `#${number}`);
      },
    });
  }

  private chooseEnvironment(anchor: HTMLElement, environments: readonly string[]): void {
    openMenu({
      label: 'Which environment stays lit',
      anchor,
      current: this.env ?? '',
      groups: [{ name: 'Environment', entries: [{ value: '', name: 'All environments', description: 'Every stack, whatever it is for' }, ...environments.slice(0, 12).map((name) => ({ value: name, name, description: `Only the stacks for ${name} stay lit` }))] }],
      onPick: (value) => {
        this.env = value === '' ? undefined : value;
        this.frameIn();
        this.mark();
      },
    });
  }

  /** Reads what a pipeline planned and finds the stack of every plan. */
  private async layOver(of: PlanOf, label: string, quiet = false): Promise<void> {
    const seq = ++this.overSeq;
    const over: Overlay = { of, label, byStack: new Map(), loose: [] };
    if (!quiet || this.over === undefined) {
      this.over = over;
      this.drawBanner();
    }
    try {
      const [answer, head] = await Promise.all([this.asks.read('gitlab/plan', { ...of }).then(planAnswer), this.asks.read('git/status').then((said) => gitStatus(said).head, () => undefined)]);
      over.answer = answer;
      if (head !== undefined) {
        over.head = head;
      }
      for (const plan of answer.plans) {
        // A plan of another project is laid over that project's files, if they are here.
        const owner = plan.project === undefined ? this.home() : (this.data?.nodes ?? []).find((node) => node.kind === 'repository' && node.label === plan.project);
        const folder = this.folderOf(owner);
        const files = owner === undefined || (plan.project !== undefined && folder === undefined && owner.id !== this.home()?.id) ? undefined : await this.shell.terraform(folder).catch(() => undefined);
        const laid = files === undefined ? undefined : lay(plan, files.modules);
        if (laid?.stack !== undefined && !over.byStack.has(laid.stack)) {
          over.byStack.set(laid.stack, { plan, laid });
        } else {
          over.loose.push(plan);
        }
      }
    } catch (error) {
      if (calledOff(error)) {
        return;
      }
      over.failure = failureOf(error);
    }
    if (seq !== this.overSeq) {
      return;
    }
    // Read again with the same plans: nothing that is drawn is touched.
    const facts = [of, label, over.answer, over.head, over.failure, [...over.byStack].map(([stack, { laid }]) => [stack, laid.certainty, [...laid.byResource.keys()], laid.unplaced.length])];
    const fresh = this.laidDrawn.changed(...facts);
    if (quiet && !fresh) {
      return;
    }
    this.over = over;
    this.overlaid();
  }

  private takeOff(): void {
    this.overSeq += 1;
    this.over = undefined;
    this.overOpen = false;
    this.overlaid();
  }

  /** The plan over the map changed: everything that shows it is drawn again. */
  private overlaid(): void {
    const selected = this.selected;
    this.relay();
    this.drawBanner();
    this.drawVisible();
    this.drawScene();
    this.inside.overlaid();
    this.selected = selected;
    this.mark();
    this.drawLegend();
    this.drawReadout();
    this.drawList();
  }

  /** One line above the picture that says whose plan lies over it, and how far it can be trusted. */
  private drawBanner(): void {
    const over = this.over;
    if (over === undefined) {
      this.banner.hidden = true;
      this.banner.replaceChildren();
      return;
    }
    this.banner.hidden = false;
    const off = button('Take the plan off the map', { class: 'quiet small' }, () => this.takeOff(), 'Take Off');
    const open = button('Read the whole plan', { class: 'link' }, () => this.shell.go('pipeline', { kind: 'plan', of: over.of }), 'Read the Plan');
    const failure = over.failure;
    if (failure !== undefined) {
      const signedOut = failure.reason === 'signed_out' || failure.reason === 'forbidden';
      set(this.banner, status(signedOut ? 'info' : 'warn', `The plan of ${over.label} could not be read: ${failure.message.split('\n')[0] ?? ''}`), signedOut && button('Sign In', { class: 'secondary small' }, () => this.shell.signIn()), off);
      return;
    }
    const answer = over.answer;
    if (answer === undefined) {
      set(this.banner, h('span', { class: 'spin' }), h('span', {}, `Reading what ${over.label} planned\u2026`), off);
      return;
    }
    if (answer.plans.length === 0) {
      set(this.banner, status(answer.notes.length > 0 ? 'warn' : 'info', answer.notes.length > 0 ? `What ${over.label} would change could not be read. That is not the same as "nothing changes".` : `No job of ${over.label} planned anything with Terraform.`), answer.notes.length > 0 && open, off);
      return;
    }
    const dangers = answer.plans.reduce((sum, plan) => sum + plan.dangers, 0);
    const commit = commitWords(answer.commit, over.head);
    const partial = answer.plans.some((plan) => !plan.complete || plan.source !== 'json');
    // A plan can belong to a stack that this map does not draw, as one of another repository
    // while only this repository is shown. It is named, and nothing offers to go there.
    let unseen = over.loose.length;
    const lines = [...over.byStack.entries()].map(([stack, { plan, laid }]) => {
      const node = this.byId.get(stack);
      const found = exact(laid.certainty === 'guessed' ? `${plan.job.name}, matched by its name: a guess. ${laidWords(laid, plan)}` : `${plan.job.name}. ${laidWords(laid, plan)}`);
      if (node === undefined) {
        unseen += 1;
        return h('li', { class: planTone(plan) }, h('strong', {}, exact(plan.job.name)), h('span', {}, planSentence(plan)), h('span', { class: 'muted' }, this.scope === 'repository' ? 'Its stack is not on this map. The whole folder may show it.' : 'Its stack is not on this map.'));
      }
      return h('li', { class: planTone(plan) }, button(`${node.label}: look inside`, { class: 'link map-jump' }, () => this.enter(stack), icon('cloud'), h('span', {}, exact(node.label))), h('span', {}, planSentence(plan)), h('span', { class: 'muted' }, found));
    });
    const loose = over.loose.map((plan) => h('li', { class: planTone(plan) }, h('strong', {}, exact(plan.job.name)), h('span', {}, planSentence(plan)), h('span', { class: 'muted' }, plan.project === undefined ? 'Fits no stack in the files here.' : `Of ${plan.project}, whose files are not on this machine.`)));
    const all = answer.plans.length;
    // The picture stays in sight: the strip is one line and a second that unfolds. What the
    // map cannot show, a plan without a stack on it, is said on the line that is always there.
    const plans = fold(
      `${plural(all, 'plan')}${unseen === 0 ? '' : `, ${unseen === all ? (all === 1 ? 'not on the map' : 'none of them on the map') : `${unseen} of them not on the map`}`}`,
      commit?.other === true && h('p', { class: 'state warn' }, icon('problem'), h('span', {}, ...worded(`${commit.text} Where its changes are shown is read from the files here.`))),
      h('ul', { class: 'over-plans' }, ...lines, ...loose),
      answer.notes.length > 0 && h('ul', { class: 'over-notes muted' }, ...answer.notes.map((note) => h('li', {}, ...worded(note)))),
    );
    plans.classList.add('over-fold');
    plans.open = this.overOpen;
    plans.addEventListener('toggle', () => {
      this.overOpen = plans.open;
    });
    set(
      this.banner,
      h(
        'div',
        { class: 'over-head' },
        icon('layers'),
        h('strong', {}, `The plan of ${over.label} lies over the map`),
        dangers > 0 && h('span', { class: 'state err' }, icon('problem'), h('span', {}, `${plural(dangers, 'change')} would lose data`)),
        partial && h('span', { class: 'state warn' }, icon('problem'), h('span', {}, 'Not all of it could be read')),
        commit?.other === true && h('span', { class: 'state warn', title: commit.text.replaceAll('`', '') }, icon('problem'), h('span', {}, 'Of commit ', h('code', {}, exact((answer.commit ?? '').slice(0, 8))), ', not the one checked out here')),
      ),
      // The second line: the plans to unfold at its start, the two ways at its end. They keep
      // that place however long the line above is.
      h('div', { class: 'over-below' }, plans, h('span', { class: 'over-ways' }, open, off)),
    );
  }

  private readonly legend = h('ul', { class: 'map-legend', 'aria-label': 'How to read the picture' });

  private drawLegend(): void {
    const planned = this.over?.answer !== undefined && this.over.byStack.size > 0;
    if (this.inside.isOpen) {
      set(
        this.legend,
        h('li', {}, h('i', { class: 'sq' }), 'one resource'),
        h('li', {}, h('span', { class: 'legend-box guessed' }), 'grouped by a guess'),
        planned && h('li', {}, h('i', { class: 'sq act-create' }), 'created'),
        planned && h('li', {}, h('i', { class: 'sq act-update' }), 'changed'),
        planned && h('li', {}, h('i', { class: 'sq act-replace' }), 'replaced'),
        planned && h('li', {}, h('i', { class: 'sq act-delete' }), 'deleted'),
      );
      return;
    }
    if (this.told) {
      const lines = this.scope === 'folder';
      const world = this.mode === 'world';
      set(
        this.legend,
        h('li', {}, h('i', { class: 'sq tone-component' }), 'component'),
        h('li', {}, h('i', { class: 'sq tone-package' }), 'package'),
        h('li', {}, h('i', { class: 'sq tone-image' }), 'image'),
        !lines && h('li', {}, h('i', { class: 'sq tone-run' }), 'where it runs'),
        !lines && h('li', { title: 'What the image is built on, the build, the push into the registry and the delivery are drawn strongly. Every other way steps back until its end is pointed at or picked.' }, h('span', { class: 'legend-line main' }), 'built and delivered'),
        !lines && h('li', {}, h('span', { class: 'legend-line guessed' }), 'a guess'),
        !lines && this.worksLaid?.border !== undefined && h('li', {}, h('span', { class: 'legend-line blocked' }), 'blocked'),
        h('li', { title: 'A newer version is there' }, h('b', { class: 'legend-word' }, 'old'), lines ? 'a newer version is there' : 'newer exists'),
        h('li', { title: 'The version follows a branch or the newest release: it changes without a change here' }, h('b', { class: 'legend-word' }, 'moves'), lines ? 'changes without a change here' : 'changes by itself'),
        !lines && planned && h('li', {}, h('span', { class: 'legend-plan' }, '+2 ~1'), 'what the plan would do'),
        world && h('li', { class: 'legend-keys', title: 'Drag turns and tilts the world, with Shift it moves. The wheel comes nearer and goes farther. Arrow keys go from thing to thing, N goes through all of them, Shift with an arrow turns and tilts.' }, 'drag to turn, wheel to zoom'),
      );
      return;
    }
    const kinds = new Set((this.data?.edges ?? []).map((edge) => edge.kind));
    set(
      this.legend,
      h('li', {}, h('span', { class: 'legend-line' }), 'read from a file'),
      h('li', {}, h('span', { class: 'legend-line guessed' }), 'a guess'),
      h('li', {}, h('span', { class: 'legend-line moving' }), 'moves without a change here'),
      h('li', {}, h('span', { class: 'legend-line blocked' }), 'blocked: stops at the border'),
      kinds.has('state') && h('li', {}, h('span', { class: 'legend-line state' }), 'reads the outputs of a stack'),
      planned && h('li', {}, h('span', { class: 'legend-plan' }, '+2 ~1'), 'what the plan would do'),
    );
  }

  /** The repository one stands in, if the map shows it. */
  private home(): MapNode | undefined {
    const about = this.shell.overview();
    const repositories = (this.data?.nodes ?? []).filter((node) => node.kind === 'repository');
    return repositories.find((node) => node.label === about?.project || node.label === about?.name) ?? (this.data?.scope === 'repository' ? repositories[0] : undefined);
  }

  /** Lays everything out anew: after an answer, and when a group is folded or unfolded. */
  private relay(): void {
    if (this.data === undefined) {
      return;
    }
    const stay = new Set<string>([this.home()?.id, this.selected].filter((id): id is string => id !== undefined && this.byId.has(id)));
    this.laid = layOut(this.data, { folded: this.folded, keep: stay, ...(this.shape === undefined ? {} : { window: this.shape }) });
    this.pointed = undefined;
    // Past this many, the lines are a carpet: they step back until something is picked or pointed at.
    this.canvas.classList.toggle('dense', this.laid.edges.length > DENSE_FROM);
    this.web = reach(this.laid.edges);
    this.nodeEls.clear();
    this.edgeEls.clear();
    this.drawnNodes.clear();
    this.drawnEdges.clear();
    this.nodeLayer.replaceChildren();
    this.edgeLayer.replaceChildren();
    this.blockedLayer.replaceChildren();
    this.drawBack();
    this.drawScene();
  }

  /** Puts the parts of the page in place around the picture or the list. */
  private frameIn(): void {
    const map = this.data;
    if (map === undefined) {
      return;
    }
    const deep = this.inside.isOpen;
    const environments = this.environments();
    const plan = button('Lay what a pipeline planned over the map', { class: 'secondary small with-icon map-plan', 'aria-haspopup': 'listbox' }, () => void this.choosePlan(plan), icon('layers'), h('span', {}, this.over === undefined ? 'Plan\u2026' : `Plan ${this.over.label}`), icon('down'));
    const hasStacks = map.nodes.some((node) => node.kind === 'stack');
    // One line of tools, so that the picture has the height: the environments are a list to open.
    const narrow = button('Show only the stacks for one environment', { class: `secondary small with-icon map-env${this.env === undefined ? '' : ' set'}`, 'aria-haspopup': 'listbox' }, () => this.chooseEnvironment(narrow, environments), icon('server'), h('span', {}, this.env ?? 'All environments'), icon('down'));
    const tools = h(
      'div',
      { class: 'map-tools' },
      segmented(
        'Show as',
        [
          this.scope === 'repository' ? { value: 'picture', name: 'Works', description: 'The repository as works with a warehouse: what comes in, what the pipeline does with it, where images stand' } : { value: 'picture', name: 'Lines', description: 'Everything that is shared as a line through the repositories that use it' },
          { value: 'graph', name: 'Graph', description: 'Every connection, to move around in' },
          { value: 'list', name: 'List', description: 'The same as words' },
          // The works once more, for who likes to look around in them. It is last, and never what the map opens with by itself.
          ...(this.scope === 'repository' ? [{ value: 'world', name: 'World', description: 'The works as a harbour in three dimensions, to turn and look around in' }] : []),
        ],
        this.mode,
        (value) => this.showAs(value),
      ),
      segmented('How much', [{ value: 'repository', name: 'This repository' }, { value: 'folder', name: 'Whole folder' }], this.scope, (value) => {
        this.scope = value === 'folder' ? 'folder' : 'repository';
        keep({ mapScope: this.scope });
        if (this.mode === 'world' && this.scope === 'folder') {
          // A folder has no world: it is shown as its lines.
          this.mode = 'picture';
          keep({ mapMode: this.mode });
        }
        this.fittedOnce = false;
        this.selected = undefined;
        this.opened.clear();
        this.inside.close();
        void this.load();
      }),
      !deep && environments.length > 1 && narrow,
      hasStacks && plan,
      h('label', { class: 'map-find' }, icon('search'), this.search),
      this.found,
      this.mode === 'graph' &&
        !deep &&
        h(
          'div',
          { class: 'map-zoom', role: 'group', 'aria-label': 'Zoom' },
          iconButton('Zoom out', 'minus', () => this.zoomBy(1 / 1.4)),
          iconButton('Zoom in', 'plus', () => this.zoomBy(1.4)),
          iconButton('Show everything', 'fit', () => this.fit()),
        ),
    );
    this.search.placeholder = deep ? 'Find a resource\u2026' : 'Find a repository, stack, component\u2026';
    this.stage.setAttribute('aria-label', `Map with ${plural(map.nodes.length, 'entry', 'entries')}. Arrow keys move between them, Enter opens or goes inside, plus and minus zoom, 0 shows everything. The list shows the same.`);
    this.drawLegend();
    this.drawBanner();
    if (this.install.isOpen) {
      this.world.release();
      set(this.element, this.head(), this.install.element);
      return;
    }
    const told = this.told && !deep;
    const world = told && this.mode === 'world' && this.scope === 'repository';
    if (!world) {
      // Nobody looks at the world: what it holds is given back.
      this.world.release();
    }
    if (!told || this.scope !== 'repository') {
      delete this.body.dataset['wide'];
    }
    // The works are fitted into their room, and can be made larger and smaller like the graph.
    // The buttons stand below the picture, before the key to it: there they cover nothing of it.
    const zoom = h(
      'div',
      { class: 'map-zoom scene-zoom', role: 'group', 'aria-label': 'Zoom' },
      iconButton('Zoom out', 'minus', () => this.worksView.zoomBy(1 / 1.2)),
      iconButton('Zoom in', 'plus', () => this.worksView.zoomBy(1.2)),
      iconButton('Show everything', 'fit', () => this.worksView.fit()),
    );
    // The world is turned, brought nearer and shown whole from the same place below the picture.
    const around = h(
      'div',
      { class: 'map-zoom scene-zoom world-tools', role: 'group', 'aria-label': 'Turn and zoom' },
      iconButton('Turn left', 'turnLeft', () => this.world.turnBy(-0.35)),
      iconButton('Turn right', 'turnRight', () => this.world.turnBy(0.35)),
      iconButton('Zoom out', 'minus', () => this.world.zoomBy(1.25)),
      iconButton('Zoom in', 'plus', () => this.world.zoomBy(1 / 1.25)),
      iconButton('Show everything', 'fit', () => this.world.fit()),
    );
    const view = this.scope === 'repository' ? this.worksView : this.linesView;
    const picture = deep
      ? h('div', { class: 'map-picture' }, h('div', { class: 'map-frame deep' }, this.inside.element, this.mode !== 'list' && this.caption), this.mode !== 'list' && this.legend)
      : world
        ? h('div', { class: 'map-picture told' }, this.story, h('div', { class: 'map-frame world-box' }, this.world.element), h('div', { class: 'map-foot' }, around, this.legend))
        : told
        ? h('div', { class: 'map-picture told' }, this.story, h('div', { class: 'map-frame scene-frame' }, view.element), h('div', { class: 'map-foot' }, this.scope === 'repository' && zoom, this.legend))
        : this.mode === 'graph'
          ? h('div', { class: 'map-picture' }, h('div', { class: 'map-frame' }, this.stage, this.caption), this.legend)
          : this.listing;
    set(this.body, picture, this.readout);
    this.body.dataset['mode'] = this.mode;
    // The picture needs the height: what the part is called stands on its tab, and what it
    // shows is said to who cannot see it.
    set(this.element, 
      h('h2', { class: 'visually-hidden' }, 'Map: what this repository takes from where, what its pipeline does with it, and where it runs'),
      tools,
      this.slot,
      this.banner,
      map.truncated && h('p', { class: 'muted map-cut' }, 'This folder holds more than can be drawn at once, so the map was cut. The search finds what is drawn.'),
      this.body,
    );
    this.drawList();
    this.drawReadout();
    this.drawCaption();
    this.mark();
    this.storyDrawn.forget();
    this.drawStory();
    if (told) {
      // Now it stands in the page, and how much room it has is known.
      this.drawScene(true);
    }
  }

  /**
   * Says in full what the pointer rests on, or else what is picked: a box holds only the end
   * of a long name, and what is told about a picked thing may stand below the window.
   */
  private drawCaption(): void {
    if (this.inside.isOpen) {
      this.captionDrawn.forget();
      set(this.caption, ...this.inside.caption());
      return;
    }
    const id = this.pointed ?? this.selected;
    const placed = id === undefined ? undefined : this.laid?.nodes.find((entry) => entry.id === id);
    if (id === undefined || placed === undefined) {
      if (this.captionDrawn.changed('rest')) {
        set(this.caption, h('span', { class: 'muted caption-rest' }, 'Point at a box to read it in full. Pick it to see what depends on it.'));
      }
      return;
    }
    const { node, group } = placed;
    const ofRepositories = group?.key.startsWith('repository') === true;
    const [users, uses] = [this.web.users(id).size, this.web.uses(id).size];
    const facts =
      group !== undefined
        ? [plural(group.count, ofRepositories ? 'repository' : 'entry', ofRepositories ? 'repositories' : 'entries'), 'pick it to unfold']
        : [[KIND_WORD[node?.kind ?? 'repository'], node?.version ?? ''].filter((part) => part !== '').join(' '), users > 0 ? `used by ${users}` : '', uses > 0 ? `takes from ${uses}` : ''];
    const picked = id === this.selected;
    // The line is asked for whenever the picture moves. Its buttons stay the ones they were
    // as long as it says the same: a press on one of them must not meet a new one.
    if (!this.captionDrawn.changed(id, picked, node?.kind, node?.label ?? group?.label, facts, this.hasInside(id))) {
      return;
    }
    set(
      this.caption,
      icon(KIND_SIGN[node?.kind ?? 'group']),
      h('strong', { class: 'caption-name' }, exact(node?.label ?? group?.label ?? '')),
      h('span', { class: 'muted caption-facts' }, facts.filter((fact) => fact !== '').join(' \u00b7 ')),
      picked && this.hasInside(id) && button('Look Inside', { class: 'link', title: 'Its groups and resources. Enter or a double click does the same.' }, () => this.enter(id)),
      picked && button('Details', { class: 'link caption-more', title: 'Show what is told about it' }, () => this.readout.scrollIntoView({ behavior: still() ? 'auto' : 'smooth', block: 'nearest' })),
    );
  }

  // ----- the picture -----

  private drawBack(): void {
    const laid = this.laid;
    if (laid === undefined) {
      return;
    }
    const internet = this.shell.overview()?.environment.rules.internet ?? 'unknown';
    const far = 20_000;
    set(this.back, 
      svg('rect', { class: 'outside', x: laid.borderX, y: -far, width: far, height: far * 2, fill: 'url(#wb-hatch)' }),
      svg('line', { class: `border border-${internet}`, x1: laid.borderX, y1: -far, x2: laid.borderX, y2: far }),
      svg('text', { class: 'border-name', x: laid.borderX - 10, y: laid.top - 34, 'text-anchor': 'end' }, 'Your network'),
      svg('text', { class: 'border-name', x: laid.borderX + 10, y: laid.top - 34 }, 'Internet'),
      svg('text', { class: 'border-rule', x: laid.borderX - 10, y: laid.top - 18, 'text-anchor': 'end' }, INTERNET[internet]),
    );
  }

  private nodeEl(placed: Placed): SVGGElement {
    const known = this.nodeEls.get(placed.id);
    if (known !== undefined) {
      return known;
    }
    const node = placed.node;
    const group = placed.group;
    const kind = node?.kind ?? 'group';
    const label = node?.label ?? group?.label ?? '';
    const problems = node?.findings.length ?? group?.problems ?? 0;
    const isHome = node !== undefined && node.id === this.home()?.id;
    const ofRepositories = group?.key.startsWith('repository') === true;
    const environments = node?.environments ?? [];
    const production = environments.some(soundsLikeProduction);
    const inside = node !== undefined && (node.kind === 'stack' || node.kind === 'module');
    // A stack says what it is for and how much it looks after: that is what tells stacks apart.
    const facts = node?.kind === 'stack' ? [environments.join(', '), node.resources === undefined ? '' : plural(node.resources, 'resource')].filter((part) => part !== '').join(' \u00b7 ') : '';
    const sub = group !== undefined ? plural(group.count, ofRepositories ? 'repository' : 'entry', ofRepositories ? 'repositories' : 'entries') : isHome ? 'this repository' : facts !== '' ? facts : (node?.version ?? KIND_WORD[node?.kind ?? 'repository'].toLowerCase());
    const guessed = node?.certainty === 'guessed';
    const planned = node === undefined ? undefined : this.over?.byStack.get(node.id);
    const plannedWords = planned === undefined ? '' : changed(planned.plan) === 0 ? 'the plan changes nothing here' : `the plan: ${tallyWords(planned.plan.counts)}${planned.plan.dangers > 0 ? ', data would be lost' : ''}`;
    const said = [label, group === undefined ? KIND_WORD[node?.kind ?? 'repository'] : 'group, press Enter to unfold', environments.length > 0 ? `for ${environments.join(', ')}${production ? ', production by its name' : ''}` : '', node?.kind === 'stack' && node.resources !== undefined ? plural(node.resources, 'resource') : '', guessed ? CERTAINTY_WORDS.guessed : '', node?.version ?? '', problems > 0 ? plural(problems, 'finding') : '', plannedWords, inside ? 'press Enter to look inside' : ''].filter((part) => part !== '').join(', ');
    const sign = icon(KIND_SIGN[kind]);
    sign.setAttribute('x', '10');
    sign.setAttribute('y', '12');
    sign.setAttribute('width', '16');
    sign.setAttribute('height', '16');
    const element = svg(
      'g',
      { class: `node kind-${kind}${guessed ? ' guessed' : ''}${isHome ? ' home' : ''}${group === undefined ? '' : ' folded'}${placed.outside ? ' outside' : ''}${production ? ' prod' : ''}${inside ? ' deep' : ''}`, transform: `translate(${placed.x} ${placed.y})`, id: `wb-node-${this.nodeEls.size}`, role: 'button', 'aria-label': said, 'data-id': placed.id },
      svg('title', {}, said),
    );
    if (group !== undefined) {
      element.append(svg('rect', { class: 'node-stack', x: 4, y: 4, width: NODE_WIDTH, height: NODE_HEIGHT, rx: 6 }));
    }
    element.append(svg('rect', { class: 'node-box', width: NODE_WIDTH, height: NODE_HEIGHT, rx: 6 }), sign, svg('text', { class: 'node-label', x: 34, y: 17, 'data-room': NODE_WIDTH - (guessed && problems === 0 ? 62 : 42), 'data-full': label }, fitted(label, guessed && problems === 0 ? 22 : 25)), svg('text', { class: 'node-sub', x: 34, y: 31, 'data-room': NODE_WIDTH - 62, 'data-full': sub }, fitted(sub, 28)));
    if (problems > 0) {
      const worst = node?.findings.some((finding) => finding.severity === 'error') === true ? 'err' : 'warn';
      element.append(svg('g', { class: `node-mark ${worst}`, transform: `translate(${NODE_WIDTH - 13} -8)` }, svg('path', { d: 'M8 1.5 15.5 15H.5z' }), svg('text', { x: 8, y: 13, 'text-anchor': 'middle' }, problems > 9 ? '+' : String(problems))));
    } else if (guessed) {
      element.append(svg('text', { class: 'node-guess', x: NODE_WIDTH - 16, y: 25, 'text-anchor': 'middle' }, '?'));
    }
    if (production) {
      // Production is said in words in the line below; the bar only lets the eye find it.
      element.append(svg('rect', { class: 'node-prod', x: 0, y: 6, width: 3, height: NODE_HEIGHT - 12, rx: 1.5 }));
    }
    if (planned !== undefined) {
      const short = changed(planned.plan) === 0 ? (planned.plan.complete && planned.plan.source !== 'counts' ? '=' : '?') : countsShort(planned.plan.counts);
      const wide = Math.max(26, short.length * 6.6 + (planned.plan.dangers > 0 ? 24 : 12));
      element.append(
        svg(
          'g',
          { class: `node-plan ${planTone(planned.plan)}${planned.laid.certainty === 'guessed' ? ' guessed' : ''}`, transform: `translate(${NODE_WIDTH - wide - (problems > 0 ? 22 : 4)} -9)` },
          svg('rect', { width: wide, height: 17, rx: 8.5 }),
          ...(planned.plan.dangers > 0 ? [svg('path', { class: 'plan-warn', d: 'M10 3.5 15 12.5H5z' })] : []),
          svg('text', { x: planned.plan.dangers > 0 ? wide / 2 + 6 : wide / 2, y: 12.5, 'text-anchor': 'middle' }, short),
        ),
      );
    }
    if (this.entering) {
      element.classList.add('enter');
      element.style.animationDelay = `${this.distance(placed.layer) * 55}ms`;
    }
    this.nodeEls.set(placed.id, element);
    return element;
  }

  private edgeEl(edge: Routed): SVGGElement {
    const known = this.edgeEls.get(edge.id);
    if (known !== undefined) {
      return known;
    }
    const laid = this.laid;
    const d = `M${edge.path.slice(0, 2).join(' ')}C${edge.path.slice(2).join(' ')}`;
    const ofGroup = edge.from.startsWith('group:') || edge.to.startsWith('group:');
    const reads = edge.edges.length > 0 && edge.edges.every((one) => one.kind === 'state');
    const element = svg('g', { class: `edge${edge.certainty === 'guessed' ? ' guessed' : ''}${edge.blocked ? ' blocked' : ''}${edge.moving ? ' moving' : ''}${ofGroup ? ' bundle' : ''}${reads ? ' state' : ''}`, 'data-id': edge.id });
    const stop = edge.stop;
    if (stop !== undefined && laid !== undefined && stop.x === laid.borderX) {
      // Beyond the border only a trace is left of it: where it wanted to go, and did not get.
      const far = 20_000;
      const clip = `wb-clip-${this.edgeEls.size}`;
      element.append(svg('clipPath', { id: clip }, svg('rect', { x: -far, y: -far, width: far + stop.x, height: far * 2 })), svg('path', { class: 'edge-ghost', d }), svg('path', { class: 'edge-line', d, 'clip-path': `url(#${clip})` }));
    } else {
      element.append(svg('path', { class: 'edge-line', d, ...(edge.blocked ? {} : { 'marker-end': 'url(#wb-arrow)' }), ...(reads ? { 'marker-start': 'url(#wb-state)' } : {}) }));
    }
    if (stop !== undefined) {
      element.append(svg('line', { class: 'edge-stop', x1: stop.x, y1: stop.y - 7, x2: stop.x, y2: stop.y + 7 }));
    }
    if (this.entering) {
      // A line follows the boxes it joins.
      const layers = (laid?.nodes ?? []).filter((placed) => placed.id === edge.from || placed.id === edge.to).map((placed) => this.distance(placed.layer));
      element.classList.add('enter');
      element.style.animationDelay = `${Math.max(0, ...layers) * 55 + 90}ms`;
    }
    this.edgeEls.set(edge.id, element);
    return element;
  }

  /** How many layers something stands from the repository one is in, where the picture begins. */
  private distance(layer: number): number {
    const home = this.laid?.nodes.find((placed) => placed.id === this.home()?.id);
    return Math.abs(layer - (home?.layer ?? 0));
  }

  /** Draws what the window touches, and takes away what it no longer does. */
  private drawVisible(): void {
    const laid = this.laid;
    if (laid === undefined || this.mode !== 'graph' || this.size.width === 0) {
      return;
    }
    const { x, y, k } = this.view;
    this.canvas.setAttribute('viewBox', `${x} ${y} ${this.size.width / k} ${this.size.height / k}`);
    this.canvas.classList.toggle('far', k < FAR_SCALE);
    const seen = touching(laid, { x, y, width: this.size.width / k, height: this.size.height / k });
    const sync = <T extends { readonly id: string }>(wanted: readonly T[], drawn: Set<string>, layer: (entry: T) => SVGGElement, els: Map<string, SVGGElement>, make: (entry: T) => SVGGElement): boolean => {
      let changed = false;
      const ids = new Set(wanted.map((entry) => entry.id));
      for (const id of drawn) {
        if (!ids.has(id)) {
          els.get(id)?.remove();
          drawn.delete(id);
        }
      }
      for (const entry of wanted) {
        if (!drawn.has(entry.id)) {
          const made = make(entry);
          layer(entry).appendChild(made);
          fitLabels(made);
          drawn.add(entry.id);
          changed = true;
        }
      }
      return changed;
    };
    const edges = sync(seen.edges, this.drawnEdges, (edge) => (edge.blocked ? this.blockedLayer : this.edgeLayer), this.edgeEls, (edge) => this.edgeEl(edge));
    const nodes = sync(seen.nodes, this.drawnNodes, () => this.nodeLayer, this.nodeEls, (node) => this.nodeEl(node));
    if (edges || nodes) {
      this.mark();
      this.entering = false;
    }
  }

  private resized(): void {
    if (this.mode !== 'graph' || !this.stage.isConnected) {
      return;
    }
    const box = this.stage.getBoundingClientRect();
    if (box.width === 0 || box.height === 0) {
      return;
    }
    this.size = { width: box.width, height: box.height };
    if (!this.fittedOnce) {
      this.fittedOnce = true;
      // The layers suit the window the map is first seen through. Later it keeps its shape:
      // a picture that rearranged itself while its frame is dragged could not be followed.
      if (this.shape?.width !== box.width || this.shape.height !== box.height) {
        this.shape = { width: box.width, height: box.height };
        this.relay();
      }
      this.moveTo(this.startView(), true);
    } else {
      this.drawVisible();
    }
  }

  private fitView(): View {
    const laid = this.laid;
    if (laid === undefined) {
      return { x: 0, y: 0, k: 1 };
    }
    const [padX, padTop, padBottom] = [32, 60, 28];
    const tall = Math.max(laid.height, NODE_HEIGHT);
    const k = Math.max(MIN_SCALE, Math.min(1.1, (this.size.width - padX * 2) / laid.width, (this.size.height - padTop - padBottom) / tall));
    const [w, hgt] = [this.size.width / k, this.size.height / k];
    return { k, x: laid.left - (w - laid.width) / 2, y: laid.top - padTop / k - Math.max(0, hgt - tall - (padTop + padBottom) / k) / 2 };
  }

  /**
   * Where a map is first looked at. Whole, if its names can then still be read; otherwise at
   * a size at which they can, from the repository one stands in. The button shows it whole.
   */
  private startView(): View {
    const whole = this.fitView();
    const laid = this.laid;
    if (laid === undefined || whole.k >= READABLE) {
      return whole;
    }
    // Too large to read whole. What the map is about is what crosses the border to the
    // internet, so that end of it is where one starts; the button shows everything. Where a
    // little less size brings the repository one stands in into the same view, it is taken.
    const home = laid.nodes.find((node) => node.id === this.home()?.id);
    const reach = laid.borderX + BEYOND - (home?.x ?? laid.left) + 24;
    const k = Math.max(SMALLEST_START, Math.min(READABLE, this.size.width / reach));
    const [w, hgt] = [this.size.width / k, this.size.height / k];
    const tall = Math.max(laid.height, NODE_HEIGHT);
    const [padTop, padBottom] = [60 / k, 28 / k];
    const middle = home === undefined ? laid.top + laid.height / 2 : home.y + NODE_HEIGHT / 2;
    return this.bounded({
      k,
      x: Math.max(laid.left - 24 / k, laid.borderX + BEYOND - w),
      // A map that is flat enough stands in the middle; a tall one starts at the height of this repository.
      y: tall + padTop + padBottom <= hgt ? laid.top - padTop - (hgt - tall - padTop - padBottom) / 2 : Math.max(laid.top - padTop, Math.min(laid.top + tall + padBottom - hgt, middle - hgt / 2)),
    });
  }

  /** Marks the connections of what the pointer rests on, and lifts them above the others. */
  private point(id: string | undefined): void {
    if (id === this.pointed) {
      return;
    }
    this.pointed = id;
    for (const edge of this.laid?.edges ?? []) {
      const element = this.edgeEls.get(edge.id);
      if (element === undefined || !this.drawnEdges.has(edge.id)) {
        continue;
      }
      const near = id !== undefined && (edge.from === id || edge.to === id);
      if (near && !element.classList.contains('near')) {
        element.parentNode?.appendChild(element);
      }
      element.classList.toggle('near', near);
    }
    this.drawCaption();
  }

  private fit(atOnce = false): void {
    this.moveTo(this.fitView(), atOnce);
  }

  /** Keeps the picture from being pushed out of its frame: some of it always stays in sight. */
  private bounded(view: View): View {
    const laid = this.laid;
    if (laid === undefined) {
      return view;
    }
    const k = Math.max(MIN_SCALE, Math.min(MAX_SCALE, view.k));
    const [w, hgt] = [this.size.width / k, this.size.height / k];
    const stay = Math.min(120 / k, laid.width / 2);
    return {
      k,
      x: Math.max(laid.left - w + stay, Math.min(laid.left + laid.width - stay, view.x)),
      y: Math.max(laid.top - hgt + stay, Math.min(laid.top + Math.max(laid.height, NODE_HEIGHT) - Math.min(stay, NODE_HEIGHT / 2), view.y)),
    };
  }

  private moveTo(to: View, atOnce = false): void {
    const goal = this.bounded(to);
    if (atOnce || still()) {
      Object.assign(this.view, goal);
      this.goal = undefined;
      this.speed = { x: 0, y: 0, k: 0 };
      this.drawVisible();
      return;
    }
    this.goal = goal;
    if (this.frame === 0) {
      this.last = 0;
      this.frame = requestAnimationFrame((time) => this.step(time));
    }
  }

  /** One step of the spring. The loop ends as soon as the picture is where it should be. */
  private step(time: number): void {
    this.frame = 0;
    const goal = this.goal;
    if (goal === undefined) {
      return;
    }
    const dt = Math.min(0.032, this.last === 0 ? 0.016 : (time - this.last) / 1000);
    this.last = time;
    let moving = false;
    for (const axis of ['x', 'y', 'k'] as const) {
      // The scale is small in numbers, so it is weighed as if it were a distance on screen.
      const unit = axis === 'k' ? 600 : this.view.k;
      const force = (goal[axis] - this.view[axis]) * SPRING.stiffness - this.speed[axis] * SPRING.damping;
      this.speed[axis] += force * dt;
      this.view[axis] += this.speed[axis] * dt;
      if (Math.abs(goal[axis] - this.view[axis]) * unit > 0.4 || Math.abs(this.speed[axis]) * unit > 4) {
        moving = true;
      }
    }
    if (!moving) {
      Object.assign(this.view, goal);
      this.speed = { x: 0, y: 0, k: 0 };
      this.goal = undefined;
    }
    this.drawVisible();
    if (moving) {
      this.frame = requestAnimationFrame((next) => this.step(next));
    }
  }

  private zoomBy(factor: number, at?: { x: number; y: number }, atOnce = false): void {
    const from = atOnce ? this.view : (this.goal ?? this.view);
    const k = Math.max(MIN_SCALE, Math.min(MAX_SCALE, from.k * factor));
    const point = at ?? { x: this.size.width / 2, y: this.size.height / 2 };
    // The point under the pointer stays where it is while everything around it grows.
    const [wx, wy] = [from.x + point.x / from.k, from.y + point.y / from.k];
    this.moveTo({ k, x: wx - point.x / k, y: wy - point.y / k }, atOnce);
  }

  private centreOn(id: string): void {
    const placed = this.laid?.nodes.find((node) => node.id === id);
    if (placed === undefined || this.mode !== 'graph') {
      return;
    }
    const k = Math.max(this.view.k, 0.7);
    const [w, hgt] = [this.size.width / k, this.size.height / k];
    const inSight = placed.x >= this.view.x && placed.x + NODE_WIDTH <= this.view.x + this.size.width / this.view.k && placed.y >= this.view.y && placed.y + NODE_HEIGHT <= this.view.y + this.size.height / this.view.k;
    if (!inSight || this.view.k < 0.7) {
      this.moveTo({ k, x: placed.x + NODE_WIDTH / 2 - w / 2, y: placed.y + NODE_HEIGHT / 2 - hgt / 2 });
    } else {
      this.drawVisible();
    }
  }

  private wirePointer(): void {
    let drag: { id: number; x: number; y: number; moved: boolean } | undefined;
    this.stage.addEventListener('pointerdown', (event) => {
      if (event.button === 0) {
        drag = { id: event.pointerId, x: event.clientX, y: event.clientY, moved: false };
      }
    });
    this.stage.addEventListener('pointermove', (event) => {
      if (drag?.id !== event.pointerId) {
        return;
      }
      const [dx, dy] = [event.clientX - drag.x, event.clientY - drag.y];
      if (!drag.moved && Math.hypot(dx, dy) < 4) {
        return;
      }
      if (!drag.moved) {
        drag.moved = true;
        this.stage.setPointerCapture(event.pointerId);
        this.stage.classList.add('dragging');
      }
      drag.x = event.clientX;
      drag.y = event.clientY;
      // The picture follows the hand directly; a spring would only run after it.
      const from = this.view;
      this.moveTo({ k: from.k, x: from.x - dx / from.k, y: from.y - dy / from.k }, true);
    });
    const end = (event: PointerEvent): void => {
      if (drag?.id !== event.pointerId) {
        return;
      }
      const moved = drag.moved;
      drag = undefined;
      this.stage.classList.remove('dragging');
      if (moved || event.type === 'pointercancel') {
        return;
      }
      const hit = event.target instanceof Element ? event.target.closest<SVGGElement>('.node') : null;
      const id = hit?.dataset['id'];
      if (id === undefined) {
        this.select(undefined);
      } else if (id.startsWith('group:')) {
        this.unfold(id.slice('group:'.length));
      } else {
        this.select(id);
      }
    };
    this.stage.addEventListener('pointerup', end);
    this.stage.addEventListener('pointercancel', end);
    this.stage.addEventListener(
      'wheel',
      (event) => {
        event.preventDefault();
        const box = this.stage.getBoundingClientRect();
        this.zoomBy(Math.exp(-event.deltaY * (event.ctrlKey ? 0.01 : 0.0018)), { x: event.clientX - box.left, y: event.clientY - box.top }, true);
      },
      { passive: false },
    );
  }

  private key(event: KeyboardEvent): void {
    const laid = this.laid;
    if (laid === undefined || event.ctrlKey || event.metaKey || event.altKey) {
      return;
    }
    const step: Readonly<Record<string, readonly [number, number]>> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
    const way = step[event.key];
    if (way !== undefined) {
      event.preventDefault();
      const current = laid.nodes.find((node) => node.id === this.selected);
      if (current === undefined) {
        const first = laid.nodes.find((node) => node.id === this.home()?.id) ?? laid.nodes[0];
        return this.select(first?.id, true);
      }
      // The nearest entry in that direction, where being off to the side counts more.
      let best: { id: string; cost: number } | undefined;
      for (const node of laid.nodes) {
        const [dx, dy] = [node.x - current.x, node.y - current.y];
        const along = dx * way[0] + dy * way[1];
        if (node.id === current.id || along <= 0) {
          continue;
        }
        const cost = along + 2.5 * Math.abs(dx * way[1] + dy * way[0]);
        if (best === undefined || cost < best.cost) {
          best = { id: node.id, cost };
        }
      }
      if (best !== undefined) {
        this.select(best.id, true);
      }
      return;
    }
    switch (event.key) {
      case '+':
      case '=':
        event.preventDefault();
        return this.zoomBy(1.4);
      case '-':
        event.preventDefault();
        return this.zoomBy(1 / 1.4);
      case '0':
        event.preventDefault();
        return this.fit();
      case 'Escape':
        if (this.selected !== undefined) {
          event.preventDefault();
          this.select(undefined);
        }
        return;
      case 'Enter':
      case ' ': {
        event.preventDefault();
        const id = this.selected;
        if (id?.startsWith('group:') === true) {
          return this.unfold(id.slice('group:'.length));
        }
        if (id !== undefined && this.hasInside(id)) {
          return this.enter(id);
        }
        const first = this.data?.edges.find((edge) => (edge.from === id || edge.to === id) && edge.places.length > 0)?.places[0];
        if (first !== undefined) {
          this.shell.open(first);
        }
        return;
      }
      case '/':
        event.preventDefault();
        return this.search.focus();
    }
  }

  // ----- picking, folding, searching -----

  private unfold(key: string, folded = false): void {
    this.folded.set(key, folded);
    if (this.selected?.startsWith('group:') === true) {
      this.selected = undefined;
    }
    this.relay();
    this.fit();
    this.drawList();
    this.drawReadout();
  }

  /** Picks an entry: it and what depends on it light up, and the words beside it follow. */
  private select(id: string | undefined, centre = false): void {
    this.selected = id;
    if (id !== undefined && this.byId.has(id) && this.laid?.nodes.some((node) => node.id === id) !== true) {
      // It is inside a folded group, and is taken out of it so that it can be seen.
      this.relay();
    } else if (id !== undefined && this.told && !this.inSight(id)) {
      this.drawScene();
    }
    this.mark();
    this.drawReadout();
    this.drawCaption();
    this.drawStory();
    this.drawList();
    if (id !== undefined && centre && this.mode === 'world') {
      this.world.reveal(id);
    } else if (id !== undefined && centre && this.mode === 'picture') {
      (this.scope === 'repository' ? this.worksView : this.linesView).reveal(id);
    } else if (id !== undefined && centre) {
      this.centreOn(id);
    } else {
      this.drawVisible();
    }
  }

  private hits(): string[] {
    if (this.query === '') {
      return [];
    }
    const nodes = (this.data?.nodes ?? []).filter((node) => `${node.label} ${node.detail ?? ''} ${node.version ?? ''}`.toLowerCase().includes(this.query)).map((node) => node.id);
    // Jobs and environments are no entries of the map, and are found all the same.
    const parts = [...(this.works?.parts.values() ?? [])].filter((part) => (part.kind === 'job' || part.kind === 'environment') && `${part.title} ${part.sub} ${part.job?.does.join(' ') ?? ''}`.toLowerCase().includes(this.query)).map((part) => part.id);
    return [...nodes, ...parts];
  }

  // ----- the picture that tells it: works, or lines -----

  /** Whether the id names something that can be picked: an entry of the map, a job, an environment. */
  private knows(id: string): boolean {
    return this.byId.has(id) || this.works?.parts.has(id) === true;
  }

  private inSight(id: string): boolean {
    return this.scope === 'repository' ? this.worksLaid?.boxes.some((box) => box.id === id) === true || this.worksLaid?.labels.some((label) => label.id === id) === true : this.linesLaid?.rows.some((row) => row.line.id === id) === true || this.linesLaid?.columns.some((column) => column.id === id) === true;
  }

  private focusPicture(): void {
    if (this.mode === 'world') {
      return this.world.focus();
    }
    (this.mode === 'graph' ? this.stage : this.scope === 'repository' ? this.worksView.element : this.linesView.element).focus({ preventScroll: true });
  }

  private foldScene(key: string): void {
    if (this.opened.has(key)) {
      this.opened.delete(key);
    } else {
      this.opened.add(key);
    }
    this.drawScene();
  }

  /**
   * Lays the picture out and draws it: after an answer, a fold, or when something out of sight
   * is picked. With `fit`, the works are fitted into the room they have: after an answer, and
   * when that room changes.
   */
  private drawScene(fit = false): void {
    const keep = new Set<string>(this.selected === undefined ? [] : [this.selected]);
    if (this.works !== undefined) {
      const works = this.works;
      const jobs = works.stages.reduce((sum, stage) => sum + stage.jobs.length, 0);
      const extra = (part: WorksPart): Extra => {
        const planned = part.node === undefined ? undefined : this.over?.byStack.get(part.node.id);
        const short = planned === undefined ? '' : changed(planned.plan) === 0 ? (planned.plan.complete && planned.plan.source !== 'counts' ? '=' : '?') : countsShort(planned.plan.counts);
        return {
          ...(planned === undefined ? {} : { badge: { text: short, tone: planTone(planned.plan), title: changed(planned.plan) === 0 ? 'the plan changes nothing here' : `the plan: ${tallyWords(planned.plan.counts)}${planned.plan.dangers > 0 ? ', data would be lost' : ''}` } }),
          ...(part.node !== undefined && this.hasInside(part.node.id) ? { deep: true } : {}),
        };
      };
      const holds = `${plural(jobs, 'job')}, ${plural(works.blocks.length, 'building block')}, ${plural(works.stores.reduce((sum, store) => sum + store.used.length + store.built.length, 0), 'image')}`;
      if (this.mode === 'world') {
        // The same works, with as much folded away as so many things need, on water.
        delete this.body.dataset['wide'];
        const laid = worksLayout(works, { open: this.opened, keep, dense: worldDense(works) });
        this.worksLaid = laid;
        if (this.world.element.isConnected) {
          this.world.draw(works, laid, extra, `The world of this repository: ${holds}. Arrow keys move between them, N goes through all of them one after the other, Enter goes inside, Escape lets go, Tab leads to what is folded away. Shift with an arrow key turns and tilts the world, plus and minus come nearer and go farther, 0 shows everything. The works and the list show the same.`);
        }
        this.markScene();
        return;
      }
      const draw = (fitting: boolean): void =>
        this.worksView.draw(
          (dense) => worksLayout(works, { open: this.opened, keep, dense }),
          extra,
          `The works of this repository: ${holds}. Arrow keys move between them, Enter opens or goes inside, Escape lets go, plus and minus make it larger and smaller, 0 shows everything. The list shows the same.`,
          fitting,
        );
      // In a wide window, what is told about a part stands beside the picture. Where the works
      // need that width to be read, they get it, and what is told stands below them.
      if (fit) {
        delete this.body.dataset['wide'];
      }
      draw(fit);
      if (fit && this.worksView.cramped && getComputedStyle(this.body).display === 'grid') {
        this.body.dataset['wide'] = 'yes';
        draw(true);
      }
      this.worksLaid = this.worksView.layout;
    } else if (this.lines !== undefined) {
      const home = this.home()?.id;
      this.linesLaid = linesLayout(this.lines, { open: this.opened, keep, ...(home === undefined ? {} : { home }) });
      this.linesView.draw(this.linesLaid, this.lines, `${plural(this.lines.lines.length, 'line')} through ${plural(this.lines.repos.length, 'repository', 'repositories')}. Up and down move between the lines, left and right between the repositories. The list shows the same.`, home);
    }
    this.markScene();
  }

  private scenePath(): Set<string> {
    const id = this.selected;
    return id === undefined ? new Set() : this.works !== undefined ? worksPath(this.works, id) : this.lines !== undefined ? linesPath(this.lines, id) : new Set();
  }

  private markScene(): void {
    const marked = { selected: this.selected, path: this.scenePath(), hits: new Set(this.hits()), searching: this.query !== '', env: this.env };
    if (this.works !== undefined && this.mode === 'world') {
      this.world.mark(marked);
    } else if (this.works !== undefined) {
      this.worksView.mark(marked);
    } else if (this.lines !== undefined) {
      this.linesView.mark(marked);
    }
  }

  /** Enter or a double click: into a stack, or to the file that says it. */
  private open(id: string): void {
    if (this.hasInside(id)) {
      return this.enter(id);
    }
    const part = this.works?.parts.get(id);
    const place = part?.job?.place ?? this.data?.edges.find((edge) => (edge.from === id || edge.to === id) && edge.places.length > 0)?.places[0] ?? this.byId.get(id)?.place;
    if (place !== undefined) {
      this.shell.open(place);
    }
  }

  /**
   * The line above the picture: what is picked, in a sentence, and what can be done with it.
   * With nothing picked, the questions the picture can answer.
   */
  private drawStory(): void {
    if (!this.told || this.inside.isOpen) {
      return;
    }
    const id = this.selected;
    const words = id === undefined ? undefined : this.works !== undefined ? worksWords(this.works, id) : this.lines !== undefined ? linesWords(this.lines, id) : undefined;
    const asks = this.works !== undefined ? worksAsks(this.works) : this.lines !== undefined ? linesAsks(this.lines) : [];
    if (!this.storyDrawn.changed(id, words, asks, this.scope)) {
      return;
    }
    if (id === undefined || words === undefined) {
      set(
        this.story,
        h('span', { class: 'muted story-rest' }, this.scope === 'repository' ? (asks.length > 0 ? 'Pick a part, or ask:' : 'Pick a part, and only its way stays.') : 'Pick a line or a repository, and only what belongs to it stays.'),
        asks.length > 0 && h('span', { class: 'story-asks' }, ...asks.map((ask) => button(ask.text, { class: 'secondary small story-ask' }, () => this.select(ask.id, true)))),
      );
      return;
    }
    const part = this.works?.parts.get(id);
    const place = part?.job?.place ?? part?.node?.place;
    set(
      this.story,
      h('div', { class: 'story-said' }, h('strong', {}, exact(words.title)), h('span', {}, exact(words.text))),
      h(
        'span',
        { class: 'story-ways' },
        this.hasInside(id) && button('Look Inside', { class: 'link', title: 'Its groups and resources. Enter or a double click does the same.' }, () => this.enter(id)),
        place !== undefined && button('Open the File', { class: 'link' }, () => this.shell.open(place)),
        button('Details', { class: 'link', title: 'Show what is told about it' }, () => this.readout.scrollIntoView({ behavior: still() ? 'auto' : 'smooth', block: 'nearest' })),
        button('Show Everything', { class: 'quiet small', title: 'Let go of what is picked. Escape does the same.' }, () => this.select(undefined)),
      ),
    );
  }

  private partButton(id: string): HTMLElement {
    if (this.byId.has(id)) {
      return this.nodeButton(id);
    }
    const part = this.works?.parts.get(id);
    return button(part?.title ?? id, { class: 'link map-jump' }, () => this.select(id, true), icon(part?.kind === 'job' ? 'play' : 'server'), h('span', {}, exact(part?.title ?? id)));
  }

  /** What is said about a job or an environment, which are no entries of the map. */
  private describePart(part: WorksPart): HTMLElement[] {
    const works = this.works;
    if (works === undefined) {
      return [];
    }
    const words = worksWords(works, part.id);
    const verbs: Readonly<Record<JobLink['how'], string>> = { from: 'written in', image: 'runs in', service: 'runs beside', base: 'builds on', builds: 'builds', pushes: 'pushes', installs: 'installs', deploys: 'delivers to', plans: 'only plans for', starts: 'starts a pipeline in' };
    const job: WorksJob | undefined = part.job;
    if (job !== undefined) {
      const stage = works.stages.find((one) => one.jobs.some((other) => other.id === part.id))?.name;
      return [
        h('header', { class: 'readout-head' }, icon('play'), h('h3', {}, exact(job.name))),
        h('p', { class: 'readout-facts' }, h('span', {}, stage === undefined ? 'Job' : `Job in the stage ${stage}`), job.manual && h('span', {}, 'started by a click'), job.place !== undefined && placeLink(this.shell, job.place)),
        h('p', {}, exact(words?.text ?? '')),
        ...(job.links.length === 0
          ? []
          : [
              h('h4', {}, `Has to do with ${job.links.length}`),
              h(
                'ul',
                { class: 'readout-edges' },
                ...job.links.map((link) =>
                  h(
                    'li',
                    { class: link.blocked === true ? 'blocked' : '' },
                    h('span', { class: 'muted' }, verbs[link.how]),
                    this.partButton(link.to),
                    link.label !== undefined && h('code', {}, exact(link.label)),
                    link.certainty === 'guessed' && h('span', { class: 'certainty guessed' }, icon('question'), h('span', {}, 'A guess')),
                    link.blocked === true && h('span', { class: 'state err' }, icon('noEntry'), h('span', {}, 'Blocked: jobs here do not reach it')),
                    link.place !== undefined && placeLink(this.shell, link.place),
                  ),
                ),
              ),
            ]),
        ...(job.environment === undefined ? [] : [h('p', {}, h('span', { class: 'muted' }, 'Delivers to '), this.partButton(environmentId(job.environment)))]),
        ...(job.plans === undefined ? [] : [h('p', {}, h('span', { class: 'muted' }, 'Plans for '), exact(job.plans), h('span', { class: 'muted' }, ': nothing is delivered'))]),
        ...(job.needs.length === 0 ? [] : [h('p', {}, h('span', { class: 'muted' }, 'Waits for '), ...job.needs.flatMap((name, index) => [index > 0 && ', ', works.parts.has(jobId(name)) ? this.partButton(jobId(name)) : exact(name)]))]),
        ...(job.artifacts.length === 0 ? [] : [h('p', {}, h('span', { class: 'muted' }, 'Hands on '), ...job.artifacts.slice(0, 8).flatMap((path, index) => [index > 0 && ', ', h('code', {}, exact(path))]))]),
      ];
    }
    const near = works.ways.filter((way) => way.to === part.id || way.from === part.id).map((way) => (way.to === part.id ? way.from : way.to));
    return [
      h('header', { class: 'readout-head' }, icon('server'), h('h3', {}, exact(part.title))),
      h('p', { class: 'readout-facts' }, h('span', {}, part.kind === 'environment' ? 'Environment' : part.sub)),
      h('p', {}, exact(words?.text ?? '')),
      ...(near.length === 0 ? [] : [h('ul', { class: 'readout-edges' }, ...[...new Set(near)].map((id) => h('li', {}, this.partButton(id))))]),
    ];
  }

  /** Sets what is lit, dimmed and found on everything that is drawn. */
  private mark(): void {
    const laid = this.laid;
    if (laid === undefined) {
      return;
    }
    this.markScene();
    const selected = this.selected;
    const all = selected === undefined ? new Set<string>() : this.web.dependents(selected);
    // On a map of some size, everything that depends on a thing through others is most of
    // the map. Lit are those that use it themselves; the rest is a pale hint, until asked for.
    const near = selected === undefined || this.showsAll() ? all : this.web.users(selected);
    const lit = near;
    const used = selected === undefined ? new Set<string>() : this.web.uses(selected);
    const hits = new Set(this.hits());
    // A folded group counts as found when something in it is.
    for (const id of [...hits]) {
      const node = this.byId.get(id);
      if (node !== undefined) {
        hits.add(`group:${groupOf(node).key}`);
      }
    }
    const from = laid.nodes.find((node) => node.id === selected);
    this.canvas.classList.toggle('has-focus', selected !== undefined);
    this.canvas.classList.toggle('has-query', this.query !== '');
    this.canvas.classList.toggle('has-env', this.env !== undefined);
    if (selected === undefined) {
      this.stage.removeAttribute('aria-activedescendant');
    }
    for (const placed of laid.nodes) {
      const element = this.nodeEls.get(placed.id);
      if (element === undefined) {
        continue;
      }
      element.classList.toggle('sel', placed.id === selected);
      element.classList.toggle('lit', lit.has(placed.id));
      element.classList.toggle('via', all.has(placed.id) && !lit.has(placed.id));
      element.classList.toggle('used', used.has(placed.id));
      element.classList.toggle('hit', hits.has(placed.id));
      // A stack for another environment steps back; what is shared by all stays.
      const stackEnvs = placed.node?.environments ?? [];
      element.classList.toggle('off-env', this.env !== undefined && placed.node?.kind === 'stack' && stackEnvs.length > 0 && !stackEnvs.includes(this.env));
      // The light spreads from what was picked: further away, a moment later.
      element.style.transitionDelay = from === undefined || still() ? '0ms' : `${Math.abs(placed.layer - from.layer) * 45}ms`;
      if (placed.id === selected) {
        this.stage.setAttribute('aria-activedescendant', element.id);
      }
    }
    for (const edge of laid.edges) {
      const element = this.edgeEls.get(edge.id);
      if (element === undefined) {
        continue;
      }
      const depends = selected !== undefined && all.has(edge.from) && (all.has(edge.to) || edge.to === selected);
      const strong = depends && lit.has(edge.from) && (lit.has(edge.to) || edge.to === selected) && (near === all || edge.to === selected);
      element.classList.toggle('lit', strong);
      element.classList.toggle('via', depends && !strong);
      element.classList.toggle('used', edge.from === selected);
    }
    const count = this.hits().length;
    this.found.textContent = this.query === '' ? '' : count === 0 ? 'Nothing found' : `${count} found`;
  }

  /** Whether all that depends on what is picked is lit alike: on a small map, and where asked for. */
  private showsAll(): boolean {
    return this.everything || (this.laid?.nodes.length ?? 0) <= SMALL_MAP;
  }

  // ----- the words beside the picture -----

  private nodeButton(id: string): HTMLElement {
    const node = this.byId.get(id);
    return button(node?.label ?? id, { class: 'link map-jump' }, () => this.select(id, true), icon(KIND_SIGN[node?.kind ?? 'repository']), h('span', {}, exact(node?.label ?? id)));
  }

  private edgeWords(edge: MapEdge): string {
    const parts = [edge.label, edge.pin === 'moving' ? 'moves without a change here' : edge.pin === 'pinned' ? 'pinned' : undefined, edge.certainty === 'guessed' ? 'a guess' : undefined].filter((part): part is string => part !== undefined && part !== '');
    return parts.join(' \u00b7 ');
  }

  /** What is said about one node, in the readout and in the list alike. */
  private describe(node: MapNode): HTMLElement[] {
    const edges = this.data?.edges ?? [];
    const out = edges.filter((edge) => edge.from === node.id);
    const direct = edges.filter((edge) => edge.to === node.id);
    const all = reach(edges).dependents(node.id);
    const slot = h('div', { class: 'change-slot' });
    const folder = node.folder;
    const edgeRow = (edge: MapEdge, other: string, verb: string): HTMLElement =>
      h(
        'li',
        { class: edge.blocked === true ? 'blocked' : '' },
        h('span', { class: 'muted' }, verb),
        this.nodeButton(other),
        this.edgeWords(edge) !== '' && h('span', { class: 'muted' }, this.edgeWords(edge)),
        edge.blocked === true && h('span', { class: 'state err' }, icon('noEntry'), h('span', {}, 'Blocked: jobs here do not reach it')),
        ...edge.places.slice(0, 3).map((at) => placeLink(this.shell, at)),
      );
    const rest = all.size - Math.min(direct.length, 40);
    // In the picture, what depends on it through others is only hinted at where that is much.
    const drawn = this.selected === node.id && this.mode === 'graph' && (this.laid?.nodes.length ?? 0) > SMALL_MAP ? this.web.dependents(node.id).size - this.web.users(node.id).size : 0;
    const everything = toggle(this.everything, 'Show everything that depends on it', (on) => {
      this.everything = on;
      this.mark();
    });
    return [
      h('header', { class: 'readout-head' }, icon(KIND_SIGN[node.kind]), h('h3', {}, exact(node.label))),
      h('p', { class: 'readout-facts' }, h('span', {}, node.kind === 'repository' && node.repositoryKind !== undefined && node.repositoryKind !== 'unknown' ? `Repository, ${node.repositoryKind}` : KIND_WORD[node.kind]), node.version !== undefined && h('code', {}, exact(node.version)), certaintyMark(node.certainty)),
      ...(node.detail === undefined ? [] : [h('p', {}, exact(node.detail))]),
      ...this.describeTerraform(node),
      ...(installable(node, this.home())
        ? [h('div', { class: 'form-actions readout-ways' }, button('Use It in a Repository\u2026', { class: 'secondary with-icon', title: 'Shows what it needs and who uses it. Nothing is changed before you have read what would happen.' }, () => this.openInstall(node), icon('plus'), 'Use It in a Repository\u2026'))]
        : []),
      ...(folder === undefined || node.id === this.home()?.id ? [] : [h('p', { class: 'muted' }, 'On this machine. ', button('Open in a New Window', { class: 'link' }, () => this.shell.open({ path: folder })))]),
      ...(node.findings.length === 0 ? [] : [h('ul', { class: 'findings-list' }, ...node.findings.map((finding) => findingRow(this.shell, finding, () => slot))), slot]),
      ...(out.length === 0 ? [] : [h('h4', {}, `Takes from ${out.length}`), h('ul', { class: 'readout-edges' }, ...out.map((edge) => edgeRow(edge, edge.to, VERB[edge.kind])))]),
      ...(direct.length === 0
        ? [h('p', { class: 'muted' }, node.kind === 'internet' ? 'Outside your network.' : 'Nothing on this map depends on it.')]
        : [
            h('h4', {}, `${plural(all.size, 'entry depends', 'entries depend')} on it`),
            h('ul', { class: 'readout-edges' }, ...direct.slice(0, 40).map((edge) => edgeRow(edge, edge.from, 'used by'))),
            ...(rest > 0 ? [h('p', { class: 'muted' }, drawn > 0 ? `${rest} more, directly or through others.` : `${rest} more, directly or through others. They are lit in the picture.`)] : []),
            ...(drawn > 0 ? [h('label', { class: 'map-all' }, everything, h('span', {}, 'Show everything that depends on it'), h('span', { class: 'muted' }, 'Otherwise only what uses it itself is lit, and the rest stays pale.'))] : []),
          ]),
    ];
  }

  /** What is said about a stack or module of Terraform beyond what every entry has. */
  private describeTerraform(node: MapNode): HTMLElement[] {
    if (node.kind !== 'stack' && node.kind !== 'module') {
      return [];
    }
    const environments = node.environments ?? [];
    const planned = this.over?.byStack.get(node.id);
    const place = node.place;
    return [
      h('p', { class: 'muted' }, node.kind === 'stack' ? 'A folder Terraform is run in. It builds what its files describe and remembers it in a state.' : 'A building block of Terraform. Stacks call it, and every call builds its resources once more.'),
      ...(environments.length === 0 && node.resources === undefined
        ? []
        : [
            h(
              'p',
              { class: 'readout-facts' },
              ...environments.map((name) => h('span', { class: `env-chip${soundsLikeProduction(name) ? ' prod' : ''}` }, soundsLikeProduction(name) && icon('problem'), exact(name), soundsLikeProduction(name) && h('span', { class: 'visually-hidden' }, ', production by its name'))),
              node.resources !== undefined && h('span', {}, plural(node.resources, 'resource')),
              place !== undefined && placeLink(this.shell, place),
            ),
          ]),
      ...(planned === undefined
        ? []
        : [
            h(
              'div',
              { class: `readout-plan ${planTone(planned.plan)}` },
              h('p', {}, icon('layers'), h('span', {}, h('strong', {}, `${planned.plan.job.name}: `), planSentence(planned.plan))),
              h('p', { class: 'muted' }, planned.laid.certainty === 'guessed' ? `Matched by its name: a guess. ${laidWords(planned.laid, planned.plan)}` : laidWords(planned.laid, planned.plan)),
              button('Read the Plan', { class: 'link' }, () => this.shell.go('pipeline', { kind: 'plan', of: { job: planned.plan.job.id } })),
            ),
          ]),
      h('div', { class: 'form-actions readout-ways' }, button('Look Inside', { class: 'secondary with-icon', title: 'Its groups and resources. Enter or a double click on the box does the same.' }, () => this.enter(node.id), icon('fit'), 'Look Inside')),
    ];
  }

  private openInstall(node: MapNode): void {
    this.install.open(node);
    this.frameIn();
  }

  private drawReadout(): void {
    const map = this.data;
    const laid = this.laid;
    if (map === undefined || laid === undefined) {
      return;
    }
    if (this.inside.isOpen) {
      set(this.readout, ...this.inside.describe());
      return;
    }
    const selected = this.selected === undefined ? undefined : this.byId.get(this.selected);
    const foot = h('p', { class: 'readout-foot' }, button('Back to the overview', { class: 'link' }, () => this.select(undefined)));
    if (selected !== undefined && this.mode !== 'list') {
      set(this.readout, ...this.describe(selected), foot);
      return;
    }
    const part = this.selected === undefined ? undefined : this.works?.parts.get(this.selected);
    if (part !== undefined && selected === undefined && this.mode !== 'list') {
      set(this.readout, ...this.describePart(part), foot);
      return;
    }
    const slot = h('div', { class: 'change-slot' });
    const errors = map.findings.filter((finding) => finding.severity === 'error').length;
    const blocked = map.edges.filter((edge) => edge.blocked === true).length;
    set(this.readout, 
      h('header', { class: 'readout-head' }, icon('graph'), h('h3', {}, map.scope === 'folder' ? 'Everything in this folder' : 'This repository')),
      h(
        'p',
        { class: 'readout-facts' },
        h('span', {}, `${plural(map.nodes.length, 'entry', 'entries')}, ${plural(map.edges.length, 'connection')}`),
        blocked > 0 && h('span', { class: 'state err' }, icon('noEntry'), h('span', {}, `${blocked} blocked`)),
        errors === 0 && blocked === 0 && map.nodes.length > 1 && h('span', { class: 'state ok' }, icon('check'), h('span', {}, 'Nothing will fail')),
      ),
      this.stacksLine(),
      map.nodes.length <= 1 && nothing('graph', 'Nothing is connected yet.', h('p', { class: 'muted' }, 'Once a pipeline file names a component, an image or another repository, it appears here.')),
      map.findings.length > 0 && h('ul', { class: 'findings-list' }, ...map.findings.map((finding) => findingRow(this.shell, finding, () => slot))),
      slot,
      this.mode === 'graph' &&
        laid.groups.length > 0 &&
        h(
          'div',
          { class: 'readout-groups' },
          h('h4', {}, 'Groups'),
          h(
            'ul',
            {},
            ...laid.groups.map((group) =>
              h(
                'li',
                {},
                button(`${group.folded ? 'Unfold' : 'Fold'} ${group.label}`, { class: 'link map-jump', 'aria-expanded': String(!group.folded) }, () => this.unfold(group.key, !group.folded), icon(group.folded ? 'chevron' : 'down'), h('span', {}, exact(group.label))),
                h('span', { class: 'muted' }, String(group.count)),
              ),
            ),
          ),
        ),
    );
  }

  /** What Terraform looks after on this map, in one line. */
  private stacksLine(): HTMLElement | false {
    const stacks = (this.data?.nodes ?? []).filter((node) => node.kind === 'stack');
    if (stacks.length === 0) {
      return false;
    }
    const resources = stacks.reduce((sum, node) => sum + (node.resources ?? 0), 0);
    const environments = this.environments();
    return h(
      'p',
      { class: 'readout-terraform' },
      icon('cloud'),
      h('span', {}, `Terraform: ${plural(stacks.length, 'stack')} with ${plural(resources, 'resource')}${environments.length > 0 ? ` for ${environments.join(', ')}` : ''}. `, h('span', { class: 'muted' }, 'Pick a stack and look inside to see what it builds.')),
    );
  }

  // ----- the list -----

  private drawList(): void {
    const map = this.data;
    if (map === undefined || this.mode !== 'list') {
      return;
    }
    const hits = new Set(this.hits());
    const env = this.env;
    const inEnv = (node: MapNode): boolean => env === undefined || node.kind !== 'stack' || (node.environments ?? []).length === 0 || (node.environments ?? []).includes(env);
    const wanted = (this.query === '' ? map.nodes : map.nodes.filter((node) => hits.has(node.id))).filter(inEnv);
    const users = new Map<string, number>();
    const taken = new Map<string, number>();
    for (const edge of map.edges) {
      users.set(edge.to, (users.get(edge.to) ?? 0) + 1);
      taken.set(edge.from, (taken.get(edge.from) ?? 0) + 1);
    }
    const groups = new Map<string, { label: string; nodes: MapNode[] }>();
    for (const node of wanted) {
      const { key, label } = groupOf(node);
      const group = groups.get(key) ?? { label, nodes: [] };
      group.nodes.push(node);
      groups.set(key, group);
    }
    // The jobs of the pipeline are no entries of the map: they have a group of their own.
    const jobs = [...(this.works?.parts.values() ?? [])].filter((part) => part.kind === 'job' && (this.query === '' || hits.has(part.id)));
    if (wanted.length + jobs.length === 0) {
      set(this.listing, nothing('search', 'Nothing on the map matches this.'));
      return;
    }
    const jobRow = (part: WorksPart): HTMLElement => {
      const open = part.id === this.selected;
      const row = button(
        part.title,
        { class: 'list-row', 'aria-expanded': String(open) },
        () => this.select(open ? undefined : part.id),
        icon('play'),
        h('span', { class: 'list-name' }, exact(part.title)),
        h('span', { class: 'muted' }, exact(part.sub)),
        part.blocked === true && h('span', { class: 'state err' }, icon('noEntry'), h('span', {}, 'Blocked')),
        h('span', { class: 'muted list-counts' }, `has to do with ${part.job?.links.length ?? 0}`),
      );
      return h('li', { class: open ? 'open' : '' }, row, open && h('div', { class: 'list-detail' }, ...this.describePart(part).slice(1)));
    };
    const blockedFrom = new Set(map.edges.filter((edge) => edge.blocked === true).map((edge) => edge.from));
    set(
      this.listing,
      jobs.length > 0 && h('section', { class: 'list-group' }, h('h3', {}, 'Jobs', h('span', { class: 'muted' }, String(jobs.length))), h('ul', {}, ...jobs.map(jobRow))),
      ...[...groups.values()].map((group) =>
        h(
          'section',
          { class: 'list-group' },
          h('h3', {}, group.label, h('span', { class: 'muted' }, String(group.nodes.length))),
          h(
            'ul',
            {},
            ...group.nodes
              .sort((a, b) => a.label.localeCompare(b.label))
              .map((node) => {
                const open = node.id === this.selected;
                const row = button(
                  node.label,
                  { class: 'list-row', 'aria-expanded': String(open) },
                  () => this.select(open ? undefined : node.id),
                  icon(KIND_SIGN[node.kind]),
                  h('span', { class: 'list-name' }, exact(node.label)),
                  node.version !== undefined && h('code', {}, exact(node.version)),
                  ...(node.environments ?? []).map((name) => h('span', { class: `env-chip${soundsLikeProduction(name) ? ' prod' : ''}` }, exact(name))),
                  node.resources !== undefined && h('span', { class: 'muted' }, plural(node.resources, 'resource')),
                  node.certainty === 'guessed' && h('span', { class: 'certainty guessed' }, icon('question'), h('span', {}, 'A guess')),
                  blockedFrom.has(node.id) && h('span', { class: 'state err' }, icon('noEntry'), h('span', {}, 'Blocked')),
                  node.findings.length > 0 && h('span', { class: `state ${node.findings.some((finding) => finding.severity === 'error') ? 'err' : 'warn'}` }, icon('problem'), h('span', {}, plural(node.findings.length, 'finding'))),
                  h('span', { class: 'muted list-counts' }, `used by ${users.get(node.id) ?? 0} \u00b7 takes from ${taken.get(node.id) ?? 0}`),
                );
                return h('li', { class: open ? 'open' : '' }, row, open && h('div', { class: 'list-detail' }, ...this.describe(node).slice(1)));
              }),
          ),
        ),
      ),
    );
  }
}
