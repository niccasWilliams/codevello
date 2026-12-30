// Where everything of the works stands, and how the ways between them run.
//
// The picture has its natural size and is scrolled, not shrunk: what does not fit is folded.
// Every way runs at right angles through room that is kept free for it: a channel above the
// pipeline, one below it, a gutter left of every stage, a corridor right of the pipeline and
// one left of where it runs. Two rules keep ways apart from
// boxes, from words and from one another:
//
//  - Upright stretches that belong to the pipeline stand at a multiple of eight, those that
//    belong to a shelf (a building block, a container) four beside one. They never coincide.
//  - Every net has a lane of its own in each channel and gutter, and a port of its own at a
//    job. A net is everything that comes from one thing, or goes to one.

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
  readonly kind: 'band' | 'tray' | 'owner' | 'store' | 'outside' | 'divider';
}
export interface Label extends Rect {
  readonly kind: 'zone' | 'stage' | 'owner' | 'bay' | 'store' | 'note' | 'section' | 'tray';
  readonly text: string;
  readonly sub?: string;
  /** The part that is picked with it: the registry of a warehouse. */
  readonly id?: string;
}
/** Something folded away, to unfold with one press, or the way back. */
export interface Fold extends Rect {
  readonly key: string;
  readonly text: string;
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
  /** The border jobs cannot reach across, if something stands behind it. */
  readonly border?: { readonly x: number; readonly top: number; readonly bottom: number };
}

export interface WorksOptions {
  /** What the user unfolded, by the key of the fold. */
  readonly open?: ReadonlySet<string>;
  /** Parts that stay in sight whatever is folded: what is picked. */
  readonly keep?: ReadonlySet<string>;
}

const PAD = 16;
const RAIL = 120;
const LANE = 8;
export const TILE = { width: 160, height: 46 } as const;
const CHIP = { width: 156, height: 42 } as const;
const JOB = { width: 154, height: 46, gap: 10, tab: 18 } as const;
const CRATE = { width: 156, height: 42, gap: 8, narrow: 132 } as const;
const RUN = { width: 186, height: 46, gap: 8 } as const;
const FOLD_HEIGHT = 26;

const MOST = { jobs: 7, blocks: 8, modules: 4, chips: 4, web: 2, crates: 6, runs: 7, made: 5 } as const;

/** The next place at or after `x` for an upright stretch: of the pipeline, or of a shelf. */
const snap = (x: number, shelf: boolean): number => Math.ceil((x - (shelf ? 4 : 0)) / 8) * 8 + (shelf ? 4 : 0);

/** The parts that are shown while the rest is folded: what is kept, then what is busy, in the order they have. */
function pick<T extends { readonly id: string }>(parts: readonly T[], most: number, open: boolean, keep: ReadonlySet<string>, busy: (part: T) => boolean = () => false): { shown: T[]; hidden: number } {
  if (open || parts.length <= most + 1) {
    return { shown: [...parts], hidden: 0 };
  }
  const chosen = new Set<string>(parts.filter((part) => keep.has(part.id)).map((part) => part.id));
  for (const part of [...parts.filter(busy), ...parts]) {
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

function ecosystem(part: Part): string {
  // `package:<ecosystem>:<name>` is how the program names a package.
  const parts = part.id.split(':');
  return parts.length >= 3 && parts[0] === 'package' && part.node?.kind === 'package' ? (parts[1] ?? '') : '';
}

/** Lays the works out. The same model and options always give the same picture. */
export function worksLayout(model: WorksModel, options: WorksOptions = {}): WorksLayout {
  const open = options.open ?? new Set<string>();
  const keep = options.keep ?? new Set<string>();
  const boxes: Box[] = [];
  const frames: Frame[] = [];
  const labels: Label[] = [];
  const folds: Fold[] = [];
  const wires: Wire[] = [];
  const waysOf = (id: string): Way[] => model.ways.filter((way) => way.from === id || way.to === id);
  const busy = (part: Part): boolean => part.blocked === true || waysOf(part.id).length > 0;

  // ----- what is in sight -----
  const stages = model.stages.map((stage) => ({ name: stage.name, all: stage.jobs.length, ...pick(stage.jobs, MOST.jobs, open.has(`stage:${stage.name}`), keep, busy) }));
  const units: Unit[] = [];
  const unit = (key: string, tone: Tone, ids: readonly string[], shown: readonly Part[], hidden: number, foot: string, tray?: string): void => {
    units.push({ key, tone, ids, shown, hidden, foot, ...(tray === undefined ? {} : { tray }), width: 0, height: 0, x: 0, y: 0 });
  };
  const plugs = pick(model.blocks.filter((block) => block.kind === 'component' || block.kind === 'files'), MOST.blocks, open.has('blocks:plug'), keep, busy);
  plugs.shown.forEach((block) => unit(block.id, 'component', [block.id], [block], 0, block.foot ?? ''));
  const foreign = pick(model.blocks.filter((block) => block.kind === 'module'), MOST.modules, open.has('blocks:module'), keep, busy);
  foreign.shown.forEach((block) => unit(block.id, 'module', [block.id], [block], 0, block.foot ?? ''));
  const packages = model.blocks.filter((block) => block.kind === 'package');
  for (const name of unique(packages.map(ecosystem))) {
    const all = packages.filter((block) => ecosystem(block) === name);
    const some = pick(all, MOST.chips, open.has(`tray:${name}`), keep);
    unit(`tray:${name}`, 'package', all.map((block) => block.id), some.shown, some.hidden, '', name === '' ? 'Packages' : `Packages \u00b7 ${name}`);
  }
  const web = pick(model.blocks.filter((block) => block.kind === 'web'), MOST.web, open.has('blocks:web'), keep);
  web.shown.forEach((block) => unit(block.id, 'blocked', [block.id], [block], 0, block.foot ?? ''));
  const lots = model.stores.map((store) => ({
    store,
    used: pick(store.used, MOST.crates, open.has(`${store.id}:used`), keep, busy),
    built: pick(store.built, MOST.crates, open.has(`${store.id}:built`), keep, busy),
  }));
  const runs = pick(model.runs, MOST.runs, open.has('runs'), keep, busy);
  const made = pick([...model.products, ...model.modules], MOST.made, open.has('made'), keep, busy);
  const inSight = new Set<string>([...stages.flatMap((stage) => stage.shown), ...units.flatMap((one) => one.shown), ...lots.flatMap((lot) => [...lot.used.shown, ...lot.built.shown]), ...runs.shown, ...made.shown].map((part) => part.id));
  const unitOf = new Map<string, Unit>(units.flatMap((one) => one.ids.map((id) => [id, one] as const)));
  const stageOf = new Map<string, number>(stages.flatMap((stage, index) => stage.shown.map((job) => [job.id, index] as const)));

  // ----- the ways that are drawn, each in its net -----
  const byKey = new Map<string, Run>();
  for (const way of model.ways) {
    const [from, to] = [model.parts.get(way.from), model.parts.get(way.to)];
    if (from === undefined || to === undefined) {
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

  // ----- the lanes of every gutter: what leaves the stage before it, then what enters this one -----
  const gutters: string[][] = [];
  for (let index = 0; index <= stages.length; index += 1) {
    const out = unique(all.filter((run) => (run.kind === 'job-image' || run.kind === 'job-run') && stageOf.get(run.from[0] ?? '') === index - 1).map((run) => run.net));
    const into = unique(all.filter((run) => (run.kind === 'block-job' || run.kind === 'image-job') && stageOf.get(run.to) === index).map((run) => run.net));
    gutters.push([...out.filter((net) => !into.includes(net)), ...out.filter((net) => into.includes(net)), ...into.filter((net) => !out.includes(net))]);
  }
  // What a building block has to do with where it runs goes around the pipeline, right of it.
  const around = unique(all.filter((run) => run.kind === 'block-run').map((run) => run.net));
  const sideLanes = unique(all.filter((run) => run.kind === 'block-run' || run.kind === 'job-run').map((run) => run.net));
  const upper = unique(all.filter((run) => run.net.startsWith('a:')).map((run) => run.net));
  const lower = unique(all.filter((run) => run.net.startsWith('i:') || run.kind === 'job-run' || run.kind === 'block-run').map((run) => run.net));

  // ----- from left to right -----
  const outside = lots.filter((lot) => lot.store.outside);
  const inside = lots.filter((lot) => !lot.store.outside);
  const shelf = (count: number, folded: number, most: number): { cols: number; rows: number; gap: number } => {
    const cells = count + (folded > 0 ? 1 : 0);
    const cols = Math.max(1, Math.min(cells, most));
    const rows = Math.max(1, Math.ceil(cells / cols));
    return { cols, rows, gap: 12 + LANE * (rows - 1) };
  };
  const bayWidth = (count: number, folded: number, most: number, width: number): number => {
    const { cols, gap } = shelf(count, folded, most);
    return gap + cols * width + (cols - 1) * gap + 12;
  };
  const outsideWidth = Math.max(0, ...outside.map((lot) => bayWidth(lot.used.shown.length + lot.built.shown.length, lot.used.hidden + lot.built.hidden, 1, CRATE.narrow)));
  const rail = Math.max(RAIL, outsideWidth);
  const borderX = snap(PAD + rail + 12, false);
  const mainX = borderX + 12;

  const columns: { x: number; lanes: Map<string, number> }[] = [];
  let x = mainX + 4;
  const gutterLanes: Map<string, number>[] = [];
  for (let index = 0; index <= stages.length; index += 1) {
    const lanes = new Map<string, number>();
    let lane = snap(x + 10, false);
    for (const net of gutters[index] ?? []) {
      lanes.set(net, lane);
      lane += LANE;
    }
    gutterLanes.push(lanes);
    x = lane + (lanes.size === 0 ? 0 : 6);
    if (index < stages.length) {
      columns.push({ x, lanes });
      x += JOB.width;
    }
  }
  const hasStages = stages.length > 0;
  const bandRight = hasStages ? x + 6 : mainX + 380;
  const far = new Map<string, number>();
  let lane = snap(bandRight + 10, false);
  for (const net of around) {
    far.set(net, lane);
    lane += LANE;
  }
  const farRight = far.size === 0 ? bandRight : lane;
  const hasRuns = runs.shown.length + runs.hidden > 0;
  const hasMade = made.shown.length + made.hidden > 0;

  // ----- the row of building blocks -----
  for (const one of units) {
    if (one.tray === undefined) {
      one.width = TILE.width;
      one.height = TILE.height;
    } else {
      const cells = one.shown.length + (one.hidden > 0 || open.has(one.key) ? 1 : 0);
      const cols = Math.min(cells, open.has(one.key) ? 3 : cells > 2 ? 2 : 1);
      one.width = 16 + cols * CHIP.width + (cols - 1) * 6;
      one.height = 26 + Math.ceil(cells / cols) * (CHIP.height + 6) + 2;
    }
  }
  const moreBlocks = [plugs.hidden > 0 || open.has('blocks:plug') ? 'blocks:plug' : '', foreign.hidden > 0 || open.has('blocks:module') ? 'blocks:module' : '', web.hidden > 0 || open.has('blocks:web') ? 'blocks:web' : ''];
  const blockTop = PAD + 18;
  const unitHeight = Math.max(TILE.height, ...units.map((one) => one.height));
  const blockBottom = blockTop + unitHeight;
  let cursor = mainX + 4;
  const foldTile = (key: string, hidden: number, at: Rect, what: string): void => {
    folds.push({ key, ...at, text: open.has(key) ? 'Show fewer' : `+ ${hidden} more ${what}`, open: open.has(key) });
  };
  const placeUnits = (list: readonly Unit[], more: string, hidden: number, what: string): void => {
    let group: { foot: string; x: number; right: number } | undefined;
    const close = (): void => {
      if (group !== undefined && group.foot !== '') {
        labels.push({ kind: 'owner', x: group.x, y: blockBottom - TILE.height - 17, width: group.right - group.x, height: 14, text: group.foot });
      }
      group = undefined;
    };
    for (const one of list) {
      one.x = cursor;
      one.y = blockBottom - one.height;
      if (group?.foot !== one.foot) {
        close();
        if (list.indexOf(one) > 0) {
          one.x = cursor += 8;
        }
        group = { foot: one.foot, x: one.x, right: one.x + one.width };
      }
      group.right = one.x + one.width;
      cursor = one.x + one.width + 10;
    }
    close();
    if (more !== '') {
      foldTile(more, hidden, { x: cursor, y: blockBottom - FOLD_HEIGHT - 10, width: 118, height: FOLD_HEIGHT }, what);
      cursor += 118 + 10;
    }
    if (list.length > 0 || more !== '') {
      cursor += 14;
    }
  };
  placeUnits(units.filter((one) => one.tone === 'component'), moreBlocks[0] ?? '', plugs.hidden, 'blocks');
  placeUnits(units.filter((one) => one.tone === 'module'), moreBlocks[1] ?? '', foreign.hidden, 'modules');
  for (const one of units.filter((entry) => entry.tray !== undefined)) {
    one.x = cursor;
    one.y = blockBottom - one.height;
    cursor += one.width + 24;
  }
  placeUnits(units.filter((one) => one.tone === 'blocked'), moreBlocks[2] ?? '', web.hidden, 'addresses');
  const blocksRight = cursor;
  for (const one of units) {
    if (one.tray === undefined) {
      const part = one.shown[0];
      if (part !== undefined) {
        boxes.push({ id: part.id, part, shape: 'block', x: one.x, y: one.y, width: one.width, height: one.height });
      }
      continue;
    }
    frames.push({ kind: 'tray', x: one.x, y: one.y, width: one.width, height: one.height });
    labels.push({ kind: 'tray', x: one.x + 8, y: one.y + 5, width: one.width - 16, height: 16, text: one.tray });
    const cols = Math.round((one.width - 16 + 6) / (CHIP.width + 6));
    const cell = (index: number): Rect => ({ x: one.x + 8 + (index % cols) * (CHIP.width + 6), y: one.y + 26 + Math.floor(index / cols) * (CHIP.height + 6), width: CHIP.width, height: CHIP.height });
    one.shown.forEach((part, index) => boxes.push({ id: part.id, part, shape: 'chip', ...cell(index) }));
    if (one.hidden > 0 || open.has(one.key)) {
      foldTile(one.key, one.hidden, cell(one.shown.length), '');
    }
  }
  if (units.length === 0) {
    labels.push({ kind: 'note', x: mainX + 4, y: blockBottom - 30, width: 380, height: 18, text: 'Nothing is taken from another repository.' });
  }
  // The words stand beside the tiles, which rest on the floor of the row even where a tray is taller.
  labels.push({ kind: 'zone', x: PAD, y: Math.max(blockTop - 2, blockBottom - TILE.height - 22), width: rail, height: 50, text: 'Building blocks', sub: 'from other repositories' });

  // ----- the channel above, the pipeline, the channel below -----
  const upperTop = blockBottom + 16;
  const upperLane = new Map(upper.map((net, index) => [net, upperTop + index * LANE] as const));
  const bandTop = upperTop + Math.max(1, upper.length) * LANE + 10;
  const jobsTop = bandTop + 34;
  let stagesBottom = jobsTop + 30;
  const jobBox = new Map<string, Box>();
  stages.forEach((stage, index) => {
    const column = columns[index];
    if (column === undefined) {
      return;
    }
    labels.push({ kind: 'stage', x: column.x, y: bandTop + 10, width: JOB.width, height: 16, text: stage.name, sub: stage.all === 1 ? '1 job' : `${stage.all} jobs` });
    let y = jobsTop;
    for (const job of stage.shown) {
      const tab = (job.job?.artifacts.length ?? 0) > 0 ? `hands on ${listed([...(job.job?.artifacts ?? [])], 2)}` : undefined;
      const height = jobHeight(job) + (tab === undefined ? 0 : JOB.tab);
      const box: Box = { id: job.id, part: job, shape: 'job', x: column.x, y, width: JOB.width, height, ...(tab === undefined ? {} : { tab }) };
      boxes.push(box);
      jobBox.set(job.id, box);
      y += height + JOB.gap;
    }
    const key = `stage:${stage.name}`;
    if (stage.hidden > 0 || (open.has(key) && stage.all > MOST.jobs + 1)) {
      foldTile(key, stage.hidden, { x: column.x, y, width: JOB.width, height: FOLD_HEIGHT }, 'jobs');
      y += FOLD_HEIGHT + JOB.gap;
    }
    stagesBottom = Math.max(stagesBottom, y - JOB.gap);
  });

  const bandBottom = stagesBottom + 16;
  frames.push({ kind: 'band', x: mainX, y: bandTop, width: bandRight - mainX, height: bandBottom - bandTop });
  const jobCount = model.stages.reduce((sum, stage) => sum + stage.jobs.length, 0);
  labels.push({
    kind: 'zone',
    x: PAD,
    y: bandTop + 8,
    width: rail,
    height: 64,
    text: 'Pipeline',
    sub: !model.hasPipeline ? 'none in this repository' : `${jobCount === 1 ? '1 job' : `${jobCount} jobs`} in ${stages.length === 1 ? '1 stage' : `${stages.length} stages`}${model.cut ? ', not all of them' : ''}${model.incomplete ? ', an include is missing' : ''}`,
  });
  if (!hasStages) {
    labels.push({ kind: 'note', x: mainX + 16, y: bandTop + 16, width: 340, height: 36, text: model.hasPipeline ? 'The pipeline has no job that could be read.' : 'No pipeline is written here.', sub: model.hasPipeline ? 'Its files name none, or an include could not be followed.' : 'Jobs appear once there is a .gitlab-ci.yml.' });
  }
  const lowerTop = bandBottom + 14;
  const lowerLane = new Map(lower.map((net, index) => [net, lowerTop + index * LANE] as const));
  const storeTop = lowerTop + Math.max(1, lower.length) * LANE + 12;

  // ----- the warehouses -----
  /** How a way leaves a container upwards: from the top row straight, from a row below through the gap beside it. */
  const exits = new Map<string, Point[]>();
  const crates = (parts: readonly Part[], hidden: number, key: string, left: number, top: number, most: number, wide: number = CRATE.width): { width: number; height: number } => {
    // The way back, once unfolded, has a place of its own on the shelf as well.
    const folds = hidden > 0 || (open.has(key) && parts.length > MOST.crates + 1);
    const { cols, rows, gap } = shelf(parts.length, folds ? 1 : 0, most);
    const cell = (index: number): Rect => ({ x: left + gap + (index % cols) * (wide + gap), y: top + Math.floor(index / cols) * (CRATE.height + CRATE.gap), width: wide, height: CRATE.height });
    parts.forEach((part, index) => {
      const at = cell(index);
      const row = Math.floor(index / cols);
      boxes.push({ id: part.id, part, shape: 'crate', ...at });
      exits.set(part.id, row === 0 ? [{ x: snap(at.x + 16, true), y: at.y }] : [{ x: at.x, y: at.y + at.height / 2 }, { x: snap(at.x - gap + 2, true) + (row - 1) * LANE, y: at.y + at.height / 2 }]);
    });
    if (folds) {
      foldTile(key, hidden, cell(parts.length), 'images');
    }
    return { width: gap + cols * wide + (cols - 1) * gap + 12, height: rows * CRATE.height + (rows - 1) * CRATE.gap };
  };
  let storeX = mainX;
  let storesBottom = storeTop;
  for (const lot of inside) {
    const store: Store = lot.store;
    const top = storeTop + 12;
    const left = storeX;
    const sizes: { width: number; height: number; label: string; x: number }[] = [];
    let at = left;
    for (const [bay, label] of [[lot.used, 'taken from here'], [lot.built, 'built here']] as const) {
      if (bay.shown.length + bay.hidden === 0) {
        continue;
      }
      if (sizes.length > 0) {
        at += 6;
      }
      const size = crates(bay.shown, bay.hidden, `${store.id}:${label === 'built here' ? 'built' : 'used'}`, at, top, open.has(`${store.id}:${label === 'built here' ? 'built' : 'used'}`) ? 4 : 3);
      sizes.push({ ...size, label, x: at });
      at += size.width;
    }
    const width = Math.max(at - left, 200);
    const height = Math.max(0, ...sizes.map((size) => size.height));
    if (sizes.length === 2) {
      const second = sizes[1];
      if (second !== undefined) {
        frames.push({ kind: 'divider', x: second.x - 3, y: storeTop + 8, width: 1, height: height + 26 });
      }
    }
    for (const size of sizes) {
      labels.push({ kind: 'bay', x: size.x + 12, y: top + height + 6, width: size.width - 24, height: 14, text: size.label });
    }
    const bottom = top + height + (sizes.length === 0 ? 0 : 24);
    labels.push({ kind: 'store', x: left + 12, y: bottom, width: width - 24, height: 32, text: store.label, sub: store.index ? 'packages come from here' : 'a registry: where images are kept', ...(store.node === undefined ? {} : { id: store.node.id }) });
    frames.push({ kind: 'store', x: left, y: storeTop, width, height: bottom + 40 - storeTop });
    storesBottom = Math.max(storesBottom, bottom + 40);
    storeX += width + 14;
  }
  if (inside.length === 0) {
    labels.push({ kind: 'note', x: mainX + 4, y: storeTop + 6, width: 380, height: 18, text: 'No image is named here that jobs can reach.' });
    storesBottom = storeTop + 30;
  }
  // Behind the border: what the rules of the environment keep jobs from.
  let outsideY = storeTop;
  for (const lot of outside) {
    const parts = [...lot.used.shown, ...lot.built.shown];
    const size = crates(parts, lot.used.hidden + lot.built.hidden, `${lot.store.id}:used`, PAD, outsideY + 12, 1, CRATE.narrow);
    const bottom = outsideY + 12 + (parts.length === 0 ? 0 : size.height + 6);
    labels.push({ kind: 'store', x: PAD + 10, y: bottom, width: rail - 20, height: 32, text: lot.store.label, sub: 'out of reach for jobs', ...(lot.store.node === undefined ? {} : { id: lot.store.node.id }) });
    frames.push({ kind: 'outside', x: PAD, y: outsideY, width: rail, height: bottom + 40 - outsideY });
    outsideY = bottom + 40 + 10;
  }
  if (outside.length === 0) {
    labels.push({ kind: 'zone', x: PAD, y: storeTop + 4, width: rail, height: 50, text: 'Warehouses', sub: 'one for every registry' });
  }

  // ----- where it runs, and what is made here for others: at the end of the lower row -----
  // Its ways come down from the channel in a corridor left of it. That corridor stands below a
  // column of jobs or right of the pipeline, where no gutter ends, and right of every warehouse.
  const side = new Map<string, number>();
  const room = sideLanes.length * LANE;
  const wanted = Math.max(storeX + 2, bandRight - RUN.width - 16 - room);
  const spans = [...columns.map((one) => [one.x + 4, one.x + JOB.width - 4] as const), [farRight + 10, Number.POSITIVE_INFINITY] as const];
  const span = spans.find(([from, to]) => Math.max(from, wanted) + room <= to) ?? [farRight + 10, Number.POSITIVE_INFINITY];
  let sideLane = snap(Math.max(span[0], wanted), false);
  for (const net of sideLanes) {
    side.set(net, sideLane);
    sideLane += LANE;
  }
  const runsX = sideLane + (side.size === 0 ? 0 : 6);
  const runBox = new Map<string, Box>();
  const column = (parts: { shown: Part[]; hidden: number }, top: number, title: string, key: string, shape: 'run' | 'made', what: string): number => {
    if (parts.shown.length + parts.hidden === 0) {
      return top;
    }
    labels.push({ kind: 'section', x: runsX, y: top, width: RUN.width, height: 16, text: title });
    let y = top + 22;
    for (const part of parts.shown) {
      const into = unique(all.filter((run) => run.to === part.id).map((run) => run.net)).length;
      const box: Box = { id: part.id, part, shape, x: runsX, y, width: RUN.width, height: Math.max(RUN.height, 22 + LANE * into) };
      boxes.push(box);
      runBox.set(part.id, box);
      y += box.height + RUN.gap;
    }
    if (parts.hidden > 0 || open.has(key)) {
      foldTile(key, parts.hidden, { x: runsX, y, width: RUN.width, height: FOLD_HEIGHT }, what);
      y += FOLD_HEIGHT + RUN.gap;
    }
    return y - RUN.gap + 14;
  };
  const runsBottom = column(runs, storeTop, 'Where it runs', 'runs', 'run', 'places');
  const madeBottom = column(made, runsBottom, 'Made here for others', 'made', 'made', 'things');
  const bottom = Math.max(storesBottom, outside.length === 0 ? storeTop + 54 : outsideY - 10, madeBottom - 14) + PAD;

  // ----- the ways -----
  const portY = (box: Box, list: readonly string[], net: string, offset: number): number => box.y + offset + Math.max(0, list.indexOf(net)) * LANE;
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
      // Around the pipeline: along the channel above, down right of it, along the channel below.
      const target = runBox.get(run.to);
      const [laneY, farX, lowY, laneX] = [upperLane.get(run.net), far.get(run.net), lowerLane.get(run.net), side.get(run.net)];
      if (source === undefined || target === undefined || laneY === undefined || farX === undefined || lowY === undefined || laneX === undefined) {
        continue;
      }
      const dropX = snap(source.x + source.width / 2 - 4, true);
      const y = portY(target, unique(all.filter((other) => other.to === target.id).map((other) => other.net)), run.net, 13);
      points.push({ x: dropX, y: source.y + source.height }, { x: dropX, y: laneY }, { x: farX, y: laneY }, { x: farX, y: lowY }, { x: laneX, y: lowY }, { x: laneX, y }, { x: target.x, y });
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
      const fromCrate: Point[] = [...exit, { x: up.x, y: laneY }];
      const behind = up.x < borderX;
      if (behind) {
        fromCrate.push({ x: borderX, y: laneY });
        cut = fromCrate.length - 1;
      }
      fromCrate.push({ x: laneX, y: laneY }, { x: laneX, y }, { x: run.kind === 'image-job' ? job.x : job.x + job.width, y });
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
      const targetY = portY(target, unique(all.filter((other) => other.to === target.id).map((other) => other.net)), run.net, 13);
      const laneY = lowerLane.get(run.net);
      const gutter = gutterLanes[stage + 1]?.get(run.net);
      if (laneY === undefined || gutter === undefined) {
        continue;
      }
      points.push({ x: job.x + job.width, y }, { x: gutter, y }, { x: gutter, y: laneY }, { x: laneX, y: laneY }, { x: laneX, y: targetY }, { x: target.x, y: targetY });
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
      ways: run.ways,
    });
  }
  const right = Math.max(blocksRight, storeX, farRight, hasMade || hasRuns ? runsX + RUN.width : bandRight) + PAD;
  return {
    width: right,
    height: bottom,
    boxes,
    frames,
    labels,
    folds,
    wires,
    ...(outside.length === 0 ? {} : { border: { x: borderX, top: lowerTop - 8, bottom: Math.max(storesBottom, outsideY - 10) + 8 } }),
  };
}
