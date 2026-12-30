// A whole folder as a network of lines: every component, package or image that more than one
// repository has to do with is a line. It starts where the thing is made and stops at every
// repository that uses it, with the version that is named there.
//
// Many repositories are folded by the group they are in on the server, many lines by how
// much they are shared: the picture keeps its size, and what is folded is one press away.

import type { MapEdge, MapNode, RepoMap } from './workbench';
import { listed } from './mapWorks';

export type LineKind = 'component' | 'package' | 'image' | 'module' | 'files';
export type StopState = 'current' | 'old' | 'moves' | 'missing' | 'plain';

export interface Stop {
  /** The repository that uses it. */
  readonly repo: string;
  /** The version as it is named there. */
  readonly version: string;
  readonly state: StopState;
  readonly newest?: string;
  readonly guessed: boolean;
  readonly blocked: boolean;
  readonly edge: MapEdge;
}
export interface Line {
  /** The id of the node the line is about. */
  readonly id: string;
  readonly kind: LineKind;
  readonly title: string;
  readonly node: MapNode;
  /** The repository that makes it, if the map has it. */
  readonly origin?: MapNode;
  /** Where it comes from, in words: the repository, the registry, or that it is not known. */
  readonly from: string;
  readonly newest?: string;
  readonly stops: readonly Stop[];
}
export interface LinesModel {
  readonly lines: readonly Line[];
  /** Every repository a line stops at. */
  readonly repos: readonly MapNode[];
  readonly byId: ReadonlyMap<string, MapNode>;
}

const KIND_ORDER: readonly LineKind[] = ['component', 'files', 'package', 'module', 'image'];
const KIND_NAME: Readonly<Record<LineKind, string>> = { component: 'component', files: 'pipeline files', package: 'package', module: 'Terraform module', image: 'image' };

/** The version of an edge without the sign it is written with. */
export function versionOf(label: string | undefined): string {
  return (label ?? '').replace(/^([@:]|\?ref=)/, '');
}

function stateOf(edge: MapEdge): StopState {
  if (edge.state === 'missing') {
    return 'missing';
  }
  if (edge.state === 'outdated') {
    return 'old';
  }
  if (edge.state === 'moving' || edge.pin === 'moving') {
    return 'moves';
  }
  return edge.state === 'current' ? 'current' : 'plain';
}

function short(label: string): string {
  const parts = label.split('/');
  return parts.length <= 2 ? label : parts.slice(-2).join('/');
}

/** Puts the lines of a folder together from its map. */
export function linesModel(map: RepoMap): LinesModel {
  const byId = new Map(map.nodes.map((node) => [node.id, node]));
  const makers = new Map<string, MapNode>();
  const stackOwner = new Map<string, string>();
  const registryOf = new Map<string, MapNode>();
  for (const edge of map.edges) {
    const [from, to] = [byId.get(edge.from), byId.get(edge.to)];
    if (from === undefined || to === undefined) {
      continue;
    }
    if (edge.kind === 'publishes' && from.kind === 'repository' && !makers.has(to.id)) {
      makers.set(to.id, from);
    } else if (edge.kind === 'stack' && from.kind === 'repository') {
      stackOwner.set(to.id, from.id);
    } else if (edge.kind === 'reaches' && to.kind === 'registry') {
      registryOf.set(from.id, to);
    }
  }
  const stops = new Map<string, Map<string, Stop>>();
  const kinds = new Map<string, LineKind>();
  for (const edge of map.edges) {
    const to = byId.get(edge.to);
    const kind: LineKind | undefined =
      edge.kind === 'component' && to?.kind === 'component' ? 'component' : edge.kind === 'package' ? 'package' : edge.kind === 'image' && to?.kind === 'image' ? 'image' : edge.kind === 'module' && to?.kind === 'module' ? 'module' : edge.kind === 'includes' && to?.kind === 'repository' ? 'files' : undefined;
    // A module is called by a stack: the stop is at the repository the stack is written in.
    const user = byId.get(edge.from)?.kind === 'stack' ? stackOwner.get(edge.from) : edge.from;
    if (kind === undefined || to === undefined || user === undefined || byId.get(user)?.kind !== 'repository') {
      continue;
    }
    if (user === makers.get(to.id)?.id || user === to.id) {
      continue;
    }
    kinds.set(to.id, kinds.get(to.id) ?? kind);
    const at = stops.get(to.id) ?? new Map<string, Stop>();
    const known = at.get(user);
    const next: Stop = { repo: user, version: versionOf(edge.label), state: stateOf(edge), ...(edge.newest === undefined ? {} : { newest: edge.newest }), guessed: edge.certainty === 'guessed', blocked: edge.blocked === true, edge };
    // Named twice in one repository: the stop that needs a look counts.
    const weight = (stop: Stop): number => ['plain', 'current', 'moves', 'old', 'missing'].indexOf(stop.state);
    if (known === undefined || weight(next) > weight(known)) {
      at.set(user, next);
    }
    stops.set(to.id, at);
  }
  const lines: Line[] = [];
  for (const [id, at] of stops) {
    const node = byId.get(id);
    const kind = kinds.get(id);
    if (node === undefined || kind === undefined) {
      continue;
    }
    const origin = kind === 'files' ? node : makers.get(id);
    const registry = registryOf.get(id);
    const all = [...at.values()].sort((a, b) => (byId.get(a.repo)?.label ?? '').localeCompare(byId.get(b.repo)?.label ?? ''));
    const newest = all.find((stop) => stop.newest !== undefined)?.newest ?? (kind === 'files' ? undefined : node.version);
    const host = node.detail;
    // Where it comes from stands below its name, so a component is called by its own name.
    const title = kind === 'image' && host !== undefined && node.label.startsWith(`${host}/`) ? node.label.slice(host.length + 1) : kind === 'files' ? short(node.label) : kind === 'component' && origin !== undefined && node.label.startsWith(`${origin.label}/`) ? node.label.slice(origin.label.length + 1) : node.label;
    lines.push({ id, kind, title, node, ...(origin === undefined ? {} : { origin }), from: origin !== undefined ? origin.label : registry !== undefined ? registry.label : 'made outside this folder', ...(newest === undefined ? {} : { newest }), stops: all });
  }
  lines.sort((a, b) => Number(b.stops.length > 1) - Number(a.stops.length > 1) || KIND_ORDER.indexOf(a.kind) - KIND_ORDER.indexOf(b.kind) || b.stops.length - a.stops.length || a.title.localeCompare(b.title));
  const used = new Set(lines.flatMap((line) => line.stops.map((stop) => stop.repo)));
  const repos = map.nodes.filter((node) => used.has(node.id)).sort((a, b) => a.label.localeCompare(b.label));
  return { lines, repos, byId };
}

// ----- the picture -----

export interface Column {
  /** The id of the repository, or `space:<name>` for a folded group. */
  readonly id: string;
  readonly x: number;
  readonly width: number;
  readonly label: string;
  /** The repositories it stands for: more than one where a group is folded. */
  readonly repos: readonly string[];
}
export interface Placed {
  readonly x: number;
  readonly y: number;
  readonly column: string;
  readonly stops: readonly Stop[];
  /** The worst of what stops here. */
  readonly state: StopState;
  readonly text: string;
  readonly note: string;
}
export interface Row {
  readonly line: Line;
  readonly y: number;
  /** The box at the start of the line. */
  readonly box: { readonly x: number; readonly y: number; readonly width: number; readonly height: number };
  readonly from: number;
  readonly to: number;
  readonly stops: readonly Placed[];
}
export interface Space {
  readonly key: string;
  readonly label: string;
  readonly x: number;
  readonly width: number;
  readonly count: number;
  readonly folded: boolean;
  /** Whether it can be folded and unfolded at all. */
  readonly folds: boolean;
}
export interface LinesFold {
  readonly key: string;
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly text: string;
  readonly open: boolean;
}
export interface LinesLayout {
  readonly width: number;
  readonly height: number;
  readonly head: number;
  readonly columns: readonly Column[];
  readonly spaces: readonly Space[];
  readonly rows: readonly Row[];
  readonly folds: readonly LinesFold[];
}
export interface LinesOptions {
  readonly open?: ReadonlySet<string>;
  readonly keep?: ReadonlySet<string>;
  /** The repository one stands in: its column comes first. */
  readonly home?: string;
}

export const LINE = { pad: 16, box: 216, boxHeight: 44, row: 66, column: 112, head: 70 } as const;
const MOST_LINES = 12;
const FOLD_SPACES_FROM = 12;
const WEIGHT: readonly StopState[] = ['plain', 'current', 'moves', 'old', 'missing'];

function spaceOf(node: MapNode): string {
  const cut = node.label.lastIndexOf('/');
  return cut > 0 ? node.label.slice(0, cut) : '';
}

/** The words below a stop: its version, and whether it is behind or moves. */
export function stopWords(stop: Stop): { text: string; note: string } {
  const version = stop.version === '' ? (stop.state === 'moves' ? 'newest' : '') : stop.version;
  return { text: version, note: stop.state === 'old' ? 'old' : stop.state === 'moves' ? 'moves' : stop.state === 'missing' ? 'missing' : stop.blocked ? 'blocked' : '' };
}

/** Lays the lines out. The same model and options always give the same picture. */
export function linesLayout(model: LinesModel, options: LinesOptions = {}): LinesLayout {
  const open = options.open ?? new Set<string>();
  const keep = options.keep ?? new Set<string>();
  const shared = model.lines.filter((line) => line.stops.length > 1 || keep.has(line.id));
  const single = model.lines.filter((line) => line.stops.length <= 1 && !keep.has(line.id));
  const some = open.has('lines:more') ? shared : shared.filter((line, index) => index < MOST_LINES || keep.has(line.id));
  const lines = [...some, ...(open.has('lines:single') ? single : [])];
  const stopped = new Set(lines.flatMap((line) => line.stops.map((stop) => stop.repo)));
  const repos = model.repos.filter((repo) => stopped.has(repo.id));

  // ----- the columns: repositories, by the group they are in -----
  const homeNode = options.home === undefined ? undefined : model.byId.get(options.home);
  const homeSpace = homeNode === undefined ? undefined : spaceOf(homeNode);
  // The group one stands in comes first, and in it the repository itself.
  const names = [...new Set(repos.map(spaceOf))].sort((a, b) => Number(b === homeSpace) - Number(a === homeSpace) || a.localeCompare(b));
  const columns: Column[] = [];
  const spaces: Space[] = [];
  const columnOf = new Map<string, string>();
  let x = LINE.pad + LINE.box + 28;
  for (const name of names) {
    const members = repos.filter((repo) => spaceOf(repo) === name).sort((a, b) => Number(b.id === options.home) - Number(a.id === options.home) || a.label.localeCompare(b.label));
    const key = `space:${name}`;
    const folds = repos.length > FOLD_SPACES_FROM && members.length > 2;
    const folded = folds && !open.has(key) && !members.some((repo) => keep.has(repo.id));
    const left = x;
    if (folded) {
      columns.push({ id: key, x: x + LINE.column / 2, width: LINE.column, label: `${members.length} repositories`, repos: members.map((repo) => repo.id) });
      members.forEach((repo) => columnOf.set(repo.id, key));
      x += LINE.column;
    } else {
      for (const repo of members) {
        columns.push({ id: repo.id, x: x + LINE.column / 2, width: LINE.column, label: repo.label.slice(name === '' ? 0 : name.length + 1), repos: [repo.id] });
        columnOf.set(repo.id, repo.id);
        x += LINE.column;
      }
    }
    spaces.push({ key, label: name === '' ? 'no group' : name, x: left, width: x - left, count: members.length, folded, folds });
    x += 12;
  }
  const right = Math.max(x - 12, LINE.pad + LINE.box + 28 + 240);

  // ----- the rows -----
  const columnX = new Map(columns.map((column) => [column.id, column.x]));
  const rows: Row[] = [];
  let y = LINE.head + 30;
  for (const line of lines) {
    const at = new Map<string, Stop[]>();
    for (const stop of line.stops) {
      const column = columnOf.get(stop.repo);
      if (column !== undefined) {
        at.set(column, [...(at.get(column) ?? []), stop]);
      }
    }
    const placed: Placed[] = [...at.entries()]
      .map(([column, stops]) => {
        const worst = stops.reduce((a, b) => (WEIGHT.indexOf(b.state) > WEIGHT.indexOf(a.state) ? b : a));
        const first = stops[0];
        const behind = stops.filter((stop) => stop.state === 'old' || stop.state === 'missing').length;
        const moving = stops.filter((stop) => stop.state === 'moves').length;
        const words = stops.length === 1 && first !== undefined ? stopWords(first) : { text: `${stops.length} use it`, note: behind > 0 ? `${behind} old` : moving > 0 ? `${moving} move` : '' };
        return { x: columnX.get(column) ?? 0, y, column, stops, state: worst.state, ...words };
      })
      .sort((a, b) => a.x - b.x);
    const from = LINE.pad + LINE.box;
    rows.push({ line, y, box: { x: LINE.pad, y: y - LINE.boxHeight / 2, width: LINE.box, height: LINE.boxHeight }, from, to: Math.max(from, ...placed.map((stop) => stop.x)), stops: placed });
    y += LINE.row;
  }
  const folds: LinesFold[] = [];
  const fold = (key: string, hidden: number, text: string): void => {
    if (hidden > 0 || open.has(key)) {
      folds.push({ key, x: LINE.pad, y: y - 16, width: 320, height: 26, text: open.has(key) ? `Show fewer: ${text}` : `+ ${hidden} ${text}`, open: open.has(key) });
      y += 34;
    }
  };
  fold('lines:more', shared.length - some.length, 'more shared');
  fold('lines:single', single.length, 'used by one repository only');
  return { width: right + LINE.pad, height: y - 8, head: LINE.head, columns, spaces, rows, folds };
}

/** What a line, or a repository on it, says in a sentence or two. */
export function linesWords(model: LinesModel, id: string): { title: string; text: string } | undefined {
  const line = model.lines.find((one) => one.id === id);
  const label = (repo: string): string => model.byId.get(repo)?.label ?? repo;
  if (line !== undefined) {
    const old = line.stops.filter((stop) => stop.state === 'old');
    const moving = line.stops.filter((stop) => stop.state === 'moves');
    const missing = line.stops.filter((stop) => stop.state === 'missing');
    const made = line.kind === 'files' ? `Pipeline files of ${line.node.label}.` : line.origin !== undefined ? `A ${KIND_NAME[line.kind]} made in ${line.origin.label}.` : `A ${KIND_NAME[line.kind]} from ${line.from}.`;
    const users = line.stops.length === 1 ? `${label(line.stops[0]?.repo ?? '')} uses it.` : `${line.stops.length} repositories here use it.`;
    const behind = old.length === 0 ? '' : ` ${listed(old.map((stop) => `${label(stop.repo)} (${stop.version})`), 3)} ${old.length === 1 ? 'is' : 'are'} behind${line.newest === undefined ? '' : `: the newest is ${line.newest}`}.`;
    const moves = moving.length === 0 ? '' : ` ${listed(moving.map((stop) => label(stop.repo)), 3)} ${moving.length === 1 ? 'takes' : 'take'} a new version without a change there.`;
    const gone = missing.length === 0 ? '' : ` ${listed(missing.map((stop) => `${label(stop.repo)} (${stop.version})`), 3)} ${missing.length === 1 ? 'names' : 'name'} a version that does not exist.`;
    return { title: line.title, text: `${made} ${users}${behind}${moves}${gone}` };
  }
  const repo = model.byId.get(id);
  if (repo?.kind !== 'repository') {
    return undefined;
  }
  const taken = model.lines.filter((one) => one.stops.some((stop) => stop.repo === id));
  const made = model.lines.filter((one) => one.origin?.id === id);
  const old = taken.filter((one) => one.stops.some((stop) => stop.repo === id && (stop.state === 'old' || stop.state === 'missing')));
  const counts = KIND_ORDER.map((kind) => [kind, taken.filter((one) => one.kind === kind).length] as const).filter(([, count]) => count > 0).map(([kind, count]) => `${count} ${count === 1 ? KIND_NAME[kind] : kind === 'files' ? 'sets of pipeline files' : `${KIND_NAME[kind]}s`}`);
  return {
    title: repo.label,
    text: `${taken.length === 0 ? 'Takes nothing that is on these lines.' : `Takes ${listed(counts)}.`}${old.length === 0 ? '' : ` Behind with ${listed(old.map((one) => one.title), 3)}.`}${made.length === 0 ? '' : ` Makes ${listed(made.map((one) => one.title), 3)} for others.`}`,
  };
}

/** What is lit when a line or a repository is picked: the lines, and the repositories on them. */
export function linesPath(model: LinesModel, id: string): Set<string> {
  const path = new Set<string>([id]);
  const line = model.lines.find((one) => one.id === id);
  if (line !== undefined) {
    line.stops.forEach((stop) => path.add(stop.repo));
    if (line.origin !== undefined) {
      path.add(line.origin.id);
    }
    return path;
  }
  for (const one of model.lines) {
    if (one.origin?.id === id || one.stops.some((stop) => stop.repo === id)) {
      path.add(one.id);
    }
  }
  return path;
}

/** The questions the lines can answer. */
export function linesAsks(model: LinesModel): { id: string; text: string }[] {
  const asks: { id: string; text: string }[] = [];
  const most = (kind: LineKind): Line | undefined => model.lines.filter((line) => line.kind === kind && line.stops.length > 1).sort((a, b) => b.stops.length - a.stops.length)[0];
  const component = most('component');
  if (component !== undefined) {
    asks.push({ id: component.id, text: `Who uses the component ${component.title.split('/').pop() ?? component.title}?` });
  }
  const pack = most('package');
  if (pack !== undefined) {
    asks.push({ id: pack.id, text: `Who uses ${pack.title}?` });
  }
  const image = most('image');
  if (image !== undefined) {
    asks.push({ id: image.id, text: `Who builds on ${image.title.split('/').pop() ?? image.title}?` });
  }
  const behind = [...model.lines].sort((a, b) => b.stops.filter((stop) => stop.state === 'old').length - a.stops.filter((stop) => stop.state === 'old').length)[0];
  if (behind?.stops.some((stop) => stop.state === 'old') === true && !asks.some((ask) => ask.id === behind.id)) {
    asks.push({ id: behind.id, text: `Where is ${behind.title.split('/').pop() ?? behind.title} behind?` });
  }
  return asks.slice(0, 4);
}
