// A repository as a harbour, seen from above and at an angle: the same works, on water.
//
// The pipeline is the factory on the quay of the island in the middle, a hall for every job,
// stage by stage from left to right. Behind it lie the islands of the repositories whose
// building blocks are taken. In front of it are the yards of the registries, a container for
// every image. Right of it are the islands it delivers to, and left of it, behind a line of
// buoys, what jobs cannot reach.
//
// Nothing is decided here about what belongs where: this takes the works as they were laid
// out, with what is folded away there folded away here, and only says where each of those
// boxes stands on the water. A way of the works is a way here, and where the works draw
// none, as for a job that only plans, there is none and no ship sails.

import type { Part, WorksModel } from './mapWorks';
import { DENSEST, ecosystem, type Fold, type Tone, trayName, type WorksLayout } from './mapWorksLayout';

/** What a thing is built as. */
export type Form = 'hall' | 'module' | 'files' | 'unit' | 'parcel' | 'mast' | 'container' | 'depot' | 'town' | 'plant' | 'yard' | 'more';
export type WorldTone = Tone | 'job' | 'plain';

/** A place on the water: `x` to the right, `z` towards who looks. */
export interface Spot {
  readonly x: number;
  readonly z: number;
}

/** Something that stands in the world and can be picked: a part of the works, or a fold of them. */
export interface Thing extends Spot {
  /** The id of its part, or `fold:<key>`. */
  readonly id: string;
  readonly form: Form;
  readonly tone: WorldTone;
  readonly part?: Part;
  readonly fold?: Fold;
  readonly width: number;
  readonly depth: number;
  readonly height: number;
  /** What its sign says. */
  readonly name: string;
  /** Which sign gives way first where two would cover each other: the lower one. */
  readonly rank: number;
  /** A job a building block brings carries that block on its roof. */
  readonly roof?: boolean;
  /** A job that builds an image: its hall has a chimney. */
  readonly makes?: boolean;
}

/** An island, or the yard of a registry. */
export interface Ground extends Spot {
  readonly id: string;
  readonly kind: 'home' | 'blocks' | 'store' | 'outside' | 'run';
  readonly width: number;
  readonly depth: number;
  /** A workshop stands on it: the island is another repository. */
  readonly house?: boolean;
  /** Where the line between what is taken and what is built here runs across a yard. */
  readonly divider?: number;
}

/** Words that belong to a place and not to one thing: the name of a stage, of an island. */
export interface Board extends Spot {
  readonly id: string;
  readonly text: string;
  readonly sub?: string;
  readonly y: number;
  readonly rank: number;
  /** Said in passing: what a bay of a yard is for. */
  readonly quiet?: boolean;
}

export interface Lane {
  readonly id: string;
  readonly from: readonly string[];
  readonly to: string;
  readonly tone: Tone;
  readonly guessed: boolean;
  readonly main: boolean;
  /** Jobs do not get across the line of buoys: the way ends there. */
  readonly blocked: boolean;
  /** A delivery to an environment: a ship sails it. */
  readonly ship: boolean;
  readonly start: Spot & { readonly y: number };
  readonly end: Spot & { readonly y: number };
}

export interface WorldPlan {
  readonly grounds: readonly Ground[];
  readonly things: readonly Thing[];
  readonly boards: readonly Board[];
  readonly lanes: readonly Lane[];
  /** The line of buoys before what jobs cannot reach, if anything lies behind it. */
  readonly barrier?: { readonly x: number; readonly from: number; readonly to: number };
  /** Where ships lie and leave from, if anything is delivered. */
  readonly quay?: Spot;
  /** Where a ship lands, by the id of the environment. */
  readonly piers: ReadonlyMap<string, Spot>;
  /** The conveyor along the front of the halls. */
  readonly belt?: { readonly from: number; readonly to: number; readonly z: number };
  readonly bounds: { readonly minX: number; readonly maxX: number; readonly minZ: number; readonly maxZ: number; readonly height: number };
  /** Every thing once, in the order one reads them: for the keys that step through all of them. */
  readonly order: readonly string[];
}

const SIZE: Readonly<Record<Form, { readonly width: number; readonly depth: number; readonly height: number }>> = {
  hall: { width: 3.4, depth: 3, height: 2.4 },
  module: { width: 2.3, depth: 1.9, height: 0.95 },
  files: { width: 2.3, depth: 1.9, height: 0.6 },
  unit: { width: 1.9, depth: 1.9, height: 1.5 },
  parcel: { width: 1.5, depth: 1.5, height: 1.2 },
  mast: { width: 1.2, depth: 1.2, height: 2.6 },
  container: { width: 2.6, depth: 1.15, height: 1.15 },
  depot: { width: 3, depth: 2.6, height: 2.3 },
  town: { width: 5.4, depth: 3.6, height: 3.8 },
  plant: { width: 4.6, depth: 3.4, height: 2.1 },
  yard: { width: 3.4, depth: 3, height: 2.4 },
  more: { width: 1.7, depth: 0.5, height: 1.9 },
};
/** From hall to hall, across the stages and back through one. */
const PITCH = { x: 6.6, z: 4.8 } as const;
/** From building block to building block on its island, and from container to container in a yard. */
const CELL = { x: 4.4, z: 3.6 } as const;
const SLOT = { x: 4.6, z: 2.7 } as const;
const RUN = { width: 8.4, depth: 7, pitch: 8.8, across: 15 } as const;
/** Open water between the rows of islands. */
const WATER = 4.6;

const RANK = { note: 90, home: 100, stage: 75, depot: 80, run: 70, lead: 66, blocked: 67, owner: 34, job: 50, block: 45, image: 42, chip: 36, fold: 30, bay: 10 } as const;

/**
 * How much of a repository is folded away before it is drawn as a world: the more there is,
 * the more. The folding itself is that of the works, level by level.
 */
export function worldDense(model: WorksModel): number {
  const things = model.stages.reduce((sum, stage) => sum + stage.jobs.length, 0) + model.blocks.length + model.stores.reduce((sum, store) => sum + store.used.length + store.built.length, 0) + model.runs.length + model.products.length + model.modules.length;
  return things <= 44 ? 0 : things <= 84 ? 1 : DENSEST;
}

interface Cell {
  readonly form: Form;
  readonly tone: WorldTone;
  readonly part?: Part;
  readonly fold?: Fold;
  readonly rank: number;
}

interface Isle {
  readonly id: string;
  readonly kind: Ground['kind'];
  readonly cells: Cell[];
  readonly board?: { readonly text: string; readonly sub?: string; readonly rank: number };
  readonly house: boolean;
}

function blockForm(part: Part): Form {
  switch (part.kind) {
    case 'component':
      return 'module';
    case 'files':
      return 'files';
    case 'package':
      return 'parcel';
    case 'web':
      return 'mast';
    case 'product':
      return part.node?.kind === 'package' ? 'parcel' : 'module';
    default:
      return 'unit';
  }
}

function blockTone(part: Part): WorldTone {
  return part.kind === 'package' || (part.kind === 'product' && part.node?.kind === 'package') ? 'package' : part.kind === 'module' ? 'module' : part.kind === 'web' ? 'plain' : 'component';
}

/** Says where everything of the works stands in the world. The same works always give the same world. */
export function worldPlan(model: WorksModel, laid: WorksLayout): WorldPlan {
  const inSight = new Set(laid.boxes.map((box) => box.id));
  const folds = new Map(laid.folds.map((fold) => [fold.key, fold]));
  const lead = new Set(laid.wires.filter((wire) => wire.main).flatMap((wire) => [...wire.from, wire.to]));
  const grounds: Ground[] = [];
  const things: Thing[] = [];
  const boards: Board[] = [];
  const order: string[] = [];
  const board = (text: string, sub: string | undefined, at: Spot, rank: number, y = 0.3): void => {
    boards.push({ id: `board:${boards.length}`, text, ...(sub === undefined || sub === '' ? {} : { sub }), x: at.x, y, z: at.z, rank, ...(rank === RANK.bay ? { quiet: true } : {}) });
  };
  const makers = new Set(model.ways.filter((way) => way.how === 'builds').map((way) => way.from));
  const stand = (cell: Cell, at: Spot, roof = false): void => {
    const size = SIZE[cell.form];
    const id = cell.part?.id ?? `fold:${cell.fold?.key ?? ''}`;
    things.push({ id, form: cell.form, tone: cell.tone, ...(cell.part === undefined ? {} : { part: cell.part }), ...(cell.fold === undefined ? {} : { fold: cell.fold }), x: at.x, z: at.z, ...size, name: cell.part === undefined ? (cell.fold?.text ?? '') : (cell.part.brief ?? cell.part.title), rank: cell.rank, ...(roof ? { roof: true } : {}), ...(cell.form === 'hall' && makers.has(id) ? { makes: true } : {}) });
    order.push(id);
  };
  const more = (key: string): Cell | undefined => {
    const fold = folds.get(key);
    return fold === undefined ? undefined : { form: 'more', tone: 'plain', fold, rank: RANK.fold };
  };
  const partRank = (part: Part, usual: number): number => (part.blocked === true ? RANK.blocked : lead.has(part.id) ? RANK.lead : usual);

  // ----- the island in the middle: a hall for every job, stage by stage -----
  const stageWords = laid.labels.filter((label) => label.kind === 'stage');
  const columns = model.stages.map((stage, index) => {
    const cells: Cell[] = stage.jobs.filter((job) => inSight.has(job.id)).map((job) => ({ form: 'hall', tone: job.blocked === true ? 'blocked' : 'job', part: job, rank: partRank(job, RANK.job) }));
    const fold = more(`stage:${stage.name}`);
    return { name: stage.name, sub: stageWords[index]?.sub, cells: fold === undefined ? cells : [...cells, fold] };
  });
  const made: Cell[] = laid.boxes.filter((box) => box.shape === 'made').map((box) => ({ form: blockForm(box.part), tone: blockTone(box.part), part: box.part, rank: RANK.block }));
  const madeFold = more('made');
  if (madeFold !== undefined) {
    made.push(madeFold);
  }
  const across = columns.length + (made.length > 0 ? 1 : 0);
  const rows = Math.max(1, ...columns.map((column) => column.cells.length), Math.ceil((made.length * CELL.z) / PITCH.z));
  const homeWidth = Math.max(14, (Math.max(1, across) - 1) * PITCH.x + SIZE.hall.width + 4.8);
  const firstX = -((Math.max(1, across) - 1) * PITCH.x) / 2;
  const home = { minX: -homeWidth / 2, maxX: homeWidth / 2, back: -(rows - 1) * PITCH.z - SIZE.hall.depth / 2 - 2.2, front: 8.6 };
  grounds.push({ id: 'home', kind: 'home', x: 0, z: (home.back + home.front) / 2, width: homeWidth, depth: home.front - home.back });
  const roofed = new Set(model.ways.filter((way) => way.how === 'from').map((way) => way.to));

  // ----- behind it: the islands of the repositories whose building blocks are taken -----
  const isles = new Map<string, Isle>();
  const isle = (id: string, kind: Ground['kind'], house: boolean, words?: Isle['board']): Isle => {
    const known = isles.get(id) ?? { id, kind, cells: [], house, ...(words === undefined ? {} : { board: words }) };
    isles.set(id, known);
    return known;
  };
  const blockBoxes = laid.boxes.filter((box) => box.shape === 'block' || box.shape === 'chip');
  const alone = (key: string): void => {
    const fold = more(key);
    if (fold !== undefined) {
      isle(`more:${key}`, 'blocks', false).cells.push(fold);
    }
  };
  for (const kinds of [['component', 'files'], ['module'], ['package'], ['web']] as const) {
    for (const box of blockBoxes.filter((one) => (kinds as readonly string[]).includes(one.part.kind))) {
      const part = box.part;
      const foot = part.foot ?? '';
      const cell: Cell = { form: blockForm(part), tone: part.blocked === true ? 'blocked' : blockTone(part), part, rank: partRank(part, part.kind === 'package' ? RANK.chip : RANK.block) };
      if (part.kind === 'package') {
        const name = ecosystem(part);
        isle(`tray:${name}`, 'blocks', false, { text: trayName(name), rank: RANK.owner }).cells.push(cell);
      } else if (part.kind === 'web' || foot === '') {
        isle(`lone:${part.id}`, 'blocks', false).cells.push(cell);
      } else {
        isle(`from:${foot}`, 'blocks', true, { text: foot, rank: RANK.owner }).cells.push(cell);
      }
    }
    if (kinds[0] === 'component') {
      alone('blocks:plug');
    } else if (kinds[0] === 'module') {
      alone('blocks:module');
    } else if (kinds[0] === 'web') {
      alone('blocks:web');
    }
  }
  for (const [id, one] of isles) {
    const fold = id.startsWith('tray:') ? more(id) : undefined;
    if (fold !== undefined) {
      one.cells.push(fold);
    }
  }

  /** Lays a row of islands out from left to right around the middle, their near edges on one line. */
  const row = (list: readonly Isle[], edge: number, away: -1 | 1, cell: { readonly x: number; readonly z: number }, perRow: (count: number) => number): { minX: number; maxX: number } => {
    const sized = list.map((one) => {
      const cols = Math.max(1, Math.min(one.cells.length, perRow(one.cells.length)));
      const lines = Math.max(1, Math.ceil(one.cells.length / cols));
      const houseWidth = one.house ? 4.4 : 0;
      return { one, cols, lines, houseWidth, width: houseWidth + cols * cell.x + 1.8, depth: Math.max(lines * cell.z, one.house ? 4.4 : 0) + 2.6 };
    });
    const total = sized.reduce((sum, each) => sum + each.width, 0) + Math.max(0, sized.length - 1) * 3;
    let x = -total / 2;
    for (const each of sized) {
      const centre = { x: x + each.width / 2, z: edge + (away * each.depth) / 2 };
      grounds.push({ id: each.one.id, kind: each.one.kind, ...centre, width: each.width, depth: each.depth, ...(each.one.house ? { house: true } : {}) });
      const left = x + 0.9 + each.houseWidth + cell.x / 2;
      // The first row is the one nearest to who looks.
      const nearest = centre.z + ((each.lines - 1) * cell.z) / 2;
      each.one.cells.forEach((one, index) => stand(one, { x: left + (index % each.cols) * cell.x, z: nearest - Math.floor(index / each.cols) * cell.z }));
      if (each.one.board !== undefined) {
        board(each.one.board.text, each.one.board.sub, { x: centre.x, z: centre.z + each.depth / 2 - 0.2 }, each.one.board.rank);
      }
      x += each.width + 3;
    }
    return { minX: -total / 2, maxX: total / 2 };
  };
  const behind = row([...isles.values()], home.back - WATER, -1, CELL, (count) => (count <= 4 ? 2 : 3));

  // ----- the halls themselves, after the islands behind them: one reads from the back to the front -----
  columns.forEach((column, index) => {
    const x = firstX + index * PITCH.x;
    column.cells.forEach((cell, line) => stand(cell, { x, z: -line * PITCH.z }, cell.part !== undefined && roofed.has(cell.part.id)));
    board(column.name, column.sub, { x, z: 4.4 }, RANK.stage);
  });
  made.forEach((cell, index) => stand(cell, { x: firstX + columns.length * PITCH.x, z: -index * CELL.z }));
  board(model.home?.label ?? 'This repository', laid.labels.find((label) => label.kind === 'aside')?.text ?? laid.labels.find((label) => label.kind === 'zone' && label.text === 'Pipeline')?.sub, { x: 0, z: home.front - 0.3 }, RANK.home);
  const belt = columns.length === 0 ? undefined : { from: firstX - SIZE.hall.width / 2 - 0.6, to: firstX + (columns.length - 1) * PITCH.x + SIZE.hall.width / 2 + 0.6, z: 2.6 };

  // ----- in front of it: a yard for every registry, a container for every image -----
  const yards: Isle[] = [];
  const bays = laid.labels.filter((label) => label.kind === 'bay');
  let bay = 0;
  const depot = (id: string, blocked: boolean): Cell | undefined => {
    const part = model.parts.get(id);
    return part === undefined ? undefined : { form: 'depot', tone: blocked ? 'blocked' : 'image', part, rank: RANK.depot };
  };
  const container = (part: Part): Cell => ({ form: 'container', tone: part.blocked === true ? 'blocked' : 'image', part, rank: partRank(part, part.built === true ? RANK.lead : RANK.image) });
  const yardCols = new Map<string, { used: number; built: number; hasDepot: boolean; bays: string[] }>();
  for (const store of model.stores.filter((one) => !one.outside)) {
    const building = store.node === undefined ? undefined : depot(store.node.id, false);
    const used: Cell[] = store.used.filter((part) => inSight.has(part.id)).map(container);
    const built: Cell[] = store.built.filter((part) => inSight.has(part.id)).map(container);
    const [usedFold, builtFold] = [more(`${store.id}:used`), more(`${store.id}:built`)];
    if (usedFold !== undefined) {
      used.push(usedFold);
    }
    if (builtFold !== undefined) {
      built.push(builtFold);
    }
    const said: string[] = [];
    for (const side of [store.used, store.built]) {
      if (side.length > 0) {
        said.push(bays[bay]?.text ?? '');
        bay += 1;
      }
    }
    yardCols.set(store.id, { used: used.length, built: built.length, hasDepot: building !== undefined, bays: said });
    yards.push({ id: store.id, kind: 'store', cells: [...(building === undefined ? [] : [building]), ...used, ...built], house: false, ...(building === undefined ? { board: { text: store.label, rank: RANK.depot } } : {}) });
  }
  /** A yard: the depot at the left, then what is taken from it, then what is built here. */
  const yard = (list: readonly Isle[], edge: number, away: -1 | 1): { minX: number; maxX: number } => {
    const sized = list.map((one) => {
      const counts = yardCols.get(one.id) ?? { used: 0, built: 0, hasDepot: false, bays: [] };
      const perRow = (count: number): number => (count <= 3 ? Math.max(1, count) : count <= 8 ? Math.ceil(count / 2) : 4);
      const [usedCols, builtCols] = [counts.used === 0 ? 0 : perRow(counts.used), counts.built === 0 ? 0 : perRow(counts.built)];
      const lines = Math.max(1, usedCols === 0 ? 0 : Math.ceil(counts.used / usedCols), builtCols === 0 ? 0 : Math.ceil(counts.built / builtCols));
      const gap = usedCols > 0 && builtCols > 0 ? 1.8 : 0;
      const depotWidth = counts.hasDepot ? 4.6 : 0.6;
      return { one, counts, usedCols, builtCols, lines, gap, depotWidth, width: Math.max(depotWidth + (usedCols + builtCols) * SLOT.x + gap + 1.6, 7.4), depth: Math.max(lines * SLOT.z + 2.4, 6) };
    });
    const total = sized.reduce((sum, each) => sum + each.width, 0) + Math.max(0, sized.length - 1) * 3;
    let x = -total / 2;
    for (const each of sized) {
      const centre = { x: x + each.width / 2, z: edge + (away * each.depth) / 2 };
      const nearest = centre.z + ((each.lines - 1) * SLOT.z) / 2;
      const cells = [...each.one.cells];
      if (each.counts.hasDepot) {
        const building = cells.shift();
        if (building !== undefined) {
          stand(building, { x: x + 0.9 + SIZE.depot.width / 2, z: centre.z - each.depth / 2 + 1 + SIZE.depot.depth / 2 });
        }
      }
      const usedLeft = x + 0.8 + each.depotWidth + SLOT.x / 2;
      const builtLeft = usedLeft + each.usedCols * SLOT.x + each.gap;
      cells.slice(0, each.counts.used).forEach((cell, index) => stand(cell, { x: usedLeft + (index % each.usedCols) * SLOT.x, z: nearest - Math.floor(index / each.usedCols) * SLOT.z }));
      cells.slice(each.counts.used).forEach((cell, index) => stand(cell, { x: builtLeft + (index % each.builtCols) * SLOT.x, z: nearest - Math.floor(index / each.builtCols) * SLOT.z }));
      const divider = each.gap > 0 ? builtLeft - SLOT.x / 2 - each.gap / 2 : undefined;
      grounds.push({ id: each.one.id, kind: each.one.kind, ...centre, width: each.width, depth: each.depth, ...(divider === undefined ? {} : { divider }) });
      const front = centre.z + each.depth / 2 - 0.2;
      const said = [...each.counts.bays];
      if (each.usedCols > 0) {
        board(said.shift() ?? '', undefined, { x: usedLeft + ((each.usedCols - 1) * SLOT.x) / 2, z: front }, RANK.bay);
      }
      if (each.builtCols > 0) {
        board(said.shift() ?? '', undefined, { x: builtLeft + ((each.builtCols - 1) * SLOT.x) / 2, z: front }, RANK.bay);
      }
      if (each.one.board !== undefined) {
        board(each.one.board.text, each.one.board.sub, { x: centre.x, z: centre.z - each.depth / 2 + 0.6 }, each.one.board.rank, 1);
      }
      x += each.width + 3;
    }
    return { minX: -total / 2, maxX: total / 2 };
  };
  const before = yard(yards, home.front + WATER, 1);

  // ----- right of it: where it runs, an island each -----
  const runCells: Cell[] = laid.boxes.filter((box) => box.shape === 'run').map((box) => ({ form: box.part.kind === 'environment' ? 'town' : box.part.kind === 'stack' ? 'plant' : 'yard', tone: 'run', part: box.part, rank: partRank(box.part, RANK.run) }));
  const runFold = more('runs');
  if (runFold !== undefined) {
    runCells.push(runFold);
  }
  const perColumn = runCells.length <= 4 ? Math.max(1, runCells.length) : Math.ceil(runCells.length / 2);
  const piers = new Map<string, Spot>();
  const middle = (home.back + home.front) / 2;
  /** How far the land that is there by now reaches to one side, within a stretch from back to front. */
  const reach = (side: -1 | 1, from: number, to: number): number => Math.max(...grounds.filter((ground) => ground.z + ground.depth / 2 > from && ground.z - ground.depth / 2 < to).map((ground) => side * ground.x + ground.width / 2));
  const runsDeep = (Math.min(perColumn, runCells.length) - 1) * RUN.pitch + RUN.depth + 4;
  const right = reach(1, middle - runsDeep / 2, middle + runsDeep / 2);
  let maxRunX = right;
  runCells.forEach((cell, index) => {
    const [column, line] = [Math.floor(index / perColumn), index % perColumn];
    const count = Math.min(perColumn, runCells.length - column * perColumn);
    const centre = { x: right + 8.5 + RUN.width / 2 + column * RUN.across, z: middle + (line - (count - 1) / 2) * RUN.pitch };
    const small = cell.form === 'more';
    grounds.push({ id: `run:${cell.part?.id ?? 'more'}`, kind: 'run', ...centre, width: small ? 4.4 : RUN.width, depth: small ? 3.6 : RUN.depth });
    stand(cell, { x: centre.x + (small ? 0 : 0.4), z: centre.z - (small ? 0 : 0.5) });
    if (cell.part?.kind === 'environment') {
      piers.set(cell.part.id, { x: centre.x - RUN.width / 2 - 3.3, z: centre.z + 1.6 });
    }
    maxRunX = Math.max(maxRunX, centre.x + RUN.width / 2);
  });

  // ----- left of it, behind the buoys: what jobs cannot reach -----
  const lots = model.stores.filter((one) => one.outside);
  let barrier: WorldPlan['barrier'];
  let minLotX = Math.min(home.minX, behind.minX, before.minX);
  if (lots.length > 0) {
    const sized = lots.map((store) => {
      const building = store.node === undefined ? undefined : depot(store.node.id, true);
      const cells: Cell[] = [...store.used, ...store.built].filter((part) => inSight.has(part.id)).map(container);
      const fold = more(`${store.id}:used`);
      if (fold !== undefined) {
        cells.push(fold);
      }
      const lines = Math.max(1, cells.length);
      return { store, building, cells, width: (building === undefined ? 0.6 : 4.6) + SLOT.x + 1.6, depth: Math.max(lines * SLOT.z + 2.4, 6) };
    });
    const total = sized.reduce((sum, each) => sum + each.depth, 0) + (sized.length - 1) * 3;
    const left = -reach(-1, middle - total / 2 - 5.5, middle + total / 2 + 5.5);
    let z = middle - total / 2;
    for (const each of sized) {
      const centre = { x: left - 9.4 - each.width / 2, z: z + each.depth / 2 };
      grounds.push({ id: each.store.id, kind: 'outside', ...centre, width: each.width, depth: each.depth });
      const x = centre.x - each.width / 2;
      if (each.building !== undefined) {
        stand(each.building, { x: x + 0.9 + SIZE.depot.width / 2, z: centre.z - each.depth / 2 + 1 + SIZE.depot.depth / 2 });
      } else {
        board(each.store.label, 'out of reach for jobs', { x: centre.x, z: centre.z - each.depth / 2 + 0.6 }, RANK.depot, 1);
      }
      const nearest = centre.z + ((each.cells.length - 1) * SLOT.z) / 2;
      each.cells.forEach((cell, index) => stand(cell, { x: x + (each.building === undefined ? 0.6 : 4.6) + 0.8 + SLOT.x / 2, z: nearest - index * SLOT.z }));
      minLotX = Math.min(minLotX, x);
      z += each.depth + 3;
    }
    barrier = { x: left - 4.7, from: middle - total / 2 - 3.5, to: middle + total / 2 + 3.5 };
  }

  // ----- what is said about a zone that has nothing in it -----
  const band = laid.frames.find((frame) => frame.kind === 'band');
  for (const note of laid.labels.filter((label) => label.kind === 'note')) {
    const where = band === undefined || note.y < band.y ? { x: 0, z: home.back - WATER - 2 } : note.y > band.y + band.height ? { x: 0, z: home.front + WATER + 2 } : { x: 0, z: 0 };
    board(note.text, note.sub, where, RANK.note, 0.6);
  }

  // ----- the ways -----
  const byId = new Map(things.map((thing) => [thing.id, thing]));
  const top = (thing: Thing): Lane['start'] => ({ x: thing.x, y: thing.height + (thing.roof === true ? 0.9 : 0), z: thing.z });
  const lanes: Lane[] = [];
  for (const wire of laid.wires) {
    const [from, to] = [wire.from.map((id) => byId.get(id)).filter((thing): thing is Thing => thing !== undefined), byId.get(wire.to)];
    if (from.length === 0 || to === undefined) {
      continue;
    }
    const starts = from.map(top);
    const start = { x: starts.reduce((sum, one) => sum + one.x, 0) / starts.length, y: Math.max(...starts.map((one) => one.y)), z: starts.reduce((sum, one) => sum + one.z, 0) / starts.length };
    lanes.push({ id: wire.id, from: from.map((thing) => thing.id), to: to.id, tone: wire.tone, guessed: wire.guessed, main: wire.main, blocked: wire.tone === 'blocked', ship: to.form === 'town' && wire.ways.some((way) => way.how === 'deploys'), start, end: top(to) });
  }
  const quay = lanes.some((lane) => lane.ship) ? { x: home.maxX + 1.7, z: home.front - 4.6 } : undefined;

  const height = Math.max(4, ...things.map((thing) => thing.height + (thing.roof === true ? 0.9 : 0)));
  const bounds = {
    minX: Math.min(...grounds.map((ground) => ground.x - ground.width / 2), barrier === undefined ? 0 : barrier.x) - 1.5,
    maxX: Math.max(...grounds.map((ground) => ground.x + ground.width / 2), maxRunX) + 1.5,
    minZ: Math.min(...grounds.map((ground) => ground.z - ground.depth / 2)) - 1.5,
    maxZ: Math.max(...grounds.map((ground) => ground.z + ground.depth / 2)) + 1.5,
    height,
  };
  return { grounds, things, boards, lanes, ...(barrier === undefined ? {} : { barrier }), ...(quay === undefined ? {} : { quay }), piers, ...(belt === undefined ? {} : { belt }), bounds, order };
}

// ----- signs: which of them are shown where they would cover one another -----

export interface SignBox {
  readonly id: string;
  /** Where its thing is on the page: the sign stands above that point, centred. */
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly rank: number;
  /** In front of the camera at all. */
  readonly ahead: boolean;
  /** The name of a place and not of a thing: it stands where the place is, or not at all. */
  readonly fixed?: boolean;
  /** How wide the sign is with only its first words, where it can say less. */
  readonly brief?: number;
}

export type SignState = 'full' | 'pin' | 'out';

export interface PlacedSign {
  readonly state: SignState;
  /** The left and the top of the sign, or of its pin. */
  readonly left: number;
  readonly top: number;
  /** How far above its usual place the sign stands, to have room: a line leads down from it then. */
  readonly raised: number;
  /** Only its first words had room. */
  readonly brief?: boolean;
}

const PIN = 8;
/** How far a sign stands above the point it names, and how far signs keep from one another. */
const LIFT = 8;
const APART = 3;
/**
 * How many rows of signs may stand above one another before a sign gives way to a pin: the
 * lower the frame, the fewer, or a small picture would lie under its own signs.
 */
const rowsIn = (height: number): number => Math.max(2, Math.min(7, Math.floor(height / 120)));

/**
 * Places the signs of a picture in a frame, the most important first. A sign is shown in
 * full where it covers no other and stays inside the frame: straight above its thing, moved
 * sideways a little, or a row or more higher, from where a line leads down to it. Otherwise
 * it is a small pin at its thing, and where even that would lie under a sign, it is left out
 * until there is room. `before` keeps a sign that was shown from
 * giving way to one of the same rank, so that nothing flickers while the picture turns.
 */
export function placeSigns(signs: readonly SignBox[], frame: { readonly width: number; readonly height: number }, before: ReadonlyMap<string, SignState> = new Map()): Map<string, PlacedSign> {
  const placed = new Map<string, PlacedSign>();
  const taken: { left: number; top: number; right: number; bottom: number }[] = [];
  const free = (left: number, top: number, width: number, height: number): boolean => left >= 2 && top >= 2 && left + width <= frame.width - 2 && top + height <= frame.height - 2 && !taken.some((one) => left < one.right + APART && left + width > one.left - APART && top < one.bottom + APART && top + height > one.top - APART);
  const sorted = signs.map((sign, index) => ({ sign, index })).sort((a, b) => b.sign.rank + (before.get(b.sign.id) === 'full' ? 0.5 : 0) - (a.sign.rank + (before.get(a.sign.id) === 'full' ? 0.5 : 0)) || a.index - b.index);
  const pins: (typeof sorted)[number]['sign'][] = [];
  const rows = rowsIn(frame.height);
  for (const { sign } of sorted) {
    if (!sign.ahead || sign.x < -sign.width || sign.x > frame.width + sign.width || sign.y < 0 || sign.y > frame.height + sign.height) {
      placed.set(sign.id, { state: 'out', left: 0, top: 0, raised: 0 });
      continue;
    }
    let found: (PlacedSign & { width: number }) | undefined;
    for (const [width, brief] of sign.brief === undefined ? [[sign.width, false] as const] : [[sign.width, false] as const, [sign.brief, true] as const]) {
      const centred = sign.x - width / 2;
      // Straight above first, then as far to either side as leaves its point below it.
      const sides = [centred, centred - width / 4, centred + width / 4, centred - width / 2 + 8, centred + width / 2 - 8, Math.max(2, Math.min(frame.width - 2 - width, centred))];
      for (let row = 0; row < (sign.fixed === true ? 1 : rows) && found === undefined; row += 1) {
        const raised = row * (sign.height + APART);
        const top = sign.y - LIFT - sign.height - raised;
        const left = sides.find((one) => free(one, top, width, sign.height));
        found = left === undefined ? undefined : { state: 'full', left, top, raised, width, ...(brief ? { brief } : {}) };
      }
    }
    if (found === undefined) {
      pins.push(sign);
      continue;
    }
    taken.push({ left: found.left, top: found.top, right: found.left + found.width, bottom: found.top + sign.height });
    placed.set(sign.id, { state: found.state, left: found.left, top: found.top, raised: found.raised, ...(found.brief === true ? { brief: true } : {}) });
  }
  for (const sign of pins) {
    const [left, top] = [sign.x - PIN / 2, sign.y - LIFT - PIN];
    const fits = free(left, top, PIN, PIN);
    if (fits) {
      taken.push({ left, top, right: left + PIN, bottom: top + PIN });
    }
    placed.set(sign.id, { state: fits ? 'pin' : 'out', left, top, raised: 0 });
  }
  return placed;
}

/**
 * The thing next to the current one in the direction of an arrow key, by where they are on
 * the page: the nearest that way, where being off to the side counts more.
 */
export function nextOnPage(points: readonly { readonly id: string; readonly x: number; readonly y: number }[], current: string | undefined, dx: number, dy: number): string | undefined {
  const from = points.find((point) => point.id === current);
  if (from === undefined) {
    return points[0]?.id;
  }
  let best: { id: string; cost: number } | undefined;
  for (const point of points) {
    const [x, y] = [point.x - from.x, point.y - from.y];
    const along = x * dx + y * dy;
    if (point.id === from.id || along <= 0) {
      continue;
    }
    const cost = along + 2.5 * Math.abs(x * dy + y * dx);
    if (best === undefined || cost < best.cost) {
      best = { id: point.id, cost };
    }
  }
  return best?.id;
}
