// The map: what a repository, or a whole folder of them, takes from where. A picture drawn
// here in SVG and a list that says the same, to choose between; both are searched by the same
// field and explain the same thing beside them when something is picked.
//
// The picture draws only what is in its window, moves on a spring, and sleeps when nothing
// moves. The border to the internet is part of it: what the environment blocks ends there.

import { layout as layOut, type Layout, NODE_HEIGHT, NODE_WIDTH, type Placed, reach, type Reach, type Routed, groupOf, touching } from '../../shared/mapLayout';
import type { MapEdge, MapNode, RepoMap } from '../../shared/workbench';
import type { Failure } from '../../shared/workbenchMessages';
import { repoMap } from '../../shared/workbenchRead';
import { CERTAINTY_WORDS, plural } from '../../shared/workbenchWords';
import { button, exact, h, icon, iconButton, set } from '../../webview/dom';
import { segmented, toggle } from '../../webview/parts';
import { Asks, calledOff, failureOf, keep, kept } from './host';
import { certaintyMark, findingRow, KIND_SIGN, KIND_WORD, nothing, type Part, partHead, placeLink, reading, type Shell, unread } from './shell';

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

export class MapPart implements Part {
  readonly element = h('div', { class: 'part map-part' });
  private scope: 'repository' | 'folder' = kept()['mapScope'] === 'folder' ? 'folder' : 'repository';
  private mode: 'picture' | 'list' = kept()['mapMode'] === 'list' ? 'list' : 'picture';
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

  private readonly asks = new Asks();

  constructor(private readonly shell: Shell) {
    this.canvas.append(
      svg(
        'defs',
        {},
        svg('pattern', { id: 'wb-hatch', width: 8, height: 8, patternUnits: 'userSpaceOnUse', patternTransform: 'rotate(45)' }, svg('line', { x1: 0, y1: 0, x2: 0, y2: 8, class: 'hatch-line' })),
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
      this.mark();
      this.drawList();
    });
    this.search.addEventListener('keydown', (event) => {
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
  }

  show(): void {
    if (!this.loaded || this.old) {
      void this.load();
    } else {
      this.resized();
    }
  }

  hide(): void {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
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
    if (this.element.isConnected) {
      void this.load();
    }
  }

  private head(): HTMLElement {
    return partHead('Map', 'What this repository takes from where: other repositories, components, packages and images.');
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
      this.take(answer);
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
    set(this.element, this.head(), unread(this.shell, failure, () => void this.load(), 'the map'));
  }

  private take(map: RepoMap): void {
    this.data = map;
    this.byId.clear();
    for (const node of map.nodes) {
      this.byId.set(node.id, node);
    }
    if (this.selected !== undefined && !this.byId.has(this.selected)) {
      this.selected = undefined;
    }
    if (!this.loaded) {
      this.fittedOnce = false;
    }
    this.entering = !this.fittedOnce && !still();
    this.loaded = true;
    this.relay();
    this.frameIn();
    this.resized();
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
  }

  /** Puts the parts of the page in place around the picture or the list. */
  private frameIn(): void {
    const map = this.data;
    if (map === undefined) {
      return;
    }
    const tools = h(
      'div',
      { class: 'map-tools' },
      segmented('Show as', [{ value: 'picture', name: 'Picture' }, { value: 'list', name: 'List' }], this.mode, (value) => {
        this.mode = value === 'list' ? 'list' : 'picture';
        keep({ mapMode: this.mode });
        this.frameIn();
        this.resized();
      }),
      segmented('How much', [{ value: 'repository', name: 'This repository' }, { value: 'folder', name: 'Whole folder' }], this.scope, (value) => {
        this.scope = value === 'folder' ? 'folder' : 'repository';
        keep({ mapScope: this.scope });
        this.fittedOnce = false;
        this.selected = undefined;
        void this.load();
      }),
      h('label', { class: 'map-find' }, icon('search'), this.search),
      this.found,
      this.mode === 'picture' &&
        h(
          'div',
          { class: 'map-zoom', role: 'group', 'aria-label': 'Zoom' },
          iconButton('Zoom out', 'minus', () => this.zoomBy(1 / 1.4)),
          iconButton('Zoom in', 'plus', () => this.zoomBy(1.4)),
          iconButton('Show everything', 'fit', () => this.fit()),
        ),
    );
    this.stage.setAttribute('aria-label', `Map with ${plural(map.nodes.length, 'entry', 'entries')}. Arrow keys move between them, Enter opens, plus and minus zoom, 0 shows everything. The list shows the same.`);
    const legend = h(
      'ul',
      { class: 'map-legend', 'aria-label': 'How to read the picture' },
      h('li', {}, h('span', { class: 'legend-line' }), 'read from a file'),
      h('li', {}, h('span', { class: 'legend-line guessed' }), 'a guess'),
      h('li', {}, h('span', { class: 'legend-line moving' }), 'moves without a change here'),
      h('li', {}, h('span', { class: 'legend-line blocked' }), 'blocked: stops at the border'),
    );
    set(this.body, this.mode === 'picture' ? h('div', { class: 'map-picture' }, h('div', { class: 'map-frame' }, this.stage, this.caption), legend) : this.listing, this.readout);
    this.body.dataset['mode'] = this.mode;
    set(this.element, 
      this.head(),
      tools,
      map.truncated && h('p', { class: 'muted map-cut' }, 'This folder holds more than can be drawn at once, so the map was cut. The search finds what is drawn.'),
      this.body,
    );
    this.drawList();
    this.drawReadout();
    this.drawCaption();
    this.mark();
  }

  /**
   * Says in full what the pointer rests on, or else what is picked: a box holds only the end
   * of a long name, and what is told about a picked thing may stand below the window.
   */
  private drawCaption(): void {
    const id = this.pointed ?? this.selected;
    const placed = id === undefined ? undefined : this.laid?.nodes.find((entry) => entry.id === id);
    if (id === undefined || placed === undefined) {
      set(this.caption, h('span', { class: 'muted caption-rest' }, 'Point at a box to read it in full. Pick it to see what depends on it.'));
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
    set(
      this.caption,
      icon(KIND_SIGN[node?.kind ?? 'group']),
      h('strong', { class: 'caption-name' }, exact(node?.label ?? group?.label ?? '')),
      h('span', { class: 'muted caption-facts' }, facts.filter((fact) => fact !== '').join(' \u00b7 ')),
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
    const sub = group !== undefined ? plural(group.count, ofRepositories ? 'repository' : 'entry', ofRepositories ? 'repositories' : 'entries') : isHome ? 'this repository' : (node?.version ?? KIND_WORD[node?.kind ?? 'repository'].toLowerCase());
    const guessed = node?.certainty === 'guessed';
    const said = [label, group === undefined ? KIND_WORD[node?.kind ?? 'repository'] : 'group, press Enter to unfold', guessed ? CERTAINTY_WORDS.guessed : '', node?.version ?? '', problems > 0 ? plural(problems, 'finding') : ''].filter((part) => part !== '').join(', ');
    const sign = icon(KIND_SIGN[kind]);
    sign.setAttribute('x', '10');
    sign.setAttribute('y', '12');
    sign.setAttribute('width', '16');
    sign.setAttribute('height', '16');
    const element = svg(
      'g',
      { class: `node kind-${kind}${guessed ? ' guessed' : ''}${isHome ? ' home' : ''}${group === undefined ? '' : ' folded'}${placed.outside ? ' outside' : ''}`, transform: `translate(${placed.x} ${placed.y})`, id: `wb-node-${this.nodeEls.size}`, role: 'button', 'aria-label': said, 'data-id': placed.id },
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
    const element = svg('g', { class: `edge${edge.certainty === 'guessed' ? ' guessed' : ''}${edge.blocked ? ' blocked' : ''}${edge.moving ? ' moving' : ''}${ofGroup ? ' bundle' : ''}`, 'data-id': edge.id });
    const stop = edge.stop;
    if (stop !== undefined && laid !== undefined && stop.x === laid.borderX) {
      // Beyond the border only a trace is left of it: where it wanted to go, and did not get.
      const far = 20_000;
      const clip = `wb-clip-${this.edgeEls.size}`;
      element.append(svg('clipPath', { id: clip }, svg('rect', { x: -far, y: -far, width: far + stop.x, height: far * 2 })), svg('path', { class: 'edge-ghost', d }), svg('path', { class: 'edge-line', d, 'clip-path': `url(#${clip})` }));
    } else {
      element.append(svg('path', { class: 'edge-line', d, ...(edge.blocked ? {} : { 'marker-end': 'url(#wb-arrow)' }) }));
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
    if (laid === undefined || this.mode !== 'picture' || this.size.width === 0) {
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
    if (this.mode !== 'picture' || !this.stage.isConnected) {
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
    if (placed === undefined || this.mode !== 'picture') {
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
    if (id !== undefined && this.laid?.nodes.some((node) => node.id === id) !== true) {
      // It is inside a folded group, and is taken out of it so that it can be seen.
      this.relay();
    }
    this.mark();
    this.drawReadout();
    this.drawCaption();
    this.drawList();
    if (id !== undefined && centre) {
      this.centreOn(id);
    } else {
      this.drawVisible();
    }
  }

  private hits(): string[] {
    if (this.query === '') {
      return [];
    }
    return (this.data?.nodes ?? []).filter((node) => `${node.label} ${node.detail ?? ''} ${node.version ?? ''}`.toLowerCase().includes(this.query)).map((node) => node.id);
  }

  /** Sets what is lit, dimmed and found on everything that is drawn. */
  private mark(): void {
    const laid = this.laid;
    if (laid === undefined) {
      return;
    }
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
    const drawn = this.selected === node.id && this.mode === 'picture' && (this.laid?.nodes.length ?? 0) > SMALL_MAP ? this.web.dependents(node.id).size - this.web.users(node.id).size : 0;
    const everything = toggle(this.everything, 'Show everything that depends on it', (on) => {
      this.everything = on;
      this.mark();
    });
    return [
      h('header', { class: 'readout-head' }, icon(KIND_SIGN[node.kind]), h('h3', {}, exact(node.label))),
      h('p', { class: 'readout-facts' }, h('span', {}, node.kind === 'repository' && node.repositoryKind !== undefined && node.repositoryKind !== 'unknown' ? `Repository, ${node.repositoryKind}` : KIND_WORD[node.kind]), node.version !== undefined && h('code', {}, exact(node.version)), certaintyMark(node.certainty)),
      ...(node.detail === undefined ? [] : [h('p', {}, exact(node.detail))]),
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

  private drawReadout(): void {
    const map = this.data;
    const laid = this.laid;
    if (map === undefined || laid === undefined) {
      return;
    }
    const selected = this.selected === undefined ? undefined : this.byId.get(this.selected);
    if (selected !== undefined && this.mode === 'picture') {
      set(this.readout, ...this.describe(selected), h('p', { class: 'readout-foot' }, button('Back to the overview', { class: 'link' }, () => this.select(undefined))));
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
      map.nodes.length <= 1 && nothing('graph', 'Nothing is connected yet.', h('p', { class: 'muted' }, 'Once a pipeline file names a component, an image or another repository, it appears here.')),
      map.findings.length > 0 && h('ul', { class: 'findings-list' }, ...map.findings.map((finding) => findingRow(this.shell, finding, () => slot))),
      slot,
      this.mode === 'picture' &&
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

  // ----- the list -----

  private drawList(): void {
    const map = this.data;
    if (map === undefined || this.mode !== 'list') {
      return;
    }
    const hits = new Set(this.hits());
    const wanted = this.query === '' ? map.nodes : map.nodes.filter((node) => hits.has(node.id));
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
    if (wanted.length === 0) {
      set(this.listing, nothing('search', 'Nothing on the map matches this.'));
      return;
    }
    const blockedFrom = new Set(map.edges.filter((edge) => edge.blocked === true).map((edge) => edge.from));
    set(this.listing, 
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
