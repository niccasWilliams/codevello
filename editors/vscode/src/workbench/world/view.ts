// The world on the page: the canvas it is drawn into, the signs over it, and what the
// pointer and the keys do with it.
//
// A sign is an element of the page, so it can be read, pointed at and pressed, and a screen
// reader hears of every thing what it hears in the works. The camera turns, tilts, comes
// nearer and moves within bounds. A picture is drawn when something moved or changed and at
// no other time: there is no loop that runs while the world rests.

import { partSaid, type Part, type WorksModel } from '../../shared/mapWorks';
import type { WorksLayout } from '../../shared/mapWorksLayout';
import { nextOnPage, placeSigns, type SignBox, type SignState, type Thing, worldPlan, type WorldPlan } from '../../shared/mapWorld';
import { between, bounded, ease, FOV, type Lens, type Limits, limitsFor, projector, pulled, spring, type View, waterAt, whole, wholeBest } from '../../shared/worldCamera';
import { exact, h, icon } from '../../webview/dom';
import type { Extra, Marked } from '../page/scene';
import type { World, WorldHost } from './contract';
import { Engine, type Palette } from './engine';

const SVG = 'http://www.w3.org/2000/svg';

const still = (): boolean => window.matchMedia('(prefers-reduced-motion: reduce)').matches;

/** How long a change of place takes, and a ship from the quay to its island. */
const FLIGHT_MS = 700;
const TRIP_MS = 2600;
/** How long the graphics system gets to give a picture back before the page says it is gone. */
const LOST_MS = 4000;

interface Sign {
  readonly id: string;
  readonly element: HTMLElement;
  readonly x: number;
  readonly y: number;
  readonly z: number;
  readonly rank: number;
  readonly thing?: Thing;
  width: number;
  height: number;
  /** How wide it is with only its first words, for a sign that can say less. */
  brief?: number;
  state: SignState | undefined;
  said: 'all' | 'brief';
}

/** The colour an element would be drawn in, as numbers: the theme names its colours in many ways. */
function colourOf(probe: HTMLElement, name: string, fallback: string): string {
  probe.style.setProperty('color', fallback);
  probe.style.setProperty('color', `var(${name}, ${fallback})`);
  const said = getComputedStyle(probe).color;
  const numbers = (said.match(/-?[\d.]+(?:e-?\d+)?%?/g) ?? []).slice(0, 3);
  if (numbers.length < 3) {
    return fallback;
  }
  const whole = said.startsWith('rgb');
  const [r, g, b] = numbers.map((text) => (text.endsWith('%') ? (Number.parseFloat(text) / 100) * 255 : whole ? Number(text) : Number(text) * 255)).map((value) => Math.max(0, Math.min(255, Math.round(value))));
  return `rgb(${r ?? 0}, ${g ?? 0}, ${b ?? 0})`;
}

const NO_MARK: Marked = { selected: undefined, path: new Set(), hits: new Set(), searching: false, env: undefined };

export class WorldView implements World {
  readonly element = h('div', { class: 'world', tabindex: '0', role: 'application', 'aria-roledescription': 'picture', 'data-state': 'empty' });
  private readonly layer = h('div', { class: 'wd-signs' });
  /** The lines from the signs that stand higher than their place down to their things. */
  private readonly leads = document.createElementNS(SVG, 'path');
  private readonly note = h('p', { class: 'wd-note', role: 'status', hidden: true });
  private readonly probe = h('i', { class: 'wd-probe', 'aria-hidden': 'true' });
  private readonly engine: Engine;
  private plan: WorldPlan | undefined;
  private things = new Map<string, Thing>();
  private signs: Sign[] = [];
  private marked: Marked = NO_MARK;
  private pointed: string | undefined;
  private lens: Lens | undefined;
  private view: View = { x: 0, z: 0, turn: 0, tilt: 0.9, away: 80 };
  private goal: View = { ...this.view };
  private speed: View = { x: 0, z: 0, turn: 0, tilt: 0, away: 0 };
  private home: View | undefined;
  private limits: Limits | undefined;
  private flight: { from: View; to: View; start: number } | undefined;
  /** The camera was moved by hand: from then on it goes nowhere by itself. */
  private byHand = false;
  /** When each ship left, by the id of the environment it sails to. */
  private trips = new Map<string, number>();
  private frame = 0;
  private last = 0;
  private shadows = true;
  private lost: ReturnType<typeof setTimeout> | undefined;
  private gone = false;
  private serial = 0;
  private readonly watcher = new ResizeObserver(() => this.resized());
  private readonly seen = (): void => {
    if (document.hidden) {
      this.rest();
    } else {
      this.want();
    }
  };

  /** Throws where the window cannot draw in three dimensions. */
  constructor(private readonly host: WorldHost) {
    this.engine = new Engine(
      () => this.contextLost(),
      () => this.contextBack(),
    );
    this.engine.canvas.classList.add('wd-canvas');
    this.engine.canvas.setAttribute('aria-hidden', 'true');
    const lines = document.createElementNS(SVG, 'svg');
    lines.setAttribute('class', 'wd-leads');
    lines.setAttribute('aria-hidden', 'true');
    lines.append(this.leads);
    this.element.append(this.engine.canvas, lines, this.layer, this.note, this.probe);
    this.wirePointer();
    this.element.addEventListener('keydown', (event) => this.key(event));
    this.watcher.observe(this.element);
    document.addEventListener('visibilitychange', this.seen);
  }

  // ----- what is drawn -----

  draw(model: WorksModel, laid: WorksLayout, extra: (part: Part) => Extra, said: string): void {
    const first = this.plan === undefined;
    const plan = worldPlan(model, laid);
    const was = this.plan?.bounds;
    // Another repository is another world: the camera does not stay where a hand left it.
    const known = plan.things.filter((thing) => this.things.has(thing.id)).length;
    if (!first && known < Math.min(this.things.size, plan.things.length) / 2) {
      this.byHand = false;
    }
    this.plan = plan;
    this.things = new Map(plan.things.map((thing) => [thing.id, thing]));
    this.element.setAttribute('aria-label', said);
    this.engine.build(plan, this.palette(), this.night());
    this.shadows = true;
    this.serial = 0;
    this.signs = [
      ...plan.things.map((thing): Sign => {
        const element = this.sign(thing, thing.part === undefined ? {} : extra(thing.part));
        element.id = `world-${++this.serial}`;
        return { id: thing.id, element, x: thing.x, y: thing.height + (thing.roof === true ? 0.9 : 0) + 0.3, z: thing.z, rank: thing.rank, thing, width: 0, height: 0, state: undefined, said: 'all' };
      }),
      ...plan.boards.map((board): Sign => ({ id: board.id, element: h('div', { class: `wd-sign wd-board${board.quiet === true ? ' quiet' : ''}` }, h('strong', {}, exact(board.text)), board.sub !== undefined && h('span', {}, exact(board.sub))), x: board.x, y: board.y, z: board.z, rank: board.rank, width: 0, height: 0, state: undefined, said: 'all' })),
    ];
    // A fold that was opened by its button is gone with it: the focus stays with the picture.
    const within = this.layer.contains(document.activeElement);
    this.layer.replaceChildren(...this.signs.map((sign) => sign.element));
    if (within) {
      this.element.focus({ preventScroll: true });
    }
    for (const sign of this.signs) {
      sign.width = sign.element.offsetWidth;
      sign.height = sign.element.offsetHeight;
    }
    // The name of a place can stand without what is said of it, where there is little room.
    const places = this.signs.filter((sign) => sign.thing === undefined && sign.element.childElementCount > 1);
    places.forEach((sign) => sign.element.classList.add('brief'));
    places.forEach((sign) => (sign.brief = sign.element.offsetWidth));
    places.forEach((sign) => sign.element.classList.remove('brief'));
    this.pointed = undefined;
    const same = was !== undefined && was.minX === plan.bounds.minX && was.maxX === plan.bounds.maxX && was.minZ === plan.bounds.minZ && was.maxZ === plan.bounds.maxZ;
    this.frameUp(first || (!same && !this.byHand));
    this.relight(true);
    this.element.dataset['things'] = String(plan.things.length);
    this.want();
  }

  private sign(thing: Thing, extra: Extra): HTMLElement {
    const fold = thing.fold;
    const part = thing.part;
    if (part === undefined) {
      // A fold is a button of its own: Tab leads to it from the picture, and Enter opens it.
      return h('button', { type: 'button', class: 'wd-sign wd-more', 'data-id': thing.id, 'data-fold': fold?.key, 'aria-expanded': String(fold?.open === true), 'aria-label': fold?.said, title: fold?.said }, fold?.text ?? '');
    }
    const note = part.missing === true ? 'missing' : part.outdated === true ? 'old' : part.moving === true ? 'moves' : '';
    const said = partSaid(part, { ...(extra.badge === undefined ? {} : { badge: extra.badge.title }), ...(extra.deep === true ? { deep: true } : {}) });
    const classes = ['wd-sign', `kind-${part.kind}`, part.blocked === true ? 'blocked' : '', part.guessed === true ? 'guessed' : '', part.built === true ? 'built' : ''].filter((name) => name !== '').join(' ');
    // What is to be noticed stands behind the name, in a word or a sign, never in colour alone.
    const mark = extra.badge !== undefined ? h('span', { class: `wk-plan ${extra.badge.tone}` }, extra.badge.text) : part.blocked === true ? h('span', { class: 'wk-mark err' }, icon('noEntry')) : note !== '' ? h('span', { class: `wk-mark ${note === 'missing' ? 'err' : 'warn'}` }, note) : part.problems > 0 ? h('span', { class: 'wk-mark warn' }, icon('problem')) : false;
    return h('div', { class: classes, role: 'button', 'data-id': thing.id, 'aria-label': said, title: said }, h('span', { class: 'wd-name' }, exact(thing.name)), mark);
  }

  private night(): boolean {
    return document.body.classList.contains('vscode-dark');
  }

  /** The colours of the kinds as the works have them, read from the page. */
  private palette(): Palette {
    const read = (name: string, fallback: string): string => colourOf(this.probe, name, fallback);
    return { component: read('--k-component', '#b180d7'), package: read('--k-package', '#d18616'), image: read('--k-image', '#3794ff'), run: read('--k-run', '#89d185'), module: read('--k-module', '#11a8cd'), blocked: read('--k-blocked', '#f14c4c'), accent: read('--accent', '#ffb13b') };
  }

  look(): void {
    const plan = this.plan;
    if (plan !== undefined) {
      // The colours of the kinds are part of what was built, so it is built anew.
      this.engine.build(plan, this.palette(), this.night());
      this.shadows = true;
      this.relight(true);
    }
    this.want();
  }

  // ----- the room, and where the camera may be -----

  private resized(): void {
    const [width, height] = [this.element.clientWidth, this.element.clientHeight];
    if (width === 0 || height === 0 || (this.lens?.width === width && this.lens.height === height)) {
      return;
    }
    this.lens = { fov: FOV, width, height };
    this.engine.resize(width, height);
    this.frameUp(!this.byHand);
    this.want();
  }

  /** Works out how the whole is seen and what the camera may do. With `go`, the camera is put there. */
  private frameUp(go: boolean): void {
    const [plan, lens] = [this.plan, this.lens];
    if (plan === undefined || lens === undefined) {
      return;
    }
    // Every island whole, and not the empty water between the corners of them all.
    const height = plan.bounds.height;
    const boxes = plan.grounds.map((ground) => ({ minX: ground.x - ground.width / 2 - 1, maxX: ground.x + ground.width / 2 + 1, minZ: ground.z - ground.depth / 2 - 1, maxZ: ground.z + ground.depth / 2 + 1, height }));
    this.home = wholeBest(plan.barrier === undefined ? boxes : [...boxes, { minX: plan.barrier.x - 1, maxX: plan.barrier.x + 1, minZ: plan.barrier.from, maxZ: plan.barrier.to, height: 1 }], lens);
    this.limits = limitsFor(plan.bounds, this.home);
    if (go) {
      this.flight = undefined;
      this.view = { ...this.home };
      this.goal = { ...this.home };
    } else {
      this.goal = bounded(this.goal, this.limits);
    }
  }

  fit(): void {
    this.byHand = false;
    this.frameUp(false);
    if (this.home !== undefined) {
      this.fly(this.home);
    }
  }

  zoomBy(factor: number): void {
    this.zoomAt(factor);
  }

  private zoomAt(factor: number, at?: { readonly x: number; readonly y: number }): void {
    const [limits, lens, home] = [this.limits, this.lens, this.home];
    if (limits === undefined || lens === undefined || home === undefined) {
      return;
    }
    this.byHand = true;
    this.flight = undefined;
    const before = this.goal.away;
    const away = Math.max(limits.away[0], Math.min(limits.away[1], before * factor));
    const real = away / before;
    if (real < 1 && at !== undefined) {
      // Nearer to what the pointer is on: that point stays where it is on the page.
      const spot = waterAt(this.goal, lens, at.x, at.y);
      if (spot !== undefined) {
        this.goal.x = spot.x + (this.goal.x - spot.x) * real;
        this.goal.z = spot.z + (this.goal.z - spot.z) * real;
      }
    } else if (real > 1) {
      // Farther away leads back to the whole: at the farthest, it is in the middle again.
      const back = Math.min(1, (away - before) / Math.max(0.001, home.away - before));
      this.goal.x += (home.x - this.goal.x) * back;
      this.goal.z += (home.z - this.goal.z) * back;
    }
    this.goal.away = away;
    this.goal = bounded(this.goal, limits);
    this.want();
  }

  turnBy(angle: number, tilt = 0): void {
    if (this.limits === undefined) {
      return;
    }
    this.byHand = true;
    this.flight = undefined;
    this.goal = bounded({ ...this.goal, turn: this.goal.turn + angle, tilt: this.goal.tilt + tilt }, this.limits);
    this.want();
  }

  /** A change of place: a long curve to where it is going, or there at once where nothing is to move. */
  private fly(to: View): void {
    const target = this.limits === undefined ? to : bounded(to, this.limits);
    this.speed = { x: 0, z: 0, turn: 0, tilt: 0, away: 0 };
    this.goal = { ...target };
    if (still()) {
      this.flight = undefined;
      this.view = { ...target };
    } else {
      this.flight = { from: { ...this.view }, to: { ...target }, start: performance.now() };
    }
    this.want();
  }

  reveal(id: string): void {
    const [thing, lens, plan, home] = [this.things.get(id), this.lens, this.plan, this.home];
    if (thing === undefined || lens === undefined || plan === undefined || home === undefined) {
      return;
    }
    if (this.byHand) {
      // Where the camera was put by hand it stays, unless what is picked is out of sight.
      const seen = projector(this.goal, lens)(thing.x, thing.height, thing.z);
      if (!seen.ahead || seen.x < 60 || seen.x > lens.width - 60 || seen.y < 50 || seen.y > lens.height - 30) {
        this.fly({ ...this.goal, x: thing.x, z: thing.z });
      }
      return;
    }
    // Otherwise it goes to what is picked and what belongs to its way, and no nearer than is calm.
    const way = plan.things.filter((one) => one.id === id || this.marked.path.has(one.id));
    const box = {
      minX: Math.min(...way.map((one) => one.x - one.width / 2)) - 5,
      maxX: Math.max(...way.map((one) => one.x + one.width / 2)) + 5,
      minZ: Math.min(...way.map((one) => one.z - one.depth / 2)) - 4,
      maxZ: Math.max(...way.map((one) => one.z + one.depth / 2)) + 4,
      height: plan.bounds.height,
    };
    const near = whole([box], lens, { turn: this.goal.turn, tilt: this.goal.tilt });
    this.fly(near.away >= home.away * 0.92 ? home : { ...near, away: Math.max(near.away, Math.min(home.away, 34)) });
  }

  // ----- what is picked, found and pointed at -----

  mark(marked: Marked): void {
    const letGo = this.marked.selected !== undefined && marked.selected === undefined;
    this.marked = marked;
    this.relight(true);
    if (letGo && !this.byHand && this.home !== undefined) {
      this.fly(this.home);
    }
    this.want();
  }

  private point(id: string | undefined): void {
    if (id === this.pointed) {
      return;
    }
    this.pointed = id;
    this.element.classList.toggle('pointing', id !== undefined);
    this.relight(false);
    this.want();
  }

  /** Says to the picture and to the signs what is lit and what steps back. With `sail`, ships leave anew. */
  private relight(sail: boolean): void {
    const plan = this.plan;
    if (plan === undefined) {
      return;
    }
    const { selected, path, hits, searching, env } = this.marked;
    const focused = selected !== undefined;
    const dim = new Set<string>();
    for (const sign of this.signs) {
      const thing = sign.thing;
      if (thing === undefined) {
        continue;
      }
      const part = thing.part;
      const environments = part?.node?.environments ?? [];
      const other = env !== undefined && part !== undefined && (part.kind === 'stack' ? environments.length > 0 && !environments.includes(env) : part.kind === 'environment' && part.title !== env);
      const on = focused && path.has(thing.id);
      const hit = hits.has(thing.id);
      const back = other || (focused ? !on : searching && !hit);
      if (back) {
        dim.add(thing.id);
      }
      const list = sign.element.classList;
      list.toggle('sel', thing.id === selected);
      list.toggle('on', on);
      list.toggle('hit', hit);
      list.toggle('back', back);
      list.toggle('near', thing.id === this.pointed);
    }
    const pointed = this.pointed;
    // As in the works: what is built and delivered is always drawn, every other way when its end
    // is pointed at, and with something picked only the ways that belong to it.
    const lit = plan.lanes.filter((lane) => (focused ? path.has(lane.to) && lane.from.some((id) => path.has(id)) : lane.main && !searching) || (pointed !== undefined && (lane.to === pointed || lane.from.includes(pointed))));
    this.engine.light({ selected, dim, lanes: new Set(lit.map((lane) => lane.id)) });
    const active = selected === undefined ? undefined : this.signs.find((sign) => sign.id === selected);
    if (active === undefined) {
      this.element.removeAttribute('aria-activedescendant');
    } else {
      this.element.setAttribute('aria-activedescendant', active.element.id);
    }
    // A delivery that is lit is sailed: one ship to every environment on the way.
    const ports = [...new Set(lit.filter((lane) => lane.ship && focused && path.has(lane.to)).map((lane) => lane.to))];
    const same = ports.length === this.trips.size && ports.every((port) => this.trips.has(port));
    if (sail || !same) {
      if (!same) {
        const now = performance.now();
        this.trips = new Map(ports.map((port, index) => [port, still() ? -TRIP_MS : now + index * 240]));
      }
      this.sailed(performance.now());
    }
  }

  /** Puts the ships where they are by now. Says whether one is still under way. */
  private sailed(now: number): boolean {
    const far = new Map([...this.trips].map(([port, start]) => [port, ease(Math.max(0, Math.min(1, (now - start) / TRIP_MS)))] as const));
    this.engine.sail(far);
    this.shadows = true;
    return [...far.values()].some((value) => value < 1);
  }

  // ----- drawing: one picture when something moved, and none otherwise -----

  private want(): void {
    if (this.frame === 0 && !this.gone && !document.hidden && this.element.dataset['state'] !== 'lost') {
      this.frame = requestAnimationFrame((now) => this.tick(now));
    }
  }

  private rest(): void {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
    this.last = 0;
  }

  private tick(now: number): void {
    this.frame = 0;
    const [lens, limits] = [this.lens, this.limits];
    if (lens === undefined || limits === undefined || this.plan === undefined) {
      return;
    }
    const dt = this.last === 0 ? 1 / 60 : Math.min(0.1, (now - this.last) / 1000);
    this.last = now;
    let moving = false;
    if (this.flight !== undefined) {
      const t = Math.min(1, (now - this.flight.start) / FLIGHT_MS);
      this.view = between(this.flight.from, this.flight.to, ease(t));
      if (t >= 1) {
        this.flight = undefined;
      } else {
        moving = true;
      }
    } else if (this.dragging === undefined) {
      if (still()) {
        this.view = { ...this.goal };
      } else {
        moving = spring(this.view, this.goal, this.speed, dt);
      }
    }
    if (this.trips.size > 0 && this.sailed(now)) {
      moving = true;
    }
    this.engine.render(this.view, this.shadows);
    this.shadows = false;
    this.place(lens);
    const cost = this.engine.cost;
    Object.assign(this.element.dataset, { state: 'drawn', frames: String(this.engine.frames), calls: String(cost.calls), triangles: String(cost.triangles) });
    if (moving) {
      this.want();
    } else {
      this.last = 0;
    }
  }

  /** Puts every sign where its thing is on the page, and decides which of them have room. */
  private place(lens: Lens): void {
    const see = projector(this.view, lens);
    const { selected, path, hits } = this.marked;
    const boxes: SignBox[] = this.signs.map((sign) => {
      const seen = see(sign.x, sign.y, sign.z);
      const more = sign.id === selected ? 1000 : sign.id === this.pointed ? 800 : path.has(sign.id) && selected !== undefined ? 500 : hits.has(sign.id) ? 300 : 0;
      return { id: sign.id, x: seen.x, y: seen.y, width: sign.width, height: sign.height, rank: sign.rank + more, ahead: seen.ahead, ...(sign.thing === undefined ? { fixed: true } : {}), ...(sign.brief === undefined ? {} : { brief: sign.brief }) };
    });
    const placed = placeSigns(boxes, lens, new Map(this.signs.map((sign) => [sign.id, sign.state ?? 'out'] as const)));
    let leads = '';
    for (const [index, sign] of this.signs.entries()) {
      const at = placed.get(sign.id);
      if (at === undefined) {
        continue;
      }
      if (at.raised > 0) {
        const x = Math.round(boxes[index]?.x ?? 0) + 0.5;
        leads += `M${x} ${Math.round(at.top + sign.height)}V${Math.round((boxes[index]?.y ?? 0) - 2)}`;
      }
      const said = at.brief === true ? 'brief' : 'all';
      if (said !== sign.said) {
        sign.said = said;
        sign.element.classList.toggle('brief', said === 'brief');
      }
      if (at.state !== sign.state) {
        sign.state = at.state;
        sign.element.classList.toggle('pin', at.state === 'pin');
        sign.element.classList.toggle('out', at.state === 'out');
      }
      if (at.state !== 'out') {
        sign.element.style.setProperty('transform', `translate(${Math.round(at.left)}px, ${Math.round(at.top)}px)`);
      }
    }
    this.leads.setAttribute('d', leads);
  }

  // ----- the graphics system took the picture away -----

  private contextLost(): void {
    this.rest();
    this.element.dataset['state'] = 'lost';
    this.note.hidden = false;
    this.note.textContent = 'The graphics system took the picture away. It is drawn again as soon as it can be.';
    clearTimeout(this.lost);
    this.lost = setTimeout(() => this.host.failed(), LOST_MS);
  }

  private contextBack(): void {
    clearTimeout(this.lost);
    this.note.hidden = true;
    this.element.dataset['state'] = 'back';
    // What was made went with the old picture.
    this.look();
  }

  // ----- the pointer -----

  private dragging: { id: number; x: number; y: number; moved: boolean; move: boolean } | undefined;

  private wirePointer(): void {
    const canvas = this.engine.canvas;
    const local = (event: MouseEvent): { x: number; y: number } => {
      const box = canvas.getBoundingClientRect();
      return { x: event.clientX - box.left, y: event.clientY - box.top };
    };
    canvas.addEventListener('pointerdown', (event) => {
      if (event.button !== 0) {
        return;
      }
      this.dragging = { id: event.pointerId, x: event.clientX, y: event.clientY, moved: false, move: event.shiftKey };
    });
    canvas.addEventListener('pointermove', (event) => {
      const drag = this.dragging;
      const [lens, limits] = [this.lens, this.limits];
      if (drag?.id !== event.pointerId || lens === undefined || limits === undefined) {
        if (event.buttons === 0) {
          const at = local(event);
          this.point(this.engine.pick(at.x, at.y));
        }
        return;
      }
      const [dx, dy] = [event.clientX - drag.x, event.clientY - drag.y];
      if (!drag.moved && Math.hypot(dx, dy) < 4) {
        return;
      }
      if (!drag.moved) {
        drag.moved = true;
        canvas.setPointerCapture(event.pointerId);
        this.element.classList.add('dragging');
        this.flight = undefined;
        this.byHand = true;
        this.goal = { ...this.view };
      }
      drag.x = event.clientX;
      drag.y = event.clientY;
      const raw = { ...(this.pull ?? this.view) };
      if (drag.move) {
        // The water follows the hand: what was under the pointer stays under it.
        const scale = projector(this.view, lens)(this.view.x, 0, this.view.z).scale;
        const [across, down] = [-dx / scale, -dy / scale / Math.max(0.25, Math.cos(this.view.tilt))];
        raw.x += Math.cos(raw.turn) * across + Math.sin(raw.turn) * down;
        raw.z += -Math.sin(raw.turn) * across + Math.cos(raw.turn) * down;
      } else {
        raw.turn -= dx * 0.006;
        raw.tilt -= dy * 0.004;
      }
      this.pull = raw;
      // The picture follows the hand directly, and past a limit only a little.
      this.view = pulled(raw, limits);
      this.goal = bounded(raw, limits);
      this.speed = { x: 0, z: 0, turn: 0, tilt: 0, away: 0 };
      this.want();
    });
    const end = (event: PointerEvent): void => {
      const drag = this.dragging;
      if (drag?.id !== event.pointerId) {
        return;
      }
      this.dragging = undefined;
      this.pull = undefined;
      this.element.classList.remove('dragging');
      if (drag.moved || event.type === 'pointercancel') {
        // Let go past a limit, it comes back to it by itself.
        this.want();
        return;
      }
      const at = local(event);
      this.press(this.engine.pick(at.x, at.y));
    };
    canvas.addEventListener('pointerup', end);
    canvas.addEventListener('pointercancel', end);
    canvas.addEventListener('pointerleave', () => this.point(undefined));
    canvas.addEventListener('dblclick', (event) => {
      const at = local(event);
      const id = this.engine.pick(at.x, at.y);
      if (id !== undefined && this.things.get(id)?.part !== undefined) {
        this.host.enter(id);
      }
    });
    this.element.addEventListener(
      'wheel',
      (event) => {
        event.preventDefault();
        this.zoomAt(Math.exp(event.deltaY * (event.ctrlKey ? 0.01 : 0.0018)), local(event));
      },
      { passive: false },
    );
    const idOf = (event: Event): string | undefined => (event.target instanceof Element ? event.target.closest<HTMLElement>('[data-id]')?.dataset['id'] : undefined);
    this.layer.addEventListener('click', (event) => this.press(idOf(event)));
    this.layer.addEventListener('dblclick', (event) => {
      const id = idOf(event);
      if (id !== undefined && this.things.get(id)?.part !== undefined) {
        this.host.enter(id);
      }
    });
    this.layer.addEventListener('pointerover', (event) => this.point(idOf(event)));
    this.layer.addEventListener('pointerleave', () => this.point(undefined));
    // What has the focus is in sight, as what the pointer is on.
    this.layer.addEventListener('focusin', (event) => this.point(idOf(event)));
    this.layer.addEventListener('focusout', () => this.point(undefined));
  }

  /** Where the hand has pulled the camera to, before the limits were put on it. */
  private pull: View | undefined;

  /** Something was pressed: a fold opens, a thing is picked, and what was picked is let go. */
  private press(id: string | undefined): void {
    const fold = id === undefined ? undefined : this.things.get(id)?.fold;
    if (fold !== undefined) {
      return this.host.fold(fold.key);
    }
    this.host.pick(id === undefined || id === this.marked.selected ? undefined : id);
  }

  // ----- the keys -----

  private key(event: KeyboardEvent): void {
    // A key on the button of a fold is that button's.
    if (event.ctrlKey || event.metaKey || event.altKey || this.plan === undefined || event.target !== this.element) {
      return;
    }
    const step: Readonly<Record<string, readonly [number, number]>> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
    const way = step[event.key];
    const selected = this.marked.selected;
    if (way !== undefined && event.shiftKey) {
      // With Shift, the arrows turn and tilt the world itself.
      event.preventDefault();
      return this.turnBy(way[0] * 0.2, way[1] * 0.1);
    }
    if (way !== undefined) {
      event.preventDefault();
      const id = this.next(way[0], way[1]);
      if (id !== undefined) {
        this.host.pick(id);
      }
      return;
    }
    if (event.key === 'n' || event.key === 'N') {
      // One after the other, through every thing there is.
      event.preventDefault();
      const order = this.plan.order.filter((id) => this.things.get(id)?.part !== undefined);
      const at = selected === undefined ? -1 : order.indexOf(selected);
      const id = order[(at + (event.shiftKey ? (at < 0 ? 0 : -1) : 1) + order.length) % order.length];
      if (id !== undefined) {
        this.host.pick(id);
      }
    } else if (event.key === 'Escape' && selected !== undefined) {
      event.preventDefault();
      this.host.pick(undefined);
    } else if ((event.key === 'Enter' || event.key === ' ') && selected !== undefined) {
      event.preventDefault();
      this.host.enter(selected);
    } else if (event.key === '/') {
      event.preventDefault();
      this.host.search();
    } else if (event.key === '+' || event.key === '=') {
      event.preventDefault();
      this.zoomBy(1 / 1.25);
    } else if (event.key === '-') {
      event.preventDefault();
      this.zoomBy(1.25);
    } else if (event.key === '0') {
      event.preventDefault();
      this.fit();
    }
  }

  /** The thing next to what is picked in the direction of an arrow key, as the page shows them. */
  private next(dx: number, dy: number): string | undefined {
    const lens = this.lens;
    if (lens === undefined) {
      return undefined;
    }
    const see = projector(this.goal, lens);
    const points = this.signs.filter((sign) => sign.thing?.part !== undefined).map((sign) => ({ id: sign.id, ...see(sign.x, sign.y, sign.z) }));
    const current = this.marked.selected;
    if (current === undefined || !points.some((point) => point.id === current)) {
      // The first key picks where the eye begins: the first hall of the pipeline.
      return (this.plan?.things.find((thing) => thing.form === 'hall') ?? this.plan?.things.find((thing) => thing.part !== undefined))?.id;
    }
    return nextOnPage(points, current, dx, dy);
  }

  dispose(): void {
    this.gone = true;
    this.rest();
    clearTimeout(this.lost);
    this.watcher.disconnect();
    document.removeEventListener('visibilitychange', this.seen);
    this.engine.dispose();
    this.layer.replaceChildren();
    this.signs = [];
    this.element.remove();
  }
}
