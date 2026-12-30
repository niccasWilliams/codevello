// The world of a repository: the works once more, as a harbour. What is tested here is that
// it is the same works and nothing beside them, that its signs never cover one another, and
// that the camera stays where the world is.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { partSaid, type WorksModel, worksModel } from '../../src/shared/mapWorks';
import { DENSEST, worksLayout, type WorksLayout } from '../../src/shared/mapWorksLayout';
import { nextOnPage, placeSigns, type SignBox, worldDense, worldPlan, type WorldPlan } from '../../src/shared/mapWorld';
import { bounded, ease, eye, FOV, HOME, type Lens, limitsFor, projector, pulled, spring, type View, waterAt, whole } from '../../src/shared/worldCamera';
import { repoMap } from '../../src/shared/workbenchRead';
import { StandIn, type StandInOptions } from '../standin/workbench';

const CWD = '/work/shop/checkout-service';

async function worksOf(options: StandInOptions = {}): Promise<WorksModel> {
  return worksModel(repoMap(await new StandIn(options).call('repo/map', { cwd: CWD, scope: 'repository' })), 'repo:checkout');
}

async function worldOf(options: StandInOptions = {}, dense?: number): Promise<{ model: WorksModel; laid: WorksLayout; plan: WorldPlan }> {
  const model = await worksOf(options);
  const laid = worksLayout(model, { dense: dense ?? worldDense(model) });
  return { model, laid, plan: worldPlan(model, laid) };
}

const SIZES: readonly (readonly [string, StandInOptions])[] = [
  ['small', { small: true }],
  ['usual', {}],
  ['large', { jobs: 60 }],
];

test('the world holds every box of the works once, every fold, and nothing else', async () => {
  for (const [name, options] of SIZES) {
    for (let dense = 0; dense <= DENSEST; dense += 1) {
      const { laid, plan } = await worldOf(options, dense);
      const things = plan.things.map((thing) => thing.id).sort();
      assert.equal(new Set(things).size, things.length, `${name} at ${dense}: a thing stands twice`);
      const expected = [...laid.boxes.map((box) => box.id), ...laid.folds.map((fold) => `fold:${fold.key}`)];
      // The building of a registry is a thing of the world, and the works name it in a label.
      const depots = plan.things.filter((thing) => thing.form === 'depot').map((thing) => thing.id);
      assert.deepEqual(things, [...new Set([...expected, ...depots])].sort(), `${name} at ${dense}`);
      for (const thing of plan.things) {
        assert.ok(thing.name.trim() !== '', `${name}: ${thing.id} has no name`);
        assert.ok(thing.part !== undefined || thing.fold !== undefined, `${name}: ${thing.id} is neither a part nor a fold`);
      }
    }
  }
});

test('nothing in the world stands in something else, and every thing stands on land', async () => {
  for (const [name, options] of SIZES) {
    const { plan } = await worldOf(options);
    for (const [index, a] of plan.things.entries()) {
      for (const b of plan.things.slice(index + 1)) {
        const apart = Math.abs(a.x - b.x) >= (a.width + b.width) / 2 - 0.01 || Math.abs(a.z - b.z) >= (a.depth + b.depth) / 2 - 0.01;
        assert.ok(apart, `${name}: ${a.id} stands in ${b.id}`);
      }
      const land = plan.grounds.some((ground) => Math.abs(a.x - ground.x) <= ground.width / 2 && Math.abs(a.z - ground.z) <= ground.depth / 2);
      assert.ok(land, `${name}: ${a.id} stands in the water`);
    }
    for (const [index, a] of plan.grounds.entries()) {
      for (const b of plan.grounds.slice(index + 1)) {
        assert.ok(Math.abs(a.x - b.x) >= (a.width + b.width) / 2 || Math.abs(a.z - b.z) >= (a.depth + b.depth) / 2, `${name}: two islands lie in one another`);
      }
    }
    for (const thing of plan.things) {
      assert.ok(thing.x - thing.width / 2 >= plan.bounds.minX && thing.x + thing.width / 2 <= plan.bounds.maxX && thing.z - thing.depth / 2 >= plan.bounds.minZ && thing.z + thing.depth / 2 <= plan.bounds.maxZ, `${name}: ${thing.id} lies outside the world`);
    }
  }
});

test('the ways of the world are the ways of the works, one for one', async () => {
  const { laid, plan } = await worldOf();
  assert.equal(plan.lanes.length, laid.wires.length);
  const things = new Set(plan.things.map((thing) => thing.id));
  for (const lane of plan.lanes) {
    const wire = laid.wires.find((one) => one.id === lane.id);
    assert.ok(wire !== undefined, `the way ${lane.id} is not one of the works`);
    assert.deepEqual([lane.from, lane.to, lane.tone, lane.main, lane.guessed], [wire.from, wire.to, wire.tone, wire.main, wire.guessed]);
    assert.ok(things.has(lane.to) && lane.from.every((id) => things.has(id)), `the way ${lane.id} leads to nothing`);
  }
});

test('a ship sails only what is delivered: a plan delivers nothing', async () => {
  const { model, plan } = await worldOf();
  const ships = plan.lanes.filter((lane) => lane.ship);
  assert.ok(ships.length >= 2, `the deliveries to dev and to prod are sailed, and ${ships.length} are`);
  for (const lane of ships) {
    assert.equal(model.parts.get(lane.to)?.kind, 'environment');
    assert.ok(plan.piers.has(lane.to), `a ship lands at a pier, and ${lane.to} has none`);
    assert.ok(lane.from.every((id) => model.parts.get(id)?.job?.plans === undefined), `a job that plans sails nothing, and ${lane.from.join()} does`);
  }
  assert.ok(plan.quay !== undefined);
  // The jobs that only plan have no way at all, as in the works.
  const planners = [...model.parts.values()].filter((part) => part.kind === 'job' && part.job?.plans !== undefined).map((part) => part.id);
  assert.ok(planners.length >= 3, `${planners.length} jobs plan`);
  assert.deepEqual(plan.lanes.filter((lane) => lane.from.some((id) => planners.includes(id)) && lane.ship), []);
  // A repository that delivers nowhere has no quay and no ship.
  const none = worksLayout({ ...model, runs: [], ways: model.ways.filter((way) => way.how !== 'deploys') }, {});
  assert.equal(worldPlan({ ...model, runs: [] }, none).quay, undefined);
});

test('what jobs cannot reach lies behind the buoys, and only then are there buoys', async () => {
  const usual = await worldOf();
  const barrier = usual.plan.barrier;
  assert.ok(barrier !== undefined);
  const outside = usual.plan.grounds.filter((ground) => ground.kind === 'outside');
  assert.ok(outside.length >= 1);
  for (const ground of usual.plan.grounds) {
    assert.equal(ground.x + ground.width / 2 < barrier.x, ground.kind === 'outside', 'only what is out of reach lies behind the line');
  }
  const blocked = usual.plan.lanes.filter((lane) => lane.blocked);
  assert.ok(blocked.length >= 1, 'the way to what cannot be reached is there, and ends at the line');
  assert.equal((await worldOf({ small: true })).plan.barrier, undefined);
});

test('the keys reach every thing, each once', async () => {
  for (const [name, options] of SIZES) {
    const { plan } = await worldOf(options);
    assert.deepEqual([...plan.order].sort(), plan.things.map((thing) => thing.id).sort(), name);
  }
});

test('a large repository is folded as in the works, so that the world stays small', async () => {
  const [small, usual, large] = await Promise.all([worksOf({ small: true }), worksOf(), worksOf({ jobs: 60 })]);
  assert.equal(worldDense(small), 0);
  assert.equal(worldDense(usual), 0);
  assert.ok(worldDense(large) > 0);
  const folded = worldPlan(large, worksLayout(large, { dense: worldDense(large) }));
  const open = worldPlan(large, worksLayout(large, { dense: 0 }));
  assert.ok(folded.things.length < open.things.length);
  assert.ok(folded.things.length <= 90, `${folded.things.length} things for sixty jobs`);
  assert.ok(folded.things.some((thing) => thing.fold !== undefined), 'what is folded away is said, and can be opened');
  // What is picked stays in sight, whatever is folded.
  const hidden = open.things.find((thing) => thing.part !== undefined && !folded.things.some((one) => one.id === thing.id));
  assert.ok(hidden !== undefined);
  const kept = worldPlan(large, worksLayout(large, { dense: worldDense(large), keep: new Set([hidden.id]) }));
  assert.ok(kept.things.some((thing) => thing.id === hidden.id));
});

test('a thing says in the world what it says in the works', async () => {
  const model = await worksOf();
  const python = [...model.parts.values()].find((part) => part.title === 'python');
  assert.ok(python !== undefined);
  assert.match(partSaid(python), /^python, .*blocked/);
  const build = [...model.parts.values()].find((part) => part.outdated === true);
  assert.ok(build !== undefined);
  assert.match(partSaid(build), /outdated, the newest is 1\.6\.0/);
  assert.match(partSaid(build, { badge: 'the plan: 2 to add', deep: true }), /the plan: 2 to add, press Enter to look inside$/);
});

// ----- the signs -----

const FRAME = { width: 800, height: 500 };

function sign(id: string, x: number, y: number, more: Partial<SignBox> = {}): SignBox {
  return { id, x, y, width: 90, height: 18, rank: 1, ahead: true, ...more };
}

function covers(a: { left: number; top: number; width: number; height: number }, b: { left: number; top: number; width: number; height: number }): boolean {
  return a.left < b.left + b.width && a.left + a.width > b.left && a.top < b.top + b.height && a.top + a.height > b.top;
}

test('no sign covers another, and none leaves the frame', () => {
  // A crowd: forty signs on a small spot, some at the very edge.
  const signs = Array.from({ length: 40 }, (_, index) => sign(`s${index}`, 300 + (index % 8) * 34, 200 + Math.floor(index / 8) * 16, { rank: index % 3 }));
  signs.push(sign('edge', 4, 30), sign('corner', 798, 498), sign('behind', 400, 250, { ahead: false }), sign('far', 2000, 250));
  const placed = placeSigns(signs, FRAME);
  assert.equal(placed.size, signs.length, 'every sign is accounted for');
  const shown = signs.flatMap((one) => {
    const at = placed.get(one.id);
    return at === undefined || at.state === 'out' ? [] : [{ id: one.id, left: at.left, top: at.top, width: at.state === 'pin' ? 8 : one.width, height: at.state === 'pin' ? 8 : one.height }];
  });
  for (const [index, a] of shown.entries()) {
    assert.ok(a.left >= 0 && a.top >= 0 && a.left + a.width <= FRAME.width && a.top + a.height <= FRAME.height, `${a.id} leaves the frame`);
    for (const b of shown.slice(index + 1)) {
      assert.ok(!covers(a, b), `${a.id} covers ${b.id}`);
    }
  }
  assert.equal(placed.get('behind')?.state, 'out');
  assert.equal(placed.get('far')?.state, 'out');
  assert.equal(placed.get('edge')?.state, 'full', 'a sign at the edge is moved into the frame');
  const full = shown.filter((one) => one.width > 8).length;
  assert.ok(full >= 15, `a crowd is not given up on: signs stand above one another, and only ${full} of them do`);
});

test('where two signs want one place, the more important one gets it and the other stands higher', () => {
  const placed = placeSigns([sign('low', 400, 300, { rank: 1 }), sign('high', 400, 300, { rank: 5 })], FRAME);
  assert.deepEqual([placed.get('high')?.state, placed.get('high')?.raised], ['full', 0]);
  assert.equal(placed.get('low')?.state, 'full');
  assert.ok((placed.get('low')?.raised ?? 0) > 0, 'a line leads down from a sign that stands higher');
  // The name of a place stands where the place is, shorter if need be, or not at all.
  const place = placeSigns([sign('thing', 400, 300, { rank: 5, width: 60 }), sign('other', 560, 300, { rank: 5, width: 60 }), sign('place', 480, 300, { rank: 1, width: 120, fixed: true, brief: 40 }), sign('gone', 400, 300, { rank: 0, fixed: true })], FRAME);
  assert.deepEqual([place.get('place')?.state, place.get('place')?.brief, place.get('place')?.raised], ['full', true, 0]);
  assert.notEqual(place.get('gone')?.state, 'full');
});

test('a low frame has fewer rows of signs, so that a small picture does not lie under them', () => {
  const crowd = Array.from({ length: 12 }, (_, index) => sign(`s${index}`, 400, 330));
  const raisedIn = (height: number): number => Math.max(...[...placeSigns(crowd, { width: 800, height }).values()].map((one) => one.raised));
  assert.ok(raisedIn(380) < raisedIn(800), 'the higher frame lets signs stand higher');
  assert.ok(raisedIn(380) <= 2 * (18 + 3));
});

test('a sign that is shown does not give way to its equal while the picture turns', () => {
  const pair = [sign('a', 400, 300), sign('b', 400, 300)];
  const first = placeSigns(pair, FRAME);
  assert.equal(first.get('a')?.raised, 0);
  const second = placeSigns([...pair].reverse(), FRAME, new Map([['a', 'full'], ['b', 'pin']]));
  assert.equal(second.get('a')?.raised, 0, 'what was shown keeps its place');
});

test('an arrow key leads to the nearest thing that way on the page', () => {
  const points = [
    { id: 'a', x: 100, y: 100 },
    { id: 'b', x: 200, y: 110 },
    { id: 'c', x: 210, y: 300 },
    { id: 'd', x: 110, y: 240 },
  ];
  assert.equal(nextOnPage(points, 'a', 1, 0), 'b');
  assert.equal(nextOnPage(points, 'a', 0, 1), 'd');
  assert.equal(nextOnPage(points, 'b', 0, 1), 'c');
  assert.equal(nextOnPage(points, 'a', -1, 0), undefined, 'nothing lies that way');
  assert.equal(nextOnPage(points, undefined, 1, 0), 'a');
});

// ----- the camera -----

const LENS: Lens = { fov: FOV, width: 1200, height: 540 };

test('shown whole, every corner of the world is inside the frame, as near as it goes', async () => {
  for (const [name, options] of SIZES) {
    const { plan } = await worldOf(options);
    for (const lens of [LENS, { fov: FOV, width: 420, height: 700 }]) {
      const boxes = plan.grounds.map((ground) => ({ minX: ground.x - ground.width / 2, maxX: ground.x + ground.width / 2, minZ: ground.z - ground.depth / 2, maxZ: ground.z + ground.depth / 2, height: plan.bounds.height }));
      const home = whole(boxes, lens);
      const see = projector(home, lens);
      const seen = boxes.flatMap((box) => [box.minX, box.maxX].flatMap((x) => [box.minZ, box.maxZ].flatMap((z) => [0, box.height].map((y) => see(x, y, z)))));
      for (const point of seen) {
        assert.ok(point.ahead && point.x >= 0 && point.x <= lens.width && point.y >= 0 && point.y <= lens.height, `${name}: a corner lies outside a frame of ${lens.width}`);
      }
      const [left, right, top, bottom] = [Math.min(...seen.map((point) => point.x)), Math.max(...seen.map((point) => point.x)), Math.min(...seen.map((point) => point.y)), Math.max(...seen.map((point) => point.y))];
      assert.ok(right - left >= lens.width - 100 || bottom - top >= lens.height - 60, `${name}: the world is shown smaller than it could be, ${Math.round(right - left)} by ${Math.round(bottom - top)} in ${lens.width} by ${lens.height}`);
    }
  }
});

test('the camera stays within its limits, and gives only a little when it is pulled past them', async () => {
  const { plan } = await worldOf();
  const home = whole([plan.bounds], LENS);
  const limits = limitsFor(plan.bounds, home);
  const wild: View = { x: 9000, z: -9000, turn: 40, tilt: 3, away: 0.001 };
  const kept = bounded(wild, limits);
  assert.ok(kept.x <= limits.maxX && kept.z >= limits.minZ && kept.turn <= limits.turn[1] && kept.tilt <= limits.tilt[1] && kept.away >= limits.away[0]);
  assert.ok(limits.tilt[1] < Math.PI / 2 - 0.4, 'the camera never looks along the water');
  assert.ok(limits.away[1] <= home.away * 1.2, 'nor from so far that the world is a dot');
  assert.deepEqual(bounded(home, limits), home, 'the whole is within the limits');
  const stretched = pulled(wild, limits);
  assert.ok(stretched.turn > kept.turn && stretched.turn < kept.turn + 0.5, 'past a limit the picture follows a little, and not far');
  assert.ok(stretched.x > kept.x && stretched.x < kept.x + (limits.maxX - limits.minX));
  // The eye is always above the water.
  assert.ok((eye(kept)[1] ?? 0) > 1);
});

test('the camera comes to rest where it is sent, without swinging on', () => {
  const view: View = { x: 0, z: 0, turn: 0, tilt: 0.8, away: 60 };
  const goal: View = { x: 12, z: -6, turn: 0.6, tilt: 0.7, away: 40 };
  const speed: View = { x: 0, z: 0, turn: 0, tilt: 0, away: 0 };
  let frames = 0;
  let over = 0;
  while (spring(view, goal, speed, 1 / 60) && frames < 600) {
    frames += 1;
    over = Math.max(over, view.x - goal.x);
  }
  assert.ok(frames > 10 && frames < 120, `it took ${frames} frames`);
  assert.deepEqual(view, goal, 'at rest it is exactly there');
  assert.ok(over < 0.4, `it swung ${over} past`);
  assert.equal(spring(view, goal, speed, 1 / 60), false, 'and stays at rest, so that nothing is drawn');
});

test('a change of place starts gently and comes in long', () => {
  assert.equal(ease(0), 0);
  assert.equal(ease(1), 1);
  assert.ok(ease(0.5) > 0.75, 'most of the way lies behind it at half time');
  for (let step = 1; step <= 20; step += 1) {
    assert.ok(ease(step / 20) >= ease((step - 1) / 20), 'it never goes back');
  }
});

test('the point of the water under the pointer is found again where it is shown', () => {
  const view: View = { x: 3, z: -4, turn: HOME.turn, tilt: HOME.tilt, away: 70 };
  const seen = projector(view, LENS)(10, 0, 6);
  const back = waterAt(view, LENS, seen.x, seen.y);
  assert.ok(back !== undefined && Math.abs(back.x - 10) < 0.01 && Math.abs(back.z - 6) < 0.01);
  assert.equal(waterAt({ ...view, tilt: 1.5 }, LENS, 600, 2), undefined, 'above the horizon there is no water');
});
