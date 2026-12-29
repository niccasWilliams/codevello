// Where the things of a map stand: in layers from left to right, from what uses to what is
// used, with the internet beyond a border at the far right. Nothing here draws; the page
// draws what this places, and a test can say where everything is.
//
// It stays quick with hundreds of repositories: many of one group fold into one entry, a
// long layer wraps into columns, and the page asks which entries a window on it touches.

import type { Certainty, MapEdge, MapNode, RepoMap } from './workbench';

export const NODE_WIDTH = 212;
export const NODE_HEIGHT = 40;
const GAP_X = 60;
const GAP_Y = 16;
const PITCH = NODE_HEIGHT + GAP_Y;
/** Room beside a bow at the edge of the picture, for the width of its line and its arrow. */
const BOW_ROOM = 10;
/** How far from a box an edge passes that goes above or below a whole layer. */
const CLEAR = 14;
const COLUMN_GAP = 16;
/** Rows in one column of a layer; a longer layer wraps. */
const MAX_ROWS = 12;
/** The most layers inside the border. */
const MAX_LAYERS = 5;
/** Room at the border, where an edge that is blocked ends. */
const BORDER_GAP = 56;
/** How much of the internet is drawn when nothing of it is used: enough for its name. */
const BORDER_ROOM = 96;
/** A map up to this size is shown whole; above it, groups begin folded. */
export const FOLD_FROM = 48;
/** Fewer than this never fold: a group of two is clearer as two. */
const GROUP_MIN = 4;

export interface Group {
  readonly key: string;
  readonly label: string;
  readonly count: number;
  /** Findings of everything in it, counted. */
  readonly problems: number;
}

export interface Placed {
  readonly id: string;
  readonly x: number;
  readonly y: number;
  readonly layer: number;
  /** Beyond the border. */
  readonly outside: boolean;
  readonly node?: MapNode;
  /** Several nodes folded into one entry. */
  readonly group?: Group;
  /** The group it belongs to, folded or not. */
  readonly groupKey: string;
}

export interface Routed {
  readonly id: string;
  readonly from: string;
  readonly to: string;
  /**
   * Where it runs: its start, and then for every piece two points that bend it and its end.
   * It never runs behind a box that is not one of its ends: past the layers between, it goes
   * through a gap between two rows, or above or below all of them.
   */
  readonly path: readonly number[];
  /** Where it visibly stops, when the environment does not let it through. */
  readonly stop?: { readonly x: number; readonly y: number };
  readonly blocked: boolean;
  readonly certainty: Certainty;
  readonly moving: boolean;
  /** The edges of the map it stands for; several where a group is folded. */
  readonly edges: readonly MapEdge[];
}

export interface Layout {
  readonly nodes: readonly Placed[];
  readonly edges: readonly Routed[];
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
  /** Where the border to the internet runs. */
  readonly borderX: number;
  /** The groups there are, for a list of them to fold and unfold. */
  readonly groups: readonly (Group & { readonly folded: boolean })[];
}

export interface Rect {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

/** The group a node belongs to: repositories by the group they are in on the server, the rest by kind. */
export function groupOf(node: MapNode): { key: string; label: string } {
  if (node.kind === 'repository') {
    const cut = node.label.lastIndexOf('/');
    const space = cut > 0 ? node.label.slice(0, cut) : '';
    return space === '' ? { key: 'repository:', label: 'Repositories' } : { key: `repository:${space}`, label: space };
  }
  const names: Readonly<Record<Exclude<MapNode['kind'], 'repository'>, string>> = {
    component: 'Components',
    package: 'Packages',
    image: 'Images',
    registry: 'Registries',
    internet: 'Internet',
    artifact: 'Artifacts',
    stack: 'Terraform stacks',
    module: 'Terraform modules',
  };
  return { key: node.kind, label: names[node.kind] };
}

interface Entry {
  readonly id: string;
  readonly groupKey: string;
  readonly node?: MapNode;
  readonly group?: Group;
  readonly outside: boolean;
  readonly sort: string;
}

export interface LayoutOptions {
  /** Groups the user unfolded or folded, by key; what is not named follows the size of the map. */
  readonly folded?: ReadonlyMap<string, boolean>;
  /** Nodes that stay in sight whatever is folded: the repository one stands in, the one in focus. */
  readonly keep?: ReadonlySet<string>;
  /** The window the map is looked at through. With it, the layers suit its shape. */
  readonly window?: { readonly width: number; readonly height: number };
}

/** Lays the map out. The same map and options always give the same picture. */
export function layout(map: RepoMap, options: LayoutOptions = {}): Layout {
  const keep = options.keep ?? new Set<string>();
  const members = new Map<string, MapNode[]>();
  const labels = new Map<string, string>();
  for (const node of map.nodes) {
    const { key, label } = groupOf(node);
    labels.set(key, label);
    members.set(key, [...(members.get(key) ?? []), node]);
  }
  const large = map.nodes.length > FOLD_FROM;
  const isFolded = (key: string): boolean => {
    const size = members.get(key)?.length ?? 0;
    return key !== 'internet' && size >= GROUP_MIN && (options.folded?.get(key) ?? large);
  };

  // Every node is drawn as itself, or as the folded group it is in.
  const shownAs = new Map<string, string>();
  const entries = new Map<string, Entry>();
  for (const [key, nodes] of members) {
    const folded = isFolded(key);
    const inGroup = folded ? nodes.filter((node) => !keep.has(node.id)) : [];
    if (inGroup.length > 0) {
      const id = `group:${key}`;
      const problems = inGroup.reduce((sum, node) => sum + node.findings.length, 0);
      entries.set(id, { id, groupKey: key, group: { key, label: labels.get(key) ?? key, count: inGroup.length, problems }, outside: false, sort: `0${key}` });
      for (const node of inGroup) {
        shownAs.set(node.id, id);
      }
    }
    for (const node of nodes) {
      if (!shownAs.has(node.id)) {
        shownAs.set(node.id, node.id);
        entries.set(node.id, { id: node.id, groupKey: key, node, outside: node.kind === 'internet', sort: `1${key}\u0000${node.label}` });
      }
    }
  }

  // Edges between what is drawn; several between the same two become one.
  const bundles = new Map<string, MapEdge[]>();
  for (const edge of map.edges) {
    const [from, to] = [shownAs.get(edge.from), shownAs.get(edge.to)];
    if (from === undefined || to === undefined || from === to) {
      continue;
    }
    const id = `${from}\u0000${to}`;
    bundles.set(id, [...(bundles.get(id) ?? []), edge]);
  }
  const links = [...bundles.entries()].map(([id, edges]) => {
    const [from = '', to = ''] = id.split('\u0000');
    return { id, from, to, edges };
  });

  const layers = layersOf([...entries.values()], links, options.window);
  const columns = order([...entries.values()], layers, links);

  // Coordinates: a layer is a block of columns, centred on the middle line. All columns of
  // a layer share their rows, so a gap between two rows is free from one side to the other.
  const placed = new Map<string, Placed>();
  const bands: Band[] = [];
  const cells = new Map<string, { band: Band; col: number }>();
  let x = 0;
  let borderX = 0;
  let [top, bottom, left] = [0, 0, 0];
  columns.forEach((column, layer) => {
    const outside = column.some((entry) => entry.outside);
    if (outside) {
      borderX = x - GAP_X + (GAP_X + BORDER_GAP) / 2;
      x += BORDER_GAP;
    }
    const wraps = Math.max(1, Math.ceil(column.length / MAX_ROWS));
    const rows = Math.ceil(column.length / wraps);
    const band: Band = { x, right: x + wraps * (NODE_WIDTH + COLUMN_GAP) - COLUMN_GAP, cols: wraps, rows, top: -((rows - 1) / 2) * PITCH - NODE_HEIGHT / 2 };
    bands.push(band);
    column.forEach((entry, index) => {
      const [col, row] = [Math.floor(index / rows), index % rows];
      const inColumn = Math.min(rows, column.length - col * rows);
      const y = band.top + (row + Math.floor((rows - inColumn) / 2)) * PITCH;
      cells.set(entry.id, { band, col });
      placed.set(entry.id, {
        id: entry.id,
        x: x + col * (NODE_WIDTH + COLUMN_GAP),
        y,
        layer,
        outside: entry.outside,
        groupKey: entry.groupKey,
        ...(entry.node === undefined ? {} : { node: entry.node }),
        ...(entry.group === undefined ? {} : { group: entry.group }),
      });
      top = Math.min(top, y);
      bottom = Math.max(bottom, y + NODE_HEIGHT);
    });
    x += wraps * (NODE_WIDTH + COLUMN_GAP) - COLUMN_GAP + GAP_X;
  });
  const right = Math.max(NODE_WIDTH, x - GAP_X);
  if (borderX === 0) {
    // Nothing reaches out: the border still stands, at the end of what there is.
    borderX = right + BORDER_GAP / 2;
  }

  const routed = links.map((link): Routed | undefined => {
    const [from, to] = [placed.get(link.from), placed.get(link.to)];
    const [start, end] = [cells.get(link.from), cells.get(link.to)];
    if (from === undefined || to === undefined || start === undefined || end === undefined) {
      return undefined;
    }
    const forward = to.x > from.x;
    const path = route(from, to, start, end, bands);
    const [x2 = 0, y2 = 0] = path.slice(-2);
    const blocked = link.edges.every((edge) => edge.blocked === true);
    const crosses = !from.outside && to.outside;
    const stop = !blocked ? undefined : crosses ? { x: borderX, y: at(path, borderX) } : { x: x2 - (forward ? 18 : -18), y: y2 };
    for (let index = 1; index < path.length; index += 2) {
      top = Math.min(top, (path[index] ?? 0) - GAP_Y / 2);
      bottom = Math.max(bottom, (path[index] ?? 0) + GAP_Y / 2);
    }
    // What bows out to the left of the first column belongs to the picture as well: the
    // middle of a bend is where it reaches furthest.
    for (let index = 0; index + 7 < path.length; index += 6) {
      const middle = ((path[index] ?? 0) + 3 * (path[index + 2] ?? 0) + 3 * (path[index + 4] ?? 0) + (path[index + 6] ?? 0)) / 8;
      left = Math.min(left, middle - BOW_ROOM);
    }
    return {
      id: link.id,
      from: link.from,
      to: link.to,
      path,
      ...(stop === undefined ? {} : { stop }),
      blocked,
      certainty: link.edges.every((edge) => edge.certainty === 'guessed') ? 'guessed' : link.edges.some((edge) => edge.certainty === 'read') ? 'read' : 'stated',
      moving: link.edges.some((edge) => edge.pin === 'moving'),
      edges: link.edges,
    };
  });

  return {
    nodes: [...placed.values()],
    edges: routed.filter((edge): edge is Routed => edge !== undefined),
    left,
    top,
    // Beyond the border there is always room for its name, also when nothing stands there.
    width: Math.max(right, borderX + BORDER_ROOM) - left,
    height: bottom - top,
    borderX,
    groups: [...members.entries()]
      .filter(([key, nodes]) => key !== 'internet' && nodes.length >= GROUP_MIN)
      .map(([key, nodes]) => ({ key, label: labels.get(key) ?? key, count: nodes.length, problems: nodes.reduce((sum, node) => sum + node.findings.length, 0), folded: isFolded(key) })),
  };
}

/** The rows and columns of one layer: where its boxes stand, and so where the gaps between them are. */
interface Band {
  readonly x: number;
  readonly right: number;
  readonly cols: number;
  readonly rows: number;
  /** The top of its first row. */
  readonly top: number;
}

/** The free height nearest to `wanted` at which a layer can be passed: a gap between two rows, or beyond them. */
function lane(band: Band, wanted: number): number {
  const [above, below] = [band.top - CLEAR, band.top + band.rows * PITCH - GAP_Y + CLEAR];
  if (wanted <= above || wanted >= below) {
    return wanted;
  }
  const gap = Math.round((wanted - band.top + GAP_Y / 2) / PITCH);
  return gap <= 0 ? above : gap >= band.rows ? below : band.top + gap * PITCH - GAP_Y / 2;
}

/**
 * The way of an edge. Between neighbours it is one bend in the room between them. Past other
 * boxes it runs straight through a gap between their rows, and bends only in the room between
 * layers and columns, so nothing ever lies on it. In one column it bows out to the left.
 */
function route(from: Placed, to: Placed, start: { band: Band; col: number }, end: { band: Band; col: number }, bands: readonly Band[]): number[] {
  const [y1, y2] = [from.y + NODE_HEIGHT / 2, to.y + NODE_HEIGHT / 2];
  if (to.x === from.x) {
    // The room to the left of a first column is wide, between two columns it is narrow.
    const bow = start.col === 0 ? 48 : 14;
    return [from.x, y1, from.x - bow, y1, to.x - bow, y2, to.x, y2];
  }
  const forward = to.x > from.x;
  const [left, right] = forward ? [start, end] : [end, start];
  const columnX = (band: Band, col: number): number => band.x + col * (NODE_WIDTH + COLUMN_GAP);
  // What stands between the two, from left to right: the rest of the left layer, whole
  // layers, and the columns of the right layer that come before its own.
  const between: { left: number; right: number; band: Band }[] = [];
  if (left.band === right.band) {
    if (right.col - left.col > 1) {
      between.push({ left: columnX(left.band, left.col + 1), right: columnX(left.band, right.col - 1) + NODE_WIDTH, band: left.band });
    }
  } else {
    if (left.col < left.band.cols - 1) {
      between.push({ left: columnX(left.band, left.col + 1), right: left.band.right, band: left.band });
    }
    between.push(...bands.filter((band) => band.x > left.band.x && band.x < right.band.x).map((band) => ({ left: band.x, right: band.right, band })));
    if (right.col > 0) {
      between.push({ left: right.band.x, right: columnX(right.band, right.col - 1) + NODE_WIDTH, band: right.band });
    }
  }
  const [x1, x2] = forward ? [from.x + NODE_WIDTH, to.x] : [from.x, to.x + NODE_WIDTH];
  const way = forward ? 1 : -1;
  const path = [x1, y1];
  let [x, y] = [x1, y1];
  const bend = (toX: number, toY: number): void => {
    const room = Math.abs(toX - x);
    const reach = Math.min(room, Math.max(32, room / 2)) * way;
    path.push(x + reach, y, toX - reach, toY, toX, toY);
    [x, y] = [toX, toY];
  };
  for (const span of forward ? between : [...between].reverse()) {
    // A folded group has a second sheet behind it that reaches a little further.
    const [into, out] = forward ? [span.left - 2, span.right + 6] : [span.right + 6, span.left - 2];
    const middle = (span.left + span.right) / 2;
    const height = lane(span.band, y + ((y2 - y) * (middle - x)) / (x2 - x));
    bend(into, height);
    path.push(into + (out - into) / 3, height, into + ((out - into) * 2) / 3, height, out, height);
    x = out;
  }
  bend(x2, y2);
  return path;
}

/** The height of an edge at `x`, near enough for where it meets the border. */
function at(path: readonly number[], x: number): number {
  for (let index = 0; index + 7 < path.length; index += 6) {
    const [x1 = 0, y1 = 0, c1x = 0, c1y = 0, c2x = 0, c2y = 0, x2 = 0, y2 = 0] = path.slice(index, index + 8);
    if (x < Math.min(x1, x2) || x > Math.max(x1, x2)) {
      continue;
    }
    const rising = x2 >= x1;
    let [low, high] = [0, 1];
    for (let step = 0; step < 16; step += 1) {
      const t = (low + high) / 2;
      const u = 1 - t;
      const here = u * u * u * x1 + 3 * u * u * t * c1x + 3 * u * t * t * c2x + t * t * t * x2;
      if (here < x === rising) {
        low = t;
      } else {
        high = t;
      }
    }
    const t = (low + high) / 2;
    const u = 1 - t;
    return u * u * u * y1 + 3 * u * u * t * c1y + 3 * u * t * t * c2y + t * t * t * y2;
  }
  return path[path.length - 1] ?? 0;
}

interface Link {
  readonly from: string;
  readonly to: string;
}

/** The layer of each entry: one more than the furthest thing that uses it. A circle is cut where it closes. */
function layersOf(entries: readonly Entry[], links: readonly Link[], window?: { readonly width: number; readonly height: number }): Map<string, number> {
  const sorted = [...entries].sort((a, b) => (a.sort < b.sort ? -1 : a.sort > b.sort ? 1 : 0));
  const out = new Map<string, string[]>();
  for (const link of links) {
    out.set(link.from, [...(out.get(link.from) ?? []), link.to]);
  }
  // First the edges that close a circle are found and left out, walking without recursion:
  // a chain as long as the map would be deeper than a stack allows.
  const state = new Map<string, 'open' | 'done'>();
  const closing = new Set<string>();
  for (const root of sorted) {
    if (state.has(root.id)) {
      continue;
    }
    const stack: { id: string; next: number }[] = [{ id: root.id, next: 0 }];
    state.set(root.id, 'open');
    for (let top = stack[stack.length - 1]; top !== undefined; top = stack[stack.length - 1]) {
      const target = (out.get(top.id) ?? [])[top.next];
      if (target === undefined) {
        state.set(top.id, 'done');
        stack.pop();
        continue;
      }
      top.next += 1;
      if (state.get(target) === 'open') {
        closing.add(`${top.id}\u0000${target}`);
      } else if (!state.has(target)) {
        state.set(target, 'open');
        stack.push({ id: target, next: 0 });
      }
    }
  }
  // Then every entry is placed once all that use it are: each edge is looked at once.
  const waitsFor = new Map<string, number>();
  const kept = links.filter((link) => !closing.has(`${link.from}\u0000${link.to}`));
  for (const link of kept) {
    waitsFor.set(link.to, (waitsFor.get(link.to) ?? 0) + 1);
  }
  const layer = new Map<string, number>();
  const ready = sorted.filter((entry) => !waitsFor.has(entry.id)).map((entry) => entry.id);
  for (let id = ready.shift(); id !== undefined; id = ready.shift()) {
    const here = layer.get(id) ?? 0;
    layer.set(id, here);
    for (const target of out.get(id) ?? []) {
      if (closing.has(`${id}\u0000${target}`)) {
        continue;
      }
      layer.set(target, Math.max(layer.get(target) ?? 0, here + 1));
      const left = (waitsFor.get(target) ?? 1) - 1;
      waitsFor.set(target, left);
      if (left === 0) {
        ready.push(target);
      }
    }
  }
  // The internet stands beyond everything else, in a layer of its own.
  const inside = Math.max(0, ...sorted.filter((entry) => !entry.outside).map((entry) => layer.get(entry.id) ?? 0));
  // A long chain would make a picture many times wider than it is tall, and nothing in it
  // could be read. Beyond a few layers, neighbours share one: the direction stays, left to
  // right, and what then stands in the same layer is joined by a bow at its side.
  const most = Math.min(inside, MAX_LAYERS - 1);
  const squeezed = (at: number, last: number): number => (inside <= last ? at : Math.round((at * last) / inside));
  // A wide and flat map in a window that is not: with fewer layers it stands taller and
  // narrower, and more of it can be read at once. The size at which the whole map fits says
  // which number of layers suits the window; fewer are taken only where that gains something.
  const fits = (last: number): number => {
    const counts: (number | undefined)[] = [];
    let beyond = 0;
    for (const entry of sorted) {
      if (entry.outside) {
        beyond += 1;
      } else {
        const at = squeezed(layer.get(entry.id) ?? 0, last);
        counts[at] = (counts[at] ?? 0) + 1;
      }
    }
    const blocks = [...Array.from(counts, (count) => count ?? 0).filter((count) => count > 0), ...(beyond > 0 ? [beyond] : [])];
    const wide = blocks.reduce((sum, count) => sum + Math.ceil(count / MAX_ROWS) * (NODE_WIDTH + COLUMN_GAP) - COLUMN_GAP + GAP_X, 0) - GAP_X + BORDER_GAP + (beyond > 0 ? 0 : BORDER_ROOM);
    const tall = Math.max(1, ...blocks.map((count) => Math.ceil(count / Math.ceil(count / MAX_ROWS)))) * PITCH;
    return window === undefined ? 0 : Math.min(1.1, (window.width - 64) / wide, (window.height - 88) / tall);
  };
  let last = most;
  if (window !== undefined && window.width > 0 && window.height > 0) {
    for (let fewer = most - 1; fewer >= 1; fewer -= 1) {
      if (fits(fewer) > fits(last) * 1.1) {
        last = fewer;
      }
    }
  }
  const result = new Map<string, number>();
  for (const entry of sorted) {
    result.set(entry.id, entry.outside ? last + 1 : squeezed(layer.get(entry.id) ?? 0, last));
  }
  return result;
}

/** The entries of each layer from top to bottom, so that edges cross as little as a few sweeps manage. */
function order(entries: readonly Entry[], layers: ReadonlyMap<string, number>, links: readonly Link[]): Entry[][] {
  const columns: (Entry[] | undefined)[] = [];
  for (const entry of [...entries].sort((a, b) => (a.sort < b.sort ? -1 : a.sort > b.sort ? 1 : 0))) {
    const layer = layers.get(entry.id) ?? 0;
    (columns[layer] ??= []).push(entry);
  }
  const dense = Array.from(columns, (column) => column ?? []).filter((column) => column.length > 0);
  const neighbours = new Map<string, string[]>();
  for (const link of links) {
    neighbours.set(link.from, [...(neighbours.get(link.from) ?? []), link.to]);
    neighbours.set(link.to, [...(neighbours.get(link.to) ?? []), link.from]);
  }
  const position = new Map<string, number>();
  const number = (): void => dense.forEach((column) => column.forEach((entry, index) => position.set(entry.id, index / Math.max(1, column.length - 1))));
  number();
  // Each entry moves towards the middle of what it is tied to, first left to right, then back.
  for (let sweep = 0; sweep < 4; sweep += 1) {
    const walk = sweep % 2 === 0 ? dense : [...dense].reverse();
    for (const column of walk) {
      const weight = new Map<string, number>();
      column.forEach((entry, index) => {
        const tied = (neighbours.get(entry.id) ?? []).map((id) => position.get(id)).filter((at): at is number => at !== undefined);
        weight.set(entry.id, tied.length === 0 ? index / Math.max(1, column.length - 1) : tied.reduce((sum, at) => sum + at, 0) / tied.length);
      });
      column.sort((a, b) => (weight.get(a.id) ?? 0) - (weight.get(b.id) ?? 0) || (a.sort < b.sort ? -1 : 1));
      number();
    }
  }
  return dense;
}

/** What of the layout a window on it touches, with some room around: only that is drawn. */
export function touching(all: Layout, window: Rect, margin = 120): { nodes: Placed[]; edges: Routed[] } {
  const [left, right, top, bottom] = [window.x - margin, window.x + window.width + margin, window.y - margin, window.y + window.height + margin];
  return {
    nodes: all.nodes.filter((node) => node.x + NODE_WIDTH >= left && node.x <= right && node.y + NODE_HEIGHT >= top && node.y <= bottom),
    edges: all.edges.filter((edge) => {
      // The points that bend it lie around it, so what holds them all holds the edge.
      let [x1, y1, x2, y2] = [Infinity, Infinity, -Infinity, -Infinity];
      for (let index = 0; index + 1 < edge.path.length; index += 2) {
        const [x, y] = [edge.path[index] ?? 0, edge.path[index + 1] ?? 0];
        [x1, y1, x2, y2] = [Math.min(x1, x), Math.min(y1, y), Math.max(x2, x), Math.max(y2, y)];
      }
      return x2 >= left && x1 <= right && y2 >= top && y1 <= bottom;
    }),
  };
}

/** Who hangs on what, for the light a node in focus throws. */
export interface Reach {
  /** Everything that would notice if `id` changed: what uses it, and what uses that. */
  dependents(id: string): Set<string>;
  /** What `id` itself uses, one step away. */
  uses(id: string): Set<string>;
  /** What uses `id` itself, one step away. */
  users(id: string): Set<string>;
}

export function reach(edges: readonly Pick<MapEdge, 'from' | 'to'>[]): Reach {
  const [users, used] = [new Map<string, string[]>(), new Map<string, string[]>()];
  for (const edge of edges) {
    users.set(edge.to, [...(users.get(edge.to) ?? []), edge.from]);
    used.set(edge.from, [...(used.get(edge.from) ?? []), edge.to]);
  }
  return {
    dependents: (id) => {
      const seen = new Set<string>();
      const waiting = [id];
      for (let next = waiting.pop(); next !== undefined; next = waiting.pop()) {
        for (const user of users.get(next) ?? []) {
          if (!seen.has(user) && user !== id) {
            seen.add(user);
            waiting.push(user);
          }
        }
      }
      return seen;
    },
    uses: (id) => new Set(used.get(id) ?? []),
    users: (id) => new Set(users.get(id) ?? []),
  };
}
