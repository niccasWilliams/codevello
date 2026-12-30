// The two pictures of the map that tell it: one repository as works with a warehouse, which
// is fitted into the room it has, and a whole folder as a network of lines, which is scrolled.
//
// Boxes and words are elements of the page, so a long name is cut by the page and never runs
// out of its box; the ways between them are one SVG below. Nothing here decides anything: it
// draws what was laid out, and says what was pressed.

import { type LinesLayout, type LinesModel, type Placed } from '../../shared/mapLines';
import type { Part as WorksPart } from '../../shared/mapWorks';
import { type Box, DENSEST, type Point, type Wire, type WorksLayout } from '../../shared/mapWorksLayout';
import { exact, h, icon, type IconName } from '../../webview/dom';

const SVG = 'http://www.w3.org/2000/svg';

function svg<K extends keyof SVGElementTagNameMap>(tag: K, attributes: Readonly<Record<string, string | number>> = {}, ...children: Node[]): SVGElementTagNameMap[K] {
  const element = document.createElementNS(SVG, tag);
  for (const [name, value] of Object.entries(attributes)) {
    element.setAttribute(name, String(value));
  }
  element.append(...children);
  return element;
}

const px = (value: number): string => `${Math.round(value * 10) / 10}px`;

/**
 * Puts an element where the layout wants it. The policy of the page lets no `style` attribute
 * through, so the place is set on the element and never written into its markup.
 */
function put<T extends HTMLElement>(element: T, place: { readonly x?: number; readonly y?: number; readonly width?: number; readonly height?: number }): T {
  const set = (name: string, value: number | undefined): void => {
    if (value !== undefined) {
      element.style.setProperty(name, px(value));
    }
  };
  set('left', place.x);
  set('top', place.y);
  set('width', place.width);
  set('height', place.height);
  return element;
}

/** A way at right angles, with its corners rounded. */
export function wirePath(points: readonly Point[], radius = 5): string {
  const first = points[0];
  if (first === undefined) {
    return '';
  }
  let d = `M${first.x} ${first.y}`;
  for (let index = 1; index < points.length - 1; index += 1) {
    const [before, corner, after] = [points[index - 1], points[index], points[index + 1]];
    if (before === undefined || corner === undefined || after === undefined) {
      continue;
    }
    const [inLength, outLength] = [Math.hypot(corner.x - before.x, corner.y - before.y), Math.hypot(after.x - corner.x, after.y - corner.y)];
    const r = Math.min(radius, inLength / 2, outLength / 2);
    if (r < 1) {
      d += `L${corner.x} ${corner.y}`;
      continue;
    }
    const start = { x: corner.x - ((corner.x - before.x) / inLength) * r, y: corner.y - ((corner.y - before.y) / inLength) * r };
    const end = { x: corner.x + ((after.x - corner.x) / outLength) * r, y: corner.y + ((after.y - corner.y) / outLength) * r };
    d += `L${start.x} ${start.y}Q${corner.x} ${corner.y} ${end.x} ${end.y}`;
  }
  const last = points[points.length - 1];
  return last === undefined || points.length < 2 ? d : `${d}L${last.x} ${last.y}`;
}

/** The head of an arrow at the end of a way, pointing the way it runs. */
function head(points: readonly Point[]): string {
  const [before, end] = [points[points.length - 2], points[points.length - 1]];
  if (before === undefined || end === undefined) {
    return '';
  }
  const length = Math.hypot(end.x - before.x, end.y - before.y) || 1;
  const [ux, uy] = [(end.x - before.x) / length, (end.y - before.y) / length];
  const back = { x: end.x - ux * 7, y: end.y - uy * 7 };
  return `M${end.x} ${end.y}L${back.x - uy * 3.5} ${back.y + ux * 3.5}L${back.x + uy * 3.5} ${back.y - ux * 3.5}Z`;
}

export interface SceneHost {
  /** Something was pressed: it is picked, or let go if it was picked already. */
  pick(id: string | undefined): void;
  fold(key: string): void;
  /** Enter, or a double click: one step further in, or to the file. */
  enter(id: string): void;
  search(): void;
  /** The room around the picture changed: it is to be laid out for it once more. */
  refit(): void;
}

export interface Marked {
  readonly selected: string | undefined;
  /** Everything that belongs to the way of what is picked. */
  readonly path: ReadonlySet<string>;
  readonly hits: ReadonlySet<string>;
  readonly searching: boolean;
  /** Only stacks for this environment stay lit. */
  readonly env: string | undefined;
}

/** What a box says beyond its two lines. */
export interface Extra {
  readonly badge?: { readonly text: string; readonly tone: string; readonly title: string };
  readonly deep?: boolean;
}

const SIGN: Readonly<Record<WorksPart['kind'], IconName>> = {
  component: 'blocks',
  files: 'repo',
  package: 'box',
  module: 'blocks',
  web: 'globe',
  job: 'play',
  image: 'layers',
  registry: 'server',
  environment: 'server',
  stack: 'cloud',
  product: 'blocks',
  started: 'repo',
};

/** What is common to both pictures: the sheet that is scrolled, and the keys. */
abstract class Scene {
  readonly element = h('div', { class: 'scene', tabindex: '0', role: 'application', 'aria-roledescription': 'picture' });
  protected readonly sheet = h('div', { class: 'scene-sheet' });
  protected selected: string | undefined;
  private serial = 0;

  constructor(protected readonly host: SceneHost) {
    this.element.append(this.sheet);
    this.sheet.addEventListener('click', (event) => {
      const target = event.target instanceof Element ? event.target : undefined;
      const fold = target?.closest<HTMLElement>('[data-fold]')?.dataset['fold'];
      if (fold !== undefined) {
        return this.host.fold(fold);
      }
      const id = target?.closest<HTMLElement | SVGElement>('[data-id]')?.dataset['id'];
      this.host.pick(id === undefined || id === this.selected ? undefined : id);
    });
    this.sheet.addEventListener('dblclick', (event) => {
      const id = event.target instanceof Element ? event.target.closest<HTMLElement>('[data-id]')?.dataset['id'] : undefined;
      if (id !== undefined) {
        this.host.enter(id);
      }
    });
    this.element.addEventListener('keydown', (event) => this.key(event));
  }

  protected name(element: Element): void {
    element.id = `scene-${++this.serial}`;
  }

  /** The thing next to what is picked, in the direction of an arrow key. */
  protected abstract next(dx: number, dy: number): string | undefined;
  protected abstract find(id: string): Element | undefined;

  private key(event: KeyboardEvent): void {
    if (event.ctrlKey || event.metaKey || event.altKey) {
      return;
    }
    const step: Readonly<Record<string, readonly [number, number]>> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
    const way = step[event.key];
    if (way !== undefined) {
      event.preventDefault();
      const id = this.next(way[0], way[1]);
      if (id !== undefined) {
        this.host.pick(id);
      }
      return;
    }
    if (event.key === 'Escape' && this.selected !== undefined) {
      event.preventDefault();
      this.host.pick(undefined);
    } else if ((event.key === 'Enter' || event.key === ' ') && this.selected !== undefined) {
      event.preventDefault();
      const fold = this.find(this.selected)?.closest<HTMLElement>('[data-fold]')?.dataset['fold'];
      return fold === undefined ? this.host.enter(this.selected) : this.host.fold(fold);
    } else if (event.key === '/') {
      event.preventDefault();
      this.host.search();
    } else if (this.zoomKey(event.key)) {
      event.preventDefault();
    }
  }

  /** Plus, minus and nought, where a picture can be shown larger and smaller. Says whether the key was one of them. */
  protected abstract zoomKey(key: string): boolean;

  /** Brings what is picked into sight, if it is not. */
  reveal(id: string): void {
    this.find(id)?.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  }

  rectOf(id: string): DOMRect | undefined {
    return this.find(id)?.getBoundingClientRect();
  }

  protected active(id: string | undefined): void {
    const element = id === undefined ? undefined : this.find(id);
    if (element === undefined || element.id === '') {
      this.element.removeAttribute('aria-activedescendant');
    } else {
      this.element.setAttribute('aria-activedescendant', element.id);
    }
  }
}

/** How small the works are shown by themselves, and how small and large they can be made. */
const SMALLEST_FIT = 0.75;
const LARGEST_FIT = 1.25;
const ZOOM = { least: 0.6, most: 2 } as const;

/**
 * One repository: building blocks above, the pipeline in the middle, the warehouses below,
 * and right of the pipeline where it runs.
 *
 * It is fitted into the room it has: laid out denser first, then shown smaller, and never so
 * small that its words drop below eleven pixels. What does not fit then is scrolled inside
 * its own frame, which ends where the window does.
 */
export class WorksView extends Scene {
  private laid: WorksLayout | undefined;
  private readonly boxes = new Map<string, HTMLElement>();
  private readonly labels = new Map<string, HTMLElement>();
  private wires: { readonly wire: Wire; readonly element: SVGGElement; readonly top: SVGGElement }[] = [];
  /** The sheet is shown at `zoom`; this has the size it takes then, so the frame scrolls that much. */
  private readonly sizer = h('div', { class: 'scene-sizer' });
  private zoom = 1;
  private dense = 0;
  /** The size was chosen by hand: it stays when the window changes. */
  private byHand = false;
  /** The room the picture was last fitted into. */
  private fitted: { width: number; height: number } | undefined;
  private readonly watcher = new ResizeObserver(() => this.roomChanged());

  constructor(host: SceneHost) {
    super(host);
    this.sheet.classList.add('works');
    this.element.classList.add('fits');
    this.sizer.append(this.sheet);
    this.element.replaceChildren(this.sizer);
    // What the pointer rests on shows its own ways strongly, before anything is picked.
    this.sheet.addEventListener('pointerover', (event) => this.point(event.target instanceof Element ? event.target.closest<HTMLElement>('.wk-box')?.dataset['id'] : undefined));
    this.sheet.addEventListener('pointerleave', () => this.point(undefined));
    this.element.addEventListener(
      'wheel',
      (event) => {
        // The wheel alone scrolls. With the key that zooms everywhere else, it zooms here.
        if (event.ctrlKey || event.metaKey) {
          event.preventDefault();
          this.zoomBy(Math.exp(-event.deltaY * 0.01));
        }
      },
      { passive: false },
    );
    this.watcher.observe(this.element);
    window.addEventListener('resize', () => this.roomChanged());
  }

  private pointed: string | undefined;

  private point(id: string | undefined): void {
    if (id === this.pointed) {
      return;
    }
    this.pointed = id;
    for (const { wire, element, top } of this.wires) {
      const near = id !== undefined && (wire.to === id || wire.from.includes(id));
      element.classList.toggle('near', near);
      top.classList.toggle('near', near);
      if (near) {
        // On top of the ways that stepped back, which would lie across it otherwise.
        element.parentNode?.appendChild(element);
      }
    }
  }

  /** What was laid out last, for who asks what is in sight. */
  get layout(): WorksLayout | undefined {
    return this.laid;
  }

  /**
   * How wide and high the picture may be: as wide as its frame, and as high as what is left
   * of the window below where it starts, so that the page around it need not be scrolled.
   */
  private room(): { width: number; height: number } | undefined {
    // The frame is as wide as what is shown in it. What it may be at most, the block around it says.
    const around = this.element.parentElement?.parentElement;
    const panel = this.element.closest<HTMLElement>('.wb-panel');
    if (around === null || around === undefined || !this.element.isConnected || around.clientWidth === 0) {
      return undefined;
    }
    const width = around.clientWidth - 2;
    if (panel === null) {
      return { width, height: Math.max(260, window.innerHeight - 24) };
    }
    const [at, outer] = [this.element.getBoundingClientRect(), panel.getBoundingClientRect()];
    // What stands below the frame in the same block, as the key to the colours, stays in sight too.
    const block = this.element.closest<HTMLElement>('.map-picture')?.getBoundingClientRect();
    const below = block === undefined ? 0 : Math.max(0, block.bottom - at.bottom);
    const top = at.top - outer.top + panel.scrollTop;
    return { width, height: Math.max(260, Math.floor(panel.clientHeight - top - below - 14)) };
  }

  private roomChanged(): void {
    const room = this.room();
    if (room === undefined || this.laid === undefined) {
      return;
    }
    // A little more width with the same height is what a scroll bar of the page leaves when it
    // goes: fitting anew then would bring it back, and so on.
    const grown = this.fitted === undefined ? 0 : room.width - this.fitted.width;
    const same = this.fitted !== undefined && grown >= 0 && grown < 20 && Math.abs(this.fitted.height - room.height) < 2;
    if (same) {
      return;
    }
    if (this.byHand) {
      this.fitted = room;
      this.show();
    } else {
      this.host.refit();
    }
  }

  /**
   * Chooses how dense the picture is laid out and how small it is shown, for the room there
   * is. A little smaller is better than more folded away, and more folded away is better than
   * much smaller. Where nothing fits, it is as small as words allow and scrolled: then it is
   * laid out so that the least of it is out of sight.
   */
  private choose(lay: (dense: number) => WorksLayout, room: { width: number; height: number }): { laid: WorksLayout; zoom: number; dense: number } {
    const tried: { laid: WorksLayout; across: number; down: number; fit: number; dense: number }[] = [];
    for (let dense = 0; dense <= DENSEST; dense += 1) {
      const laid = lay(dense);
      const [across, down] = [room.width / laid.width, room.height / laid.height];
      tried.push({ laid, across, down, fit: Math.min(across, down), dense });
    }
    const fits = tried.find((one) => one.fit >= 0.9) ?? tried.find((one) => one.fit >= SMALLEST_FIT);
    const hidden = (one: { laid: WorksLayout }): number => Math.max(0, one.laid.width * SMALLEST_FIT - room.width) + Math.max(0, one.laid.height * SMALLEST_FIT - room.height);
    const chosen = fits ?? tried.reduce<(typeof tried)[number] | undefined>((least, one) => (least === undefined || hidden(one) < hidden(least) ? one : least), undefined);
    if (chosen === undefined) {
      return { laid: lay(0), zoom: 1, dense: 0 };
    }
    return { laid: chosen.laid, zoom: Math.max(SMALLEST_FIT, Math.min(LARGEST_FIT, Math.floor(chosen.fit * 1000) / 1000)), dense: chosen.dense };
  }

  /** Whether the picture had to be shown clearly smaller than laid out, or is scrolled: more width would help it. */
  get cramped(): boolean {
    const [laid, room] = [this.laid, this.fitted];
    return laid !== undefined && room !== undefined && (this.zoom < 0.9 || laid.width * this.zoom > room.width + 1);
  }

  /** Shows the sheet at the size that was chosen, in a frame no higher than the room. */
  private show(): void {
    const laid = this.laid;
    if (laid === undefined) {
      return;
    }
    const zoom = this.zoom;
    this.element.style.setProperty('--z', String(zoom));
    this.sheet.style.setProperty('transform', `scale(${zoom})`);
    put(this.sizer, { width: Math.ceil(laid.width * zoom), height: Math.ceil(laid.height * zoom) });
    // Below this, a second line of words would not fit its box at a size that can be read.
    this.element.classList.toggle('far', zoom < SMALLEST_FIT - 0.02);
    this.element.classList.toggle('tight', zoom < 0.9);
    if (this.fitted !== undefined) {
      this.element.style.setProperty('max-height', px(this.fitted.height));
    }
  }

  /** Larger or smaller by a factor, around the middle of what is in sight. */
  zoomBy(factor: number): void {
    const laid = this.laid;
    if (laid === undefined) {
      return;
    }
    const next = Math.max(ZOOM.least, Math.min(ZOOM.most, this.zoom * factor));
    if (Math.abs(next - this.zoom) < 0.001) {
      return;
    }
    const scene = this.element;
    const middle = { x: (scene.scrollLeft + scene.clientWidth / 2) / this.zoom, y: (scene.scrollTop + scene.clientHeight / 2) / this.zoom };
    this.zoom = next;
    this.byHand = true;
    this.show();
    scene.scrollTo({ left: middle.x * next - scene.clientWidth / 2, top: middle.y * next - scene.clientHeight / 2, behavior: 'instant' });
  }

  /** All of it in sight, as far as words stay readable. */
  fit(): void {
    this.byHand = false;
    this.host.refit();
  }

  protected zoomKey(key: string): boolean {
    if (key === '+' || key === '=') {
      this.zoomBy(1.2);
    } else if (key === '-') {
      this.zoomBy(1 / 1.2);
    } else if (key === '0') {
      this.fit();
    } else {
      return false;
    }
    return true;
  }

  /**
   * Lays the picture out and draws it. With `fit` it is fitted into its room anew, unless its
   * size was chosen by hand; without, it keeps how dense and how large it was, so that what
   * was just unfolded or picked does not move everything else.
   */
  draw(lay: (dense: number) => WorksLayout, extra: (part: WorksPart) => Extra, said: string, fit: boolean): void {
    const room = this.room();
    // Something came to stand above it, as the plan that lies over the map: the room is another.
    const moved = room !== undefined && (this.fitted === undefined || Math.abs(room.height - this.fitted.height) >= 2 || room.width < this.fitted.width - 1);
    if (room !== undefined && (fit || moved) && !this.byHand) {
      const chosen = this.choose(lay, room);
      this.laid = chosen.laid;
      this.zoom = chosen.zoom;
      this.dense = chosen.dense;
      this.fitted = room;
    } else {
      this.laid = lay(this.dense);
      if (room !== undefined) {
        this.fitted = room;
      }
    }
    const laid = this.laid;
    this.boxes.clear();
    this.labels.clear();
    this.element.setAttribute('aria-label', said);
    put(this.sheet, { width: laid.width, height: laid.height });
    this.pointed = undefined;
    const under = svg('svg', { class: 'wk-wires', width: laid.width, height: laid.height, viewBox: `0 0 ${laid.width} ${laid.height}`, 'aria-hidden': 'true' });
    const over = svg('svg', { class: 'wk-wires over', width: laid.width, height: laid.height, viewBox: `0 0 ${laid.width} ${laid.height}`, 'aria-hidden': 'true' });
    // What is strong at rest is drawn last, so that no faint way lies across it.
    const rank = (wire: Wire): number => (wire.tone === 'blocked' ? 2 : wire.main ? 1 : 0);
    this.wires = [...laid.wires].sort((a, b) => rank(a) - rank(b)).map((wire) => {
      const element = svg('g', { class: `wk-wire tone-${wire.tone}${wire.guessed ? ' guessed' : ''}${wire.main ? ' main' : ''}` });
      const top = svg('g', { class: `wk-wire tone-${wire.tone}${wire.main ? ' main' : ''}` });
      const [start, end] = [wire.points[0], wire.points[wire.points.length - 1]];
      if (wire.cut === undefined) {
        element.append(svg('path', { class: 'w-line', d: wirePath(wire.points) }));
      } else {
        const [first, second] = [wire.points.slice(0, wire.cut + 1), wire.points.slice(wire.cut)];
        const stop = wire.points[wire.cut];
        element.append(svg('path', { class: wire.ghost === 'before' ? 'w-ghost' : 'w-line', d: wirePath(first) }), svg('path', { class: wire.ghost === 'after' ? 'w-ghost' : 'w-line', d: wirePath(second) }));
        if (stop !== undefined) {
          // Across the way, on the line it does not get over.
          over.append(svg('path', { class: 'w-stop', d: `M${stop.x - 7} ${stop.y}H${stop.x + 7}` }));
        }
      }
      if (wire.plugged && start !== undefined && end !== undefined) {
        // A peg below the building block, and a plug in the side of what it is put into.
        element.append(svg('rect', { class: 'w-peg', x: start.x - 8, y: start.y, width: 16, height: 5, rx: 1 }));
        top.append(svg('rect', { class: 'w-plug', x: end.x - 3, y: end.y - 4, width: 7, height: 8, rx: 1.5 }));
      } else {
        element.append(svg('path', { class: wire.ghost === 'after' ? 'w-head ghost' : 'w-head', d: head(wire.points) }));
      }
      if (wire.cut === undefined) {
        // Something travels along a way that is lit: which way it runs is seen without reading the arrow.
        const dot = svg('circle', { class: 'w-dot', r: 2.8 });
        dot.style.setProperty('offset-path', `path('${wirePath(wire.points)}')`);
        top.append(dot);
      }
      under.append(element);
      over.append(top);
      return { wire, element, top };
    });
    const children: Node[] = [];
    for (const frame of laid.frames) {
      children.push(put(h('div', { class: `wk-frame wk-${frame.kind}` }), frame));
    }
    if (laid.border !== undefined) {
      children.push(put(h('div', { class: 'wk-border' }), { x: laid.border.x, y: laid.border.y - 1, width: laid.border.width }));
    }
    children.push(under);
    for (const label of laid.labels) {
      const inner = [h('strong', {}, exact(label.text)), label.sub !== undefined && h('span', {}, exact(label.sub))];
      const whole = label.said ?? `${label.text}${label.sub === undefined ? '' : `: ${label.sub}`}`;
      const element = label.id === undefined ? h('div', { class: `wk-label wk-l-${label.kind}`, title: whole }, ...inner) : h('div', { class: `wk-label wk-l-${label.kind} pickable`, role: 'button', 'data-id': label.id, title: whole }, icon('server'), ...inner);
      if (label.id !== undefined) {
        this.name(element);
        this.labels.set(label.id, element);
      }
      children.push(put(element, label));
    }
    // What stands on the main way is a little stronger itself, so the eye finds the stations of it.
    const lead = new Set(laid.wires.filter((wire) => wire.main).flatMap((wire) => [...wire.from, wire.to]));
    for (const box of laid.boxes) {
      const element = this.box(box, extra(box.part));
      element.classList.toggle('lead', lead.has(box.id));
      this.boxes.set(box.id, element);
      children.push(element);
    }
    for (const fold of laid.folds) {
      children.push(put(h('button', { type: 'button', class: 'wk-fold', 'data-fold': fold.key, 'aria-expanded': String(fold.open), 'aria-label': fold.said, title: fold.said, tabindex: '-1' }, fold.text), fold));
    }
    children.push(over);
    this.sheet.replaceChildren(...children);
    this.show();
  }

  private box(box: Box, extra: Extra): HTMLElement {
    const part = box.part;
    const note = part.missing === true ? 'missing' : part.outdated === true ? 'old' : part.moving === true ? 'moves' : '';
    const said = [part.title, part.sub, part.foot ?? '', part.blocked === true ? 'blocked' : '', note === 'old' ? `outdated${part.newest === undefined ? '' : `, the newest is ${part.newest}`}` : note === 'moves' ? 'its version moves by itself' : note === 'missing' ? 'this version does not exist' : '', part.guessed === true ? 'a guess' : '', part.problems > 0 ? `${part.problems} findings` : '', extra.badge?.title ?? '', extra.deep === true ? 'press Enter to look inside' : ''].filter((word) => word !== '').join(', ');
    const classes = ['wk-box', `wk-${box.shape}`, `kind-${part.kind}`, part.blocked === true ? 'blocked' : '', part.guessed === true ? 'guessed' : '', part.built === true ? 'built' : '', part.job?.manual === true ? 'manual' : '', extra.deep === true ? 'deep' : '', box.tab === undefined ? '' : 'tabbed'].filter((name) => name !== '').join(' ');
    // While a plan lies over the map, what it would change stands where the kind of the part stood.
    const sub = extra.badge !== undefined ? h('span', { class: `wk-plan ${extra.badge.tone}` }, extra.badge.text) : h('span', { class: 'wk-sub' }, exact(box.shape === 'chip' ? part.sub.replace(/^package,?\s*/, '') || 'no version named' : box.shape === 'block' && part.version !== undefined ? `${part.version} \u00b7 ${part.sub.split(', ')[0] ?? ''}` : part.sub));
    // What is to be noticed stands in the second line, so that the name has the whole first one.
    const mark = part.blocked === true ? h('span', { class: 'wk-mark err' }, icon('noEntry')) : note !== '' ? h('span', { class: `wk-mark ${note === 'missing' ? 'err' : 'warn'}` }, note) : part.problems > 0 ? h('span', { class: 'wk-mark warn' }, icon('problem')) : false;
    const element = h(
      'div',
      { class: classes, role: 'button', 'data-id': box.id, 'aria-label': said, title: said },
      h('span', { class: 'wk-face' }, box.shape === 'chip' || box.shape === 'job' ? false : icon(SIGN[part.kind]), h('span', { class: 'wk-words' }, h('span', { class: 'wk-name' }, exact(part.brief ?? part.title)), h('span', { class: 'wk-second' }, sub, mark))),
      box.tab !== undefined && h('span', { class: 'wk-tab' }, icon('archive'), h('span', {}, exact(box.tab))),
    );
    this.name(element);
    return put(element, box);
  }

  mark(marked: Marked): void {
    this.selected = marked.selected;
    const focused = marked.selected !== undefined;
    this.sheet.classList.toggle('has-focus', focused);
    this.sheet.classList.toggle('has-query', marked.searching);
    for (const [id, element] of [...this.boxes, ...this.labels]) {
      element.classList.toggle('sel', id === marked.selected);
      element.classList.toggle('on', focused && marked.path.has(id));
      element.classList.toggle('hit', marked.hits.has(id));
    }
    for (const box of this.laid?.boxes ?? []) {
      const environments = box.part.node?.environments ?? [];
      const other = box.part.kind === 'stack' ? environments.length > 0 && !environments.includes(marked.env ?? '') : box.part.kind === 'environment' && box.part.title !== marked.env;
      this.boxes.get(box.id)?.classList.toggle('off-env', marked.env !== undefined && other);
    }
    for (const { wire, element, top } of this.wires) {
      // A way is part of what is picked when both its ends are.
      const on = focused && marked.path.has(wire.to) && wire.from.some((id) => marked.path.has(id));
      element.classList.toggle('on', on);
      top.classList.toggle('on', on);
      if (on) {
        element.parentNode?.appendChild(element);
      }
    }
    this.active(marked.selected);
  }

  protected find(id: string): Element | undefined {
    return this.boxes.get(id) ?? this.labels.get(id);
  }

  protected next(dx: number, dy: number): string | undefined {
    const boxes = this.laid?.boxes ?? [];
    const current = boxes.find((box) => box.id === this.selected);
    if (current === undefined) {
      return (boxes.find((box) => box.shape === 'job') ?? boxes[0])?.id;
    }
    // The nearest box in that direction, where being off to the side counts more.
    let best: { id: string; cost: number } | undefined;
    for (const box of boxes) {
      const [x, y] = [box.x + box.width / 2 - (current.x + current.width / 2), box.y + box.height / 2 - (current.y + current.height / 2)];
      const along = x * dx + y * dy;
      if (box.id === current.id || along <= 0) {
        continue;
      }
      const cost = along + 2.5 * Math.abs(x * dy + y * dx);
      if (best === undefined || cost < best.cost) {
        best = { id: box.id, cost };
      }
    }
    return best?.id;
  }
}

/** A whole folder: one line for everything that is shared, with a stop at every repository that uses it. */
export class LinesView extends Scene {
  private laid: LinesLayout | undefined;
  private model: LinesModel | undefined;
  private readonly rows = new Map<string, { readonly box: HTMLElement; readonly group: SVGGElement; readonly words: HTMLElement[] }>();
  private readonly heads = new Map<string, HTMLElement>();
  private stops: { readonly placed: Placed; readonly line: string; readonly element: SVGGElement; readonly words: HTMLElement }[] = [];

  constructor(host: SceneHost) {
    super(host);
    this.sheet.classList.add('lines');
  }

  /** The lines have their size and are scrolled: no key makes them larger or smaller. */
  protected zoomKey(): boolean {
    return false;
  }

  draw(laid: LinesLayout, model: LinesModel, said: string, home?: string): void {
    this.laid = laid;
    this.model = model;
    this.rows.clear();
    this.heads.clear();
    this.stops = [];
    this.element.setAttribute('aria-label', said);
    this.sheet.style.width = px(laid.width);
    this.sheet.style.height = px(laid.height);
    const children: Node[] = [];
    // Every other column is tinted, so that a stop is found below its repository without a rule through the words.
    laid.columns.forEach((column, index) => {
      if (index % 2 === 0) {
        children.push(put(h('div', { class: 'ln-band' }), { x: column.x - column.width / 2, y: laid.head, width: column.width, height: laid.height - laid.head }));
      }
    });
    const headRow = put(h('div', { class: 'ln-head' }, h('span', { class: 'ln-corner' }, 'Made in')), { width: laid.width, height: laid.head });
    for (const space of laid.spaces) {
      const words = [h('strong', {}, exact(space.label)), space.folds && h('span', {}, space.folded ? `${space.count} folded` : 'fold')];
      const head = space.folds ? h('button', { type: 'button', class: 'ln-space folds', 'data-fold': space.key, 'aria-expanded': String(!space.folded), tabindex: '-1', title: space.folded ? `Show the ${space.count} repositories of ${space.label} one by one` : `Fold the repositories of ${space.label} into one column` }, icon(space.folded ? 'chevron' : 'down'), ...words) : h('div', { class: 'ln-space' }, ...words);
      headRow.append(put(head, { x: space.x, width: space.width }));
    }
    for (const column of laid.columns) {
      const folded = column.repos.length > 1;
      const element = h('div', { class: `ln-repo${folded ? ' folded' : ''}${column.id === home ? ' home' : ''}`, role: 'button', title: folded ? `${column.repos.length} repositories, folded` : `${model.byId.get(column.id)?.label ?? column.label}${column.id === home ? ', the repository you are in' : ''}`, ...(folded ? { 'data-fold': column.id } : { 'data-id': column.id }) }, h('span', {}, exact(column.label)));
      this.name(element);
      this.heads.set(column.id, element);
      headRow.append(put(element, { x: column.x - column.width / 2, width: column.width }));
    }
    children.push(headRow);
    const canvas = svg('svg', { class: 'ln-lines', width: laid.width, height: laid.height, viewBox: `0 0 ${laid.width} ${laid.height}`, 'aria-hidden': 'true' });
    children.push(canvas);
    for (const row of laid.rows) {
      const line = row.line;
      const group = svg('g', { class: `ln-row kind-${line.kind}` }, svg('path', { class: 'ln-track', d: `M${row.from} ${row.y}H${row.to}` }));
      const words: HTMLElement[] = [];
      for (const placed of row.stops) {
        const many = placed.stops.length > 1;
        const stop = svg('g', { class: `ln-stop state-${placed.state}${many ? ' many' : ''}${placed.stops.every((one) => one.guessed) ? ' guessed' : ''}` }, svg('circle', { cx: placed.x, cy: placed.y, r: many ? 12 : 8.5 }));
        if (many) {
          const count = svg('text', { x: placed.x, y: placed.y + 4, 'text-anchor': 'middle' });
          count.textContent = String(placed.stops.length);
          stop.append(count);
        }
        const title = svg('title');
        title.textContent = placed.stops.map((one) => `${model.byId.get(one.repo)?.label ?? one.repo}: ${one.version === '' ? 'no version named' : one.version}${one.state === 'old' ? `, outdated${one.newest === undefined ? '' : `, the newest is ${one.newest}`}` : one.state === 'moves' ? ', moves by itself' : one.state === 'missing' ? ', this version does not exist' : ''}`).join('\n');
        stop.append(title);
        stop.dataset['id'] = line.id;
        group.append(stop);
        const below = put(h('div', { class: `ln-words state-${placed.state}` }, h('span', {}, exact(placed.text)), placed.note !== '' && h('b', {}, placed.note)), { x: placed.x - 54, y: placed.y + (many ? 15 : 12), width: 108 });
        words.push(below);
        children.push(below);
        this.stops.push({ placed, line: line.id, element: stop, words: below });
      }
      canvas.append(group);
      const said = `${line.title}, ${line.kind}, from ${line.from}, ${line.stops.length} ${line.stops.length === 1 ? 'repository uses' : 'repositories use'} it`;
      const box = h(
        'div',
        { class: `ln-box kind-${line.kind}`, role: 'button', 'data-id': line.id, 'aria-label': said, title: said },
        icon(line.kind === 'package' ? 'box' : line.kind === 'image' ? 'layers' : line.kind === 'files' ? 'repo' : 'blocks'),
        h('span', { class: 'wk-words' }, h('span', { class: 'wk-name' }, exact(line.title)), h('span', { class: 'wk-sub' }, exact(line.newest === undefined ? line.from : `${line.from} \u00b7 newest ${line.newest}`))),
      );
      this.name(box);
      this.rows.set(line.id, { box, group, words });
      children.push(put(box, row.box));
    }
    for (const fold of laid.folds) {
      children.push(put(h('button', { type: 'button', class: 'wk-fold', 'data-fold': fold.key, 'aria-expanded': String(fold.open), tabindex: '-1' }, fold.text), fold));
    }
    if (laid.rows.length === 0) {
      children.push(put(h('p', { class: 'muted ln-none' }, 'No component, package or image is shared between the repositories of this folder.'), { x: 16, y: laid.head + 16 }));
    }
    this.sheet.replaceChildren(...children);
  }

  mark(marked: Marked): void {
    this.selected = marked.selected;
    const focused = marked.selected !== undefined;
    const ofLine = marked.selected !== undefined && this.rows.has(marked.selected);
    this.sheet.classList.toggle('has-focus', focused);
    this.sheet.classList.toggle('has-query', marked.searching);
    for (const [id, row] of this.rows) {
      const on = focused && marked.path.has(id);
      row.box.classList.toggle('sel', id === marked.selected);
      row.box.classList.toggle('on', on);
      row.box.classList.toggle('hit', marked.hits.has(id));
      row.group.classList.toggle('on', on);
    }
    for (const column of this.laid?.columns ?? []) {
      const element = this.heads.get(column.id);
      element?.classList.toggle('sel', column.id === marked.selected);
      element?.classList.toggle('on', focused && column.repos.some((repo) => marked.path.has(repo)));
      element?.classList.toggle('hit', column.repos.some((repo) => marked.hits.has(repo)));
    }
    for (const stop of this.stops) {
      // Of a line, every stop is lit. Of a repository, only where the lines stop at it.
      const on = focused && marked.path.has(stop.line) && (ofLine || stop.placed.stops.some((one) => one.repo === marked.selected) || this.model?.lines.find((line) => line.id === stop.line)?.origin?.id === marked.selected);
      stop.element.classList.toggle('on', on);
      stop.words.classList.toggle('on', on);
    }
    this.active(marked.selected);
  }

  protected find(id: string): Element | undefined {
    return this.rows.get(id)?.box ?? this.heads.get(id);
  }

  protected next(dx: number, dy: number): string | undefined {
    const laid = this.laid;
    if (laid === undefined) {
      return undefined;
    }
    if (dy !== 0) {
      const index = laid.rows.findIndex((row) => row.line.id === this.selected);
      return laid.rows[index < 0 ? 0 : Math.max(0, Math.min(laid.rows.length - 1, index + dy))]?.line.id;
    }
    const columns = laid.columns.filter((column) => column.repos.length === 1);
    const index = columns.findIndex((column) => column.id === this.selected);
    return columns[index < 0 ? 0 : Math.max(0, Math.min(columns.length - 1, index + dx))]?.id;
  }
}
