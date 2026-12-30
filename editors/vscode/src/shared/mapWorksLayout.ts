// Where everything of the works stands, and how the ways between them run.
//
// The picture is laid out at one size. The page shows it smaller where it has less room, and
// asks for a denser one, with more folded away, before it shrinks it far. Every zone carries
// its name above or below itself, so that the whole width is the picture's: building blocks
// at the top, the pipeline below them, the warehouses below that, and right of the pipeline
// where it runs.
//
// Every way runs at right angles through room that is kept free for it: a channel above the
// pipeline, one below it, a gutter left of every stage and a corridor left of where it runs.
// Three rules keep ways apart from boxes, from words and from one another:
//
//  - Upright stretches that belong to the pipeline stand at a multiple of eight, those that
//    belong to a shelf (a building block, a container) four beside one. They never coincide.
//  - Every net has a lane of its own in each channel, gutter and corridor, and a port of its
//    own at a job. A net is everything that comes from one thing, or goes to one.
//  - A way leaves a job at a multiple of eight from the top of the picture and arrives where
//    it runs four below one, so a way that goes straight across never lies on an arrival.

import { listed, type Part, type Store, type Way, type WorksModel } from './mapWorks';

export interface Point {
  readonly x: number;
  readonly y: number;
}
export interface Rect {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}
export interface Box extends Rect {
  readonly id: string;
  readonly part: Part;
  readonly shape: 'block' | 'chip' | 'job' | 'crate' | 'run' | 'made';
  /** What a job hands on that is no image, below it. */
  readonly tab?: string;
}
export interface Frame extends Rect {
  readonly kind: 'band' | 'tray' | 'store' | 'outside' | 'divider';
}
export interface Label extends Rect {
  readonly kind: 'zone' | 'aside' | 'stage' | 'owner' | 'bay' | 'store' | 'lot' | 'index' | 'note' | 'section' | 'tray';
  readonly text: string;
  readonly sub?: string;
  /** What it says in full, where there is room for less. */
  readonly said?: string;
  /** The part that is picked with it: the registry of a warehouse. */
  readonly id?: string;
}
/** Something folded away, to unfold with one press, or the way back. */
export interface Fold extends Rect {
  readonly key: string;
  readonly text: string;
  /** The same in full, for who cannot see how little room there was. */
  readonly said: string;
  readonly open: boolean;
}
export type Tone = 'component' | 'package' | 'module' | 'image' | 'run' | 'blocked';
export interface Wire {
  readonly id: string;
  /** The parts it comes from: more than one where a tray of packages has one way. */
  readonly from: readonly string[];
  readonly to: string;
  readonly net: string;
  readonly tone: Tone;
  readonly points: readonly Point[];
  /** The point at the border, where one side of the way is only what was meant. */
  readonly cut?: number;
  /** Which side of the cut never happens: jobs do not reach across the border. */
  readonly ghost?: 'before' | 'after';
  readonly guessed: boolean;
  /** A peg at the start and a plug at the end: a building block that is put in. */
  readonly plugged: boolean;
  /**
   * Part of how what is built here comes about and where it goes: the image a build starts
   * from, the build, the push into the registry, the delivery to an environment.
   */
  readonly main: boolean;
  readonly ways: readonly Way[];
}
export interface WorksLayout {
  readonly width: number;
  readonly height: number;
  readonly boxes: readonly Box[];
  readonly frames: readonly Frame[];
  readonly labels: readonly Label[];
  readonly folds: readonly Fold[];
  readonly wires: readonly Wire[];
  /** The border jobs cannot reach across, if something stands behind it: the top of that lot. */
  readonly border?: { readonly x: number; readonly y: number; readonly width: number };
}

export interface WorksOptions {
  /** What the user unfolded, by the key of the fold. */
  readonly open?: ReadonlySet<string>;
  /** Parts that stay in sight whatever is folded: what is picked. */
  readonly keep?: ReadonlySet<string>;
  /** How much is folded away to begin with: 0 shows the most, `DENSEST` the least. */
  readonly dense?: number;
}

const PAD = 10;
const LANE = 8;
/** A line of words. It is this high so that it holds them where the picture is shown smaller. */
const LINE = 18;
export const TILE = { width: 160, height: 44 } as const;
const CHIP = { width: 136, height: 40 } as const;
const JOB = { width: 132, height: 46, gap: 8, tab: 18 } as const;
const CRATE = { width: 156, height: 42, gap: 8, narrow: 140 } as const;
const RUN = { width: 156, height: 46, gap: 8 } as const;
const FOLD = { width: 72, height: 24 } as const;

interface Most {
  readonly jobs: number;
  readonly blocks: number;
  readonly modules: number;
  readonly chips: number;
  readonly web: number;
  readonly crates: number;
  readonly runs: number;
  readonly made: number;
  /** Whether a job shows below itself what it hands on that is no image. */
  readonly tabs: boolean;
}
const ROOMY: Most = { jobs: 7, blocks: 8, modules: 4, chips: 3, web: 2, crates: 4, runs: 7, made: 5, tabs: true };
const MOST: readonly Most[] = [ROOMY, { jobs: 5, blocks: 6, modules: 3, chips: 2, web: 1, crates: 3, runs: 5, made: 3, tabs: false }, { jobs: 3, blocks: 4, modules: 2, chips: 1, web: 1, crates: 2, runs: 4, made: 2, tabs: false }];
/** The densest picture there is: `dense` counts from 0 to this. */
export const DENSEST = MOST.length - 1;

/** The next place at or after `x` for an upright stretch: of the pipeline, or of a shelf. */
const snap = (x: number, shelf: boolean): number => Math.ceil((x - (shelf ? 4 : 0)) / 8) * 8 + (shelf ? 4 : 0);
/** The next height at or below `y` for the top of a job or of where it runs: seven below a multiple of eight. */
const rest = (y: number): number => Math.ceil((y - 7) / 8) * 8 + 7;

/** The parts that are shown while the rest is folded: what is kept, then what counts most, in the order they have. */
function pick<T extends { readonly id: string }>(parts: readonly T[], most: number, open: boolean, keep: ReadonlySet<string>, ...first: ((part: T) => boolean)[]): { shown: T[]; hidden: number } {
  if (open || parts.length <= most + 1) {
    return { shown: [...parts], hidden: 0 };
  }
  const chosen = new Set<string>(parts.filter((part) => keep.has(part.id)).map((part) => part.id));
  for (const part of [...first.flatMap((counts) => parts.filter(counts)), ...parts]) {
    if (chosen.size >= most) {
      break;
    }
    chosen.add(part.id);
  }
  return { shown: parts.filter((part) => chosen.has(part.id)), hidden: parts.length - chosen.size };
}

function unique<T>(values: readonly T[]): T[] {
  return [...new Set(values)];
}

interface Unit {
  readonly key: string;
  readonly tone: Tone;
  /** All the parts it stands for, shown or folded. */
  readonly ids: readonly string[];
  readonly shown: readonly Part[];
  readonly hidden: number;
  readonly tray?: string;
  readonly foot: string;
  width: number;
  height: number;
  x: number;
  y: number;
}

/** A way that is drawn: between two boxes that are in sight. */
interface Run {
  readonly net: string;
  readonly from: readonly string[];
  readonly to: string;
  readonly kind: 'block-job' | 'block-run' | 'image-job' | 'job-image' | 'job-run';
  readonly ways: Way[];
  readonly unit?: Unit;
}

export function ecosystem(part: Part): string {
  // `package:<ecosystem>:<name>` is how the program names a package.
  const parts = part.id.split(':');
  return parts.length >= 3 && parts[0] === 'package' && part.node?.kind === 'package' ? (parts[1] ?? '') : '';
}

/** What a tray of packages is called: by where its packages come from, if that is known. */
export const trayName = (name: string): string => (name === '' ? 'Packages' : `Packages \u00b7 ${name}`);

/**
 * How wide a box has to be for the names in it: as wide as the longest needs where the picture
 * is shown smallest and its letters are largest against the box, within bounds.
 */
function wide(parts: readonly Part[], least: number, most: number): number {
  const longest = Math.max(0, ...parts.map((part) => (part.brief ?? part.title).length));
  return Math.max(least, Math.min(most, Math.ceil((32 + longest * 9) / 4) * 4));
}

/** Whether a way is part of how what is built here comes about and where it goes. */
const leads = (way: Way): boolean => way.how === 'base' || way.how === 'builds' || way.how === 'pushes' || way.how === 'deploys';

/** Lays the works out. The same model and options always give the same picture. */
export function worksLayout(model: WorksModel, options: WorksOptions = {}): WorksLayout {
  const open = options.open ?? new Set<string>();
  const keep = options.keep ?? new Set<string>();
  const most = MOST[Math.max(0, Math.min(DENSEST, Math.round(options.dense ?? 0)))] ?? ROOMY;
  const boxes: Box[] = [];
  const frames: Frame[] = [];
  const labels: Label[] = [];
  const folds: Fold[] = [];
  const wires: Wire[] = [];
  const waysOf = (id: string): Way[] => model.ways.filter((way) => way.from === id || way.to === id);
  const busy = (part: Part): boolean => part.blocked === true || waysOf(part.id).length > 0;
  const leading = (part: Part): boolean => waysOf(part.id).some(leads);

  // ----- what is in sight -----
  const stages = model.stages.map((stage) => ({ name: stage.name, all: stage.jobs.length, ...pick(stage.jobs, most.jobs, open.has(`stage:${stage.name}`), keep, leading, busy) }));
  const units: Unit[] = [];
  const unit = (key: string, tone: Tone, ids: readonly string[], shown: readonly Part[], hidden: number, foot: string, tray?: string): void => {
    units.push({ key, tone, ids, shown, hidden, foot, ...(tray === undefined ? {} : { tray }), width: 0, height: 0, x: 0, y: 0 });
  };
  const plugs = pick(model.blocks.filter((block) => block.kind === 'component' || block.kind === 'files'), most.blocks, open.has('blocks:plug'), keep, leading, busy);
  plugs.shown.forEach((block) => unit(block.id, 'component', [block.id], [block], 0, block.foot ?? ''));
  const foreign = pick(model.blocks.filter((block) => block.kind === 'module'), most.modules, open.has('blocks:module'), keep, busy);
  foreign.shown.forEach((block) => unit(block.id, 'module', [block.id], [block], 0, block.foot ?? ''));
  const packages = model.blocks.filter((block) => block.kind === 'package');
  for (const name of unique(packages.map(ecosystem))) {
    const all = packages.filter((block) => ecosystem(block) === name);
    const some = pick(all, most.chips, open.has(`tray:${name}`), keep);
    unit(`tray:${name}`, 'package', all.map((block) => block.id), some.shown, some.hidden, '', trayName(name));
  }
  const web = pick(model.blocks.filter((block) => block.kind === 'web'), most.web, open.has('blocks:web'), keep);
  web.shown.forEach((block) => unit(block.id, 'blocked', [block.id], [block], 0, block.foot ?? ''));
  const lots = model.stores.map((store) => ({
    store,
    used: pick(store.used, most.crates, open.has(`${store.id}:used`), keep, leading, busy),
    built: pick(store.built, most.crates, open.has(`${store.id}:built`), keep, leading, busy),
  }));
  const runs = pick(model.runs, most.runs, open.has('runs'), keep, leading, busy);
  const made = pick([...model.products, ...model.modules], most.made, open.has('made'), keep, busy);
  const inSight = new Set<string>([...stages.flatMap((stage) => stage.shown), ...units.flatMap((one) => one.shown), ...lots.flatMap((lot) => [...lot.used.shown, ...lot.built.shown]), ...runs.shown, ...made.shown].map((part) => part.id));
  const unitOf = new Map<string, Unit>(units.flatMap((one) => one.ids.map((id) => [id, one] as const)));
  const stageOf = new Map<string, number>(stages.flatMap((stage, index) => stage.shown.map((job) => [job.id, index] as const)));

  // ----- the ways that are drawn, each in its net -----
  const byKey = new Map<string, Run>();
  for (const way of model.ways) {
    const [from, to] = [model.parts.get(way.from), model.parts.get(way.to)];
    // A plan brings nothing anywhere: it is told where it is picked, and no way is drawn for it.
    if (from === undefined || to === undefined || way.how === 'plans') {
      continue;
    }
    const source = unitOf.get(from.id);
    let run: Run | undefined;
    if (source !== undefined && to.kind === 'job' && inSight.has(to.id)) {
      run = { net: `a:${source.key}`, from: source.ids, to: to.id, kind: 'block-job', ways: [], unit: source };
    } else if (source !== undefined && to.kind === 'stack' && inSight.has(to.id)) {
      run = { net: `a:${source.key}`, from: source.ids, to: to.id, kind: 'block-run', ways: [], unit: source };
    } else if (from.kind === 'image' && to.kind === 'job' && inSight.has(from.id) && inSight.has(to.id)) {
      run = { net: `i:${from.id}`, from: [from.id], to: to.id, kind: 'image-job', ways: [] };
    } else if (from.kind === 'job' && to.kind === 'image' && inSight.has(from.id) && inSight.has(to.id)) {
      run = { net: `i:${to.id}`, from: [from.id], to: to.id, kind: 'job-image', ways: [] };
    } else if (from.kind === 'job' && inSight.has(from.id) && runs.shown.some((part) => part.id === to.id)) {
      run = { net: `r:${to.id}`, from: [from.id], to: to.id, kind: 'job-run', ways: [] };
    }
    if (run !== undefined) {
      // Building an image and pushing it is one way to it, and a tray has one way to a job.
      const key = `${run.kind}|${run.net}|${run.kind === 'block-job' || run.kind === 'block-run' ? '' : run.from[0]}|${run.to}`;
      const known = byKey.get(key) ?? run;
      known.ways.push(way);
      byKey.set(key, known);
    }
  }
  const all = [...byKey.values()];
  const intoJob = (id: string): Run[] => all.filter((run) => run.to === id && (run.kind === 'block-job' || run.kind === 'image-job'));
  const outOfJob = (id: string): Run[] => all.filter((run) => run.from[0] === id && (run.kind === 'job-image' || run.kind === 'job-run'));
  /** The ports of a box on one side, one for every net, from the top. */
  const ports = (list: readonly Run[]): string[] => unique([...list.filter((run) => run.net.startsWith('a:')), ...list.filter((run) => !run.net.startsWith('a:'))].map((run) => run.net));
  const jobHeight = (job: Part): number => Math.max(JOB.height, 22 + LANE * Math.max(ports(intoJob(job.id)).length, ports(outOfJob(job.id)).length));
  /** From the last stage, where it runs is straight across: no way around below the pipeline. */
  const isAcross = (run: Run): boolean => run.kind === 'job-run' && stageOf.get(run.from[0] ?? '') === stages.length - 1;
  const isBelow = (run: Run): boolean => run.kind === 'job-image' || (run.kind === 'job-run' && !isAcross(run));

  // ----- the lanes of every gutter: what leaves the stage before it, then what enters this one -----
  const gutters: string[][] = [];
  for (let index = 0; index <= stages.length; index += 1) {
    const out = unique(all.filter((run) => isBelow(run) && stageOf.get(run.from[0] ?? '') === index - 1).map((run) => run.net));
    const into = unique(all.filter((run) => (run.kind === 'block-job' || run.kind === 'image-job') && stageOf.get(run.to) === index).map((run) => run.net));
    gutters.push([...out.filter((net) => !into.includes(net)), ...out.filter((net) => into.includes(net)), ...into.filter((net) => !out.includes(net))]);
  }
  const sideLanes = unique(all.filter((run) => run.kind === 'block-run' || run.kind === 'job-run').map((run) => run.net));
  const upper = unique(all.filter((run) => run.net.startsWith('a:')).map((run) => run.net));
  const lower = unique(all.filter((run) => run.net.startsWith('i:') || isBelow(run)).map((run) => run.net));

  // ----- from left to right: a gutter, a stage, a gutter -----
  const mainX = PAD;
  const columns: { x: number }[] = [];
  const gutterLanes: Map<string, number>[] = [];
  let x = mainX + 2;
  for (let index = 0; index <= stages.length; index += 1) {
    const lanes = new Map<string, number>();
    let lane = snap(x + 8, false);
    for (const net of gutters[index] ?? []) {
      lanes.set(net, lane);
      lane += LANE;
    }
    gutterLanes.push(lanes);
    x = lane + (lanes.size === 0 ? 0 : 4);
    if (index < stages.length) {
      columns.push({ x });
      x += JOB.width;
    }
  }
  const hasStages = stages.length > 0;
  const bandRight = hasStages ? x + 4 : mainX + 330;

  // ----- the row of building blocks, under its name -----
  const foldTile = (key: string, hidden: number, at: Rect, what: string): void => {
    const isOpen = open.has(key);
    // Beside a row there is room for the number only: what it counts is said to who asks.
    const text = at.width < 120 ? `+${hidden}` : `+${hidden} more`;
    folds.push({ key, ...at, text: isOpen ? 'Fewer' : text, said: isOpen ? `Show fewer ${what}` : `${hidden} more ${what}`, open: isOpen });
  };
  for (const one of units) {
    if (one.tray === undefined) {
      one.width = wide(one.shown, TILE.width - 28, TILE.width + 48);
      one.height = TILE.height;
    } else {
      // Folded, a tray is one row with a narrow way to the rest. Unfolded it has rows.
      const isOpen = open.has(one.key);
      const cells = one.shown.length + (isOpen ? 1 : 0);
      const cols = Math.max(1, Math.min(cells, 4));
      one.width = 16 + cols * CHIP.width + (cols - 1) * 4 + (!isOpen && one.hidden > 0 ? FOLD.width + 4 : 0);
      one.height = LINE + 2 + Math.ceil(cells / cols) * (CHIP.height + 4);
    }
  }
  labels.push({ kind: 'zone', x: mainX, y: PAD, width: 330, height: LINE, text: 'Building blocks', sub: 'from other repositories' });
  const rowTop = PAD + LINE + 2;
  const rowBottom = rowTop + (units.length === 0 ? LINE + 4 : Math.max(LINE + TILE.height, ...units.map((one) => one.height)));
  let cursor = mainX;
  let blocksRight = mainX + 330;
  const placeUnits = (list: readonly Unit[], more: string, hidden: number, what: string): void => {
    let group: { foot: string; x: number; right: number } | undefined;
    const close = (): void => {
      if (group !== undefined && group.foot !== '') {
        labels.push({ kind: 'owner', x: group.x, y: rowBottom - TILE.height - LINE, width: group.right - group.x, height: LINE - 2, text: group.foot });
      }
      group = undefined;
    };
    for (const one of list) {
      one.x = cursor;
      one.y = rowBottom - one.height;
      if (group?.foot !== one.foot) {
        close();
        if (list.indexOf(one) > 0) {
          one.x = cursor += 6;
        }
        group = { foot: one.foot, x: one.x, right: one.x + one.width };
      }
      group.right = one.x + one.width;
      blocksRight = Math.max(blocksRight, group.right);
      cursor = one.x + one.width + 8;
    }
    close();
    if (more !== '') {
      foldTile(more, hidden, { x: cursor, y: rowBottom - (TILE.height + FOLD.height) / 2, width: FOLD.width, height: FOLD.height }, what);
      blocksRight = Math.max(blocksRight, cursor + FOLD.width);
      cursor += FOLD.width + 8;
    }
    if (list.length > 0 || more !== '') {
      cursor += 10;
    }
  };
  const more = (key: string, hidden: number): string => (hidden > 0 || open.has(key) ? key : '');
  placeUnits(units.filter((one) => one.tone === 'component'), more('blocks:plug', plugs.hidden), plugs.hidden, 'building blocks');
  placeUnits(units.filter((one) => one.tone === 'module'), more('blocks:module', foreign.hidden), foreign.hidden, 'modules');
  for (const one of units.filter((entry) => entry.tray !== undefined)) {
    one.x = cursor;
    one.y = rowBottom - one.height;
    blocksRight = Math.max(blocksRight, one.x + one.width);
    cursor += one.width + 18;
  }
  placeUnits(units.filter((one) => one.tone === 'blocked'), more('blocks:web', web.hidden), web.hidden, 'addresses');
  for (const one of units) {
    if (one.tray === undefined) {
      const part = one.shown[0];
      if (part !== undefined) {
        boxes.push({ id: part.id, part, shape: 'block', x: one.x, y: one.y, width: one.width, height: one.height });
      }
      continue;
    }
    frames.push({ kind: 'tray', x: one.x, y: one.y, width: one.width, height: one.height });
    labels.push({ kind: 'tray', x: one.x + 8, y: one.y + 1, width: one.width - 16, height: LINE - 1, text: one.tray });
    const isOpen = open.has(one.key);
    const cols = Math.max(1, Math.min(one.shown.length + (isOpen ? 1 : 0), 4));
    const cell = (index: number): Rect => ({ x: one.x + 8 + (index % cols) * (CHIP.width + 4), y: one.y + LINE + 2 + Math.floor(index / cols) * (CHIP.height + 4), width: CHIP.width, height: CHIP.height });
    one.shown.forEach((part, index) => boxes.push({ id: part.id, part, shape: 'chip', ...cell(index) }));
    if (isOpen) {
      foldTile(one.key, 0, cell(one.shown.length), 'packages');
    } else if (one.hidden > 0) {
      const last = cell(one.shown.length - 1);
      foldTile(one.key, one.hidden, { x: last.x + last.width + 4, y: last.y + (CHIP.height - FOLD.height) / 2, width: FOLD.width, height: FOLD.height }, 'packages');
    }
  }
  if (units.length === 0) {
    labels.push({ kind: 'note', x: mainX, y: rowTop + 2, width: 330, height: LINE, text: 'Nothing is taken from another repository.' });
  }

  // ----- the channel above, the pipeline, the channel below -----
  const upperTop = rowBottom + 10;
  const upperLane = new Map(upper.map((net, index) => [net, upperTop + index * LANE] as const));
  const bandTop = upperTop + Math.max(1, upper.length) * LANE;
  const jobsTop = rest(bandTop + 46);
  let stagesBottom = jobsTop + 24;
  const jobBox = new Map<string, Box>();
  stages.forEach((stage, index) => {
    const column = columns[index];
    if (column === undefined) {
      return;
    }
    labels.push({ kind: 'stage', x: column.x, y: bandTop + 25, width: JOB.width, height: LINE, text: stage.name, sub: stage.all === 1 ? '1 job' : `${stage.all} jobs` });
    let y = jobsTop;
    for (const job of stage.shown) {
      const tab = most.tabs && (job.job?.artifacts.length ?? 0) > 0 ? `hands on ${listed([...(job.job?.artifacts ?? [])], 2)}` : undefined;
      const height = jobHeight(job) + (tab === undefined ? 0 : JOB.tab);
      const box: Box = { id: job.id, part: job, shape: 'job', x: column.x, y, width: JOB.width, height, ...(tab === undefined ? {} : { tab }) };
      boxes.push(box);
      jobBox.set(job.id, box);
      stagesBottom = Math.max(stagesBottom, y + height);
      y = rest(y + height + JOB.gap);
    }
    const key = `stage:${stage.name}`;
    if (stage.hidden > 0 || (open.has(key) && stage.all > most.jobs + 1)) {
      foldTile(key, stage.hidden, { x: column.x, y, width: JOB.width, height: FOLD.height }, 'jobs');
      stagesBottom = Math.max(stagesBottom, y + FOLD.height);
    }
  });
  const bandBottom = stagesBottom + 10;
  frames.push({ kind: 'band', x: mainX, y: bandTop, width: bandRight - mainX, height: bandBottom - bandTop });
  // The name of the zone stands over the first stage and what is to say about it over the
  // second: between the stages, ways come down from the channel above.
  const jobCount = model.stages.reduce((sum, stage) => sum + stage.jobs.length, 0);
  // There is room for a count. Where not every job could be read, the count says that there are
  // more, and the whole of it is said to who asks.
  const isMore = model.cut || model.incomplete;
  const counted = `${jobCount === 1 && !isMore ? '1 job' : `${jobCount}${isMore ? '+' : ''} jobs`}, ${stages.length === 1 ? '1 stage' : `${stages.length} stages`}`;
  const about = !model.hasPipeline ? 'none in this repository' : counted;
  const why = [model.cut ? 'There are more jobs than are told.' : '', model.incomplete ? 'An include could not be read, so there may be more.' : ''].filter((one) => one !== '').join(' ');
  const aboutSaid = isMore && model.hasPipeline ? { said: `Pipeline: ${jobCount} jobs were read. ${why}` } : {};
  const [first, second] = [columns[0], columns[1]];
  if (first === undefined) {
    labels.push({ kind: 'zone', x: mainX + 12, y: bandTop + 5, width: 300, height: LINE, text: 'Pipeline', sub: about, ...aboutSaid });
    labels.push({ kind: 'note', x: mainX + 12, y: bandTop + 27, width: 300, height: 2 * LINE, text: model.hasPipeline ? 'The pipeline has no job that could be read.' : 'No pipeline is written here.', sub: model.hasPipeline ? 'Its files name none, or an include could not be followed.' : 'Jobs appear once there is a .gitlab-ci.yml.' });
  } else if (second === undefined) {
    labels.push({ kind: 'zone', x: first.x, y: bandTop + 5, width: JOB.width, height: LINE, text: 'Pipeline', sub: about, ...aboutSaid });
  } else {
    labels.push({ kind: 'zone', x: first.x, y: bandTop + 5, width: JOB.width, height: LINE, text: 'Pipeline' }, { kind: 'aside', x: second.x, y: bandTop + 5, width: JOB.width, height: LINE, text: about, ...aboutSaid });
  }
  const lowerTop = bandBottom + 10;
  const lowerLane = new Map(lower.map((net, index) => [net, lowerTop + index * LANE] as const));
  const storeTop = lowerTop + Math.max(1, lower.length) * LANE + 2;

  // ----- the warehouses, and first the lot jobs do not reach -----
  /** How a way leaves a container upwards: from the top row straight, from a row below through the gap beside it. */
  const exits = new Map<string, Point[]>();
  const beyond = new Set<string>();
  const shelf = (count: number, folded: number, cols: number): { cols: number; rows: number; gap: number } => {
    const cells = count + (folded > 0 ? 1 : 0);
    const across = Math.max(1, Math.min(cells, cols));
    const rows = Math.max(1, Math.ceil(cells / across));
    return { cols: across, rows, gap: 12 + LANE * (rows - 1) };
  };
  const crates = (parts: readonly Part[], hidden: number, key: string, left: number, top: number, across: number, least: number = CRATE.width): { width: number; height: number } => {
    const width = wide(parts, least - 24, least + 60);
    // The way back, once unfolded, has a place of its own on the shelf as well.
    const folded = hidden > 0 || (open.has(key) && parts.length > most.crates + 1);
    const { cols, rows, gap } = shelf(parts.length, folded ? 1 : 0, across);
    const cell = (index: number): Rect => ({ x: left + gap + (index % cols) * (width + gap), y: top + Math.floor(index / cols) * (CRATE.height + CRATE.gap), width, height: CRATE.height });
    parts.forEach((part, index) => {
      const at = cell(index);
      const row = Math.floor(index / cols);
      boxes.push({ id: part.id, part, shape: 'crate', ...at });
      exits.set(part.id, row === 0 ? [{ x: snap(at.x + 16, true), y: at.y }] : [{ x: at.x, y: at.y + at.height / 2 }, { x: snap(at.x - gap + 2, true) + (row - 1) * LANE, y: at.y + at.height / 2 }]);
    });
    if (folded) {
      foldTile(key, hidden, { ...cell(parts.length), height: FOLD.height }, 'images');
    }
    return { width: gap + cols * width + (cols - 1) * gap + 12, height: rows * CRATE.height + (rows - 1) * CRATE.gap };
  };
  const outside = lots.filter((lot) => lot.store.outside);
  const inside = lots.filter((lot) => !lot.store.outside);
  const top = storeTop + 10;
  let storeX = mainX;
  let storesBottom = storeTop;
  for (const lot of outside) {
    const parts = [...lot.used.shown, ...lot.built.shown];
    parts.forEach((part) => beyond.add(part.id));
    const size = crates(parts, lot.used.hidden + lot.built.hidden, `${lot.store.id}:used`, storeX, top, 1, CRATE.narrow);
    const width = Math.max(size.width, 152);
    const bottom = top + (parts.length === 0 ? 0 : size.height + 4);
    labels.push({ kind: 'lot', x: storeX + 8, y: bottom, width: width - 16, height: 2 * LINE - 2, text: lot.store.label, sub: 'out of reach for jobs', ...(lot.store.node === undefined ? {} : { id: lot.store.node.id }) });
    frames.push({ kind: 'outside', x: storeX, y: storeTop, width, height: bottom + 2 * LINE + 4 - storeTop });
    storesBottom = Math.max(storesBottom, bottom + 2 * LINE + 4);
    storeX += width + 10;
  }
  const borderRight = storeX - 10;
  for (const lot of inside) {
    const store: Store = lot.store;
    const left = storeX;
    const sizes: { width: number; height: number; label: string; x: number }[] = [];
    let at = left;
    for (const [bay, label, name] of [[lot.used, 'taken from here', 'used'], [lot.built, 'built here', 'built']] as const) {
      if (bay.shown.length + bay.hidden === 0) {
        continue;
      }
      if (sizes.length > 0) {
        at += 6;
      }
      const key = `${store.id}:${name}`;
      const size = crates(bay.shown, bay.hidden, key, at, top, open.has(key) ? 4 : Math.min(3, most.crates), CRATE.width);
      sizes.push({ ...size, label, x: at });
      at += size.width;
    }
    // A warehouse is at least as wide as its name and what it is.
    const width = Math.max(at - left, 176, sizes.length === 0 ? 0 : Math.min(264, Math.ceil((40 + (store.label.length + 11) * 7) / 4) * 4));
    const height = Math.max(0, ...sizes.map((size) => size.height));
    const second = sizes[1];
    if (second !== undefined) {
      frames.push({ kind: 'divider', x: second.x - 3, y: storeTop + 6, width: 1, height: height + LINE + 8 });
    }
    for (const size of sizes) {
      labels.push({ kind: 'bay', x: size.x + 12, y: top + height + 3, width: size.width - 24, height: LINE - 2, text: size.label });
    }
    const bottom = top + height + (sizes.length === 0 ? 0 : LINE + 3);
    // A place packages come from holds nothing to look at: its name, and below it what it is.
    const lines = store.index && sizes.length === 0 ? 2 * LINE - 2 : LINE;
    labels.push({ kind: lines > LINE ? 'index' : 'store', x: left + 8, y: bottom, width: width - 16, height: lines, text: store.label, sub: store.index ? 'packages from here' : 'a registry', ...(store.node === undefined ? {} : { id: store.node.id }) });
    frames.push({ kind: 'store', x: left, y: storeTop, width, height: bottom + lines + 4 - storeTop });
    storesBottom = Math.max(storesBottom, bottom + lines + 4);
    storeX += width + 10;
  }
  const storesRight = Math.max(mainX, storeX - 10);
  if (inside.length === 0) {
    labels.push({ kind: 'note', x: storeX, y: storeTop + 6, width: 300, height: LINE, text: 'No image is named here that jobs can reach.' });
    storesBottom = Math.max(storesBottom, storeTop + 6 + LINE);
  }
  labels.push({ kind: 'zone', x: mainX, y: storesBottom + 4, width: Math.max(330, Math.min(storesRight - mainX, 460)), height: LINE, text: 'Warehouses', sub: 'one for every registry: where images are kept' });

  // ----- where it runs, and what is made here for others: right of the pipeline -----
  // Laid out from nought first: how far down it reaches says where it can stand. Next to the
  // pipeline it is beside the stages. Where it reaches down to the warehouses, it stands right
  // of them as well, so that no way from a container has to pass it.
  const beside: { boxes: Box[]; labels: Label[]; folds: { key: string; hidden: number; at: Rect; what: string }[] } = { boxes: [], labels: [], folds: [] };
  const runWidth = wide([...runs.shown, ...made.shown], RUN.width - 12, RUN.width + 20);
  const column = (parts: { shown: Part[]; hidden: number }, from: number, title: string, key: string, shape: 'run' | 'made', what: string): number => {
    if (parts.shown.length + parts.hidden === 0) {
      return from;
    }
    beside.labels.push({ kind: 'section', x: 0, y: from, width: runWidth, height: LINE, text: title });
    let y = rest(from + LINE + 3);
    let end = y;
    for (const part of parts.shown) {
      const into = unique(all.filter((run) => run.to === part.id).map((run) => run.net)).length;
      const box: Box = { id: part.id, part, shape, x: 0, y, width: runWidth, height: Math.max(RUN.height, 22 + LANE * into) };
      beside.boxes.push(box);
      end = y + box.height;
      y = rest(end + RUN.gap);
    }
    if (parts.hidden > 0 || open.has(key)) {
      beside.folds.push({ key, hidden: parts.hidden, at: { x: 0, y, width: runWidth, height: FOLD.height }, what });
      end = y + FOLD.height;
    }
    return end + 12;
  };
  const runsBottom = column(runs, bandTop + 5, 'Where it runs', 'runs', 'run', 'places');
  const madeBottom = column(made, runsBottom, 'Made for others', 'made', 'made', 'things');
  const hasBeside = beside.labels.length > 0;
  const sideFrom = hasBeside && madeBottom - 12 > lowerTop - 6 ? Math.max(bandRight, storesRight) : bandRight;
  const side = new Map<string, number>();
  let sideLane = snap(sideFrom + 8, false);
  for (const net of sideLanes) {
    side.set(net, sideLane);
    sideLane += LANE;
  }
  const runsX = side.size === 0 ? sideFrom + 12 : sideLane + 4;
  const runBox = new Map<string, Box>();
  for (const box of beside.boxes) {
    const placed = { ...box, x: runsX };
    boxes.push(placed);
    runBox.set(box.id, placed);
  }
  labels.push(...beside.labels.map((label) => ({ ...label, x: runsX })));
  beside.folds.forEach((fold) => foldTile(fold.key, fold.hidden, { ...fold.at, x: runsX }, fold.what));
  const bottom = Math.max(storesBottom + 4 + LINE, hasBeside ? madeBottom - 12 : 0) + PAD;

  // ----- the ways -----
  const portY = (box: Box, list: readonly string[], net: string, offset: number): number => box.y + offset + Math.max(0, list.indexOf(net)) * LANE;
  const arrives = (target: Box, net: string): number => portY(target, unique(all.filter((other) => other.to === target.id).map((other) => other.net)), net, 13);
  const tone = (run: Run): Tone => (run.ways.some((way) => way.blocked) ? 'blocked' : run.kind === 'block-job' || run.kind === 'block-run' ? (run.unit?.tone ?? 'component') : run.kind === 'job-run' ? 'run' : 'image');
  for (const run of all) {
    const points: Point[] = [];
    let cut: number | undefined;
    let ghost: 'before' | 'after' | undefined;
    const source = run.unit;
    const job = jobBox.get(run.kind === 'job-image' || run.kind === 'job-run' ? (run.from[0] ?? '') : run.to);
    const stage = job === undefined ? -1 : (stageOf.get(job.id) ?? -1);
    if (run.kind === 'block-job') {
      const laneY = upperLane.get(run.net);
      const laneX = gutterLanes[stage]?.get(run.net);
      if (source === undefined || job === undefined || laneY === undefined || laneX === undefined) {
        continue;
      }
      const dropX = snap(source.x + source.width / 2 - 4, true);
      const y = portY(job, ports(intoJob(job.id)), run.net, 13);
      points.push({ x: dropX, y: source.y + source.height }, { x: dropX, y: laneY }, { x: laneX, y: laneY }, { x: laneX, y }, { x: job.x, y });
    } else if (run.kind === 'block-run') {
      // Past the pipeline: along the channel above it, and down in the corridor left of where it runs.
      const target = runBox.get(run.to);
      const [laneY, laneX] = [upperLane.get(run.net), side.get(run.net)];
      if (source === undefined || target === undefined || laneY === undefined || laneX === undefined) {
        continue;
      }
      const dropX = snap(source.x + source.width / 2 - 4, true);
      const y = arrives(target, run.net);
      points.push({ x: dropX, y: source.y + source.height }, { x: dropX, y: laneY }, { x: laneX, y: laneY }, { x: laneX, y }, { x: target.x, y });
    } else if (run.kind === 'image-job' || run.kind === 'job-image') {
      const image = run.kind === 'image-job' ? (run.from[0] ?? '') : run.to;
      const exit = exits.get(image);
      const laneY = lowerLane.get(run.net);
      const laneX = gutterLanes[run.kind === 'image-job' ? stage : stage + 1]?.get(run.net);
      if (job === undefined || exit === undefined || laneY === undefined || laneX === undefined) {
        continue;
      }
      const y = run.kind === 'image-job' ? portY(job, ports(intoJob(job.id)), run.net, 13) : portY(job, ports(outOfJob(job.id)), run.net, 17);
      const up = exit[exit.length - 1];
      if (up === undefined) {
        continue;
      }
      const fromCrate: Point[] = [...exit];
      const behind = beyond.has(image);
      if (behind) {
        // It ends where it leaves the lot: across that line nothing is fetched.
        fromCrate.push({ x: up.x, y: storeTop });
        cut = fromCrate.length - 1;
      }
      fromCrate.push({ x: up.x, y: laneY }, { x: laneX, y: laneY }, { x: laneX, y }, { x: run.kind === 'image-job' ? job.x : job.x + job.width, y });
      if (run.kind === 'image-job') {
        points.push(...fromCrate);
        ghost = behind ? 'after' : undefined;
      } else {
        points.push(...fromCrate.reverse());
        cut = cut === undefined ? undefined : points.length - 1 - cut;
        ghost = behind ? 'before' : undefined;
      }
    } else {
      const target = runBox.get(run.to);
      const laneX = side.get(run.net);
      if (job === undefined || target === undefined || laneX === undefined) {
        continue;
      }
      const y = portY(job, ports(outOfJob(job.id)), run.net, 17);
      const targetY = arrives(target, run.net);
      if (isAcross(run)) {
        points.push({ x: job.x + job.width, y }, { x: laneX, y }, { x: laneX, y: targetY }, { x: target.x, y: targetY });
      } else {
        const laneY = lowerLane.get(run.net);
        const gutter = gutterLanes[stage + 1]?.get(run.net);
        if (laneY === undefined || gutter === undefined) {
          continue;
        }
        points.push({ x: job.x + job.width, y }, { x: gutter, y }, { x: gutter, y: laneY }, { x: laneX, y: laneY }, { x: laneX, y: targetY }, { x: target.x, y: targetY });
      }
    }
    wires.push({
      id: `${run.kind}|${run.net}|${run.from[0] ?? ''}|${run.to}`,
      from: run.from,
      to: run.to,
      net: run.net,
      tone: tone(run),
      points,
      ...(cut === undefined || ghost === undefined ? {} : { cut, ghost }),
      guessed: run.ways.every((way) => way.certainty === 'guessed'),
      plugged: run.kind === 'block-job' || run.kind === 'block-run',
      main: run.ways.some(leads),
      ways: run.ways,
    });
  }
  const right = Math.max(blocksRight, storesRight, bandRight, hasBeside ? runsX + runWidth : 0) + PAD;
  return {
    width: right,
    height: bottom,
    boxes,
    frames,
    labels,
    folds,
    wires,
    ...(outside.length === 0 ? {} : { border: { x: mainX, y: storeTop, width: borderRight - mainX } }),
  };
}
