import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';
import { linesAsks, linesLayout, linesModel, linesPath, linesWords } from '../../src/shared/mapLines';
import { jobId, worksAsks, type WorksModel, worksModel, worksPath, worksWords } from '../../src/shared/mapWorks';
import { DENSEST, type Rect, worksLayout, type WorksLayout } from '../../src/shared/mapWorksLayout';
import type { RepoMap } from '../../src/shared/workbench';
import { repoMap } from '../../src/shared/workbenchRead';
import { StandIn, type StandInOptions } from '../standin/workbench';

const CWD = '/work/shop/checkout-service';
const HOME = 'repo:checkout';

async function mapOf(options: StandInOptions = {}, scope: 'repository' | 'folder' = 'repository'): Promise<RepoMap> {
  return repoMap(await new StandIn(options).call('repo/map', { cwd: CWD, scope }));
}

/** Every key that can be unfolded in a picture, so that it can be laid out with nothing folded. */
function everything(laid: WorksLayout): Set<string> {
  return new Set(laid.folds.map((fold) => fold.key));
}

interface Stretch {
  readonly net: string;
  readonly ends: readonly [string, string];
  readonly x1: number;
  readonly y1: number;
  readonly x2: number;
  readonly y2: number;
}

function stretches(laid: WorksLayout): Stretch[] {
  return laid.wires.flatMap((wire) =>
    wire.points.slice(1).map((point, index) => {
      const before = wire.points[index] ?? point;
      return { net: wire.net, ends: [wire.from[0] ?? '', wire.to] as const, x1: Math.min(before.x, point.x), y1: Math.min(before.y, point.y), x2: Math.max(before.x, point.x), y2: Math.max(before.y, point.y) };
    }),
  );
}

/** Whether a stretch of a way runs through the inside of a rectangle. Touching its edge is how a way arrives. */
function through(stretch: Stretch, rect: Rect): boolean {
  return stretch.x1 < rect.x + rect.width - 0.5 && stretch.x2 > rect.x + 0.5 && stretch.y1 < rect.y + rect.height - 0.5 && stretch.y2 > rect.y + 0.5;
}

/** What is wrong with a picture: ways through boxes or words, ways on top of one another, boxes on top of one another. */
function faults(laid: WorksLayout): string[] {
  const found: string[] = [];
  const all = stretches(laid);
  for (const stretch of all) {
    if (stretch.x1 !== stretch.x2 && stretch.y1 !== stretch.y2) {
      found.push(`a way of ${stretch.net} does not run at a right angle`);
    }
    for (const box of laid.boxes) {
      if (through(stretch, box)) {
        found.push(`a way of ${stretch.net} runs through the box ${box.id}`);
      }
    }
    for (const label of laid.labels) {
      if (through(stretch, label)) {
        found.push(`a way of ${stretch.net} runs through the words "${label.text}"`);
      }
    }
    for (const fold of laid.folds) {
      if (through(stretch, fold)) {
        found.push(`a way of ${stretch.net} runs through the fold ${fold.key}`);
      }
    }
  }
  // Two ways of different nets may cross, and never lie on one another.
  for (let one = 0; one < all.length; one += 1) {
    for (let two = one + 1; two < all.length; two += 1) {
      const [a, b] = [all[one], all[two]];
      if (a === undefined || b === undefined || a.net === b.net) {
        continue;
      }
      const upright = a.x1 === a.x2 && b.x1 === b.x2 && a.x1 === b.x1 && Math.min(a.y2, b.y2) - Math.max(a.y1, b.y1) > 1;
      const level = a.y1 === a.y2 && b.y1 === b.y2 && a.y1 === b.y1 && Math.min(a.x2, b.x2) - Math.max(a.x1, b.x1) > 1;
      if (upright || level) {
        found.push(`ways of ${a.net} and ${b.net} lie on one another at ${upright ? `x ${a.x1}` : `y ${a.y1}`}`);
      }
    }
  }
  const solid: (Rect & { name: string })[] = [...laid.boxes.map((box) => ({ ...box, name: box.id })), ...laid.folds.map((fold) => ({ ...fold, name: fold.key })), ...laid.labels.map((label) => ({ ...label, name: `"${label.text}"` }))];
  for (let one = 0; one < solid.length; one += 1) {
    for (let two = one + 1; two < solid.length; two += 1) {
      const [a, b] = [solid[one], solid[two]];
      if (a !== undefined && b !== undefined && a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height) {
        found.push(`${a.name} and ${b.name} lie on one another`);
      }
    }
  }
  for (const rect of solid) {
    if (rect.x < 0 || rect.y < 0 || rect.x + rect.width > laid.width || rect.y + rect.height > laid.height) {
      found.push(`${rect.name} is outside the picture`);
    }
  }
  return [...new Set(found)];
}

test('the works say what a job has to do with an image, a component and a package', async () => {
  const model = worksModel(await mapOf(), HOME);
  assert.deepEqual(model.stages.map((stage) => stage.name), ['build', 'plan', 'test', 'package', 'deploy']);
  // There is no box for an artifact: what is built stands in the warehouse of its registry.
  const store = model.stores.find((one) => one.label === 'registry.example.com');
  assert.deepEqual(store?.built.map((image) => image.title), ['shop/checkout-service']);
  assert.deepEqual(store?.used.map((image) => image.title), ['docker/docker', 'docker/node']);
  // What jobs cannot reach stands outside, with the job that wants it.
  const outside = model.stores.find((one) => one.outside);
  assert.equal(outside?.label, 'docker.io');
  assert.deepEqual(outside?.used.map((image) => image.id), ['image:python']);
  assert.equal(model.parts.get(jobId('contract'))?.sub, 'cannot start');

  // A component is plugged into exactly the jobs it brings.
  const fed = model.ways.filter((way) => way.from === 'component:build').map((way) => way.to);
  assert.deepEqual(fed, [jobId('build-image')]);
  assert.equal(model.blocks.find((block) => block.id === 'component:build')?.outdated, true);
  assert.equal(model.blocks.find((block) => block.id === 'component:build')?.foot, 'platform/ci-modules');
  assert.equal(model.blocks.find((block) => block.id === 'component:deploy')?.moving, true);

  // How the image is made: the job that builds it, what it builds on, and the component that brings the job.
  const path = worksPath(model, 'image:checkout');
  for (const id of [jobId('build-image'), 'image:node', 'component:build']) {
    assert.ok(path.has(id), `${id} is on the way of the image`);
  }
  assert.ok(!path.has(jobId('lint')));
  const said = worksWords(model, 'image:checkout');
  assert.match(said?.text ?? '', /^The job build-image builds this image on docker\/node and puts it into registry\.example\.com\./);
  assert.match(said?.text ?? '', /concluded from the commands/, 'a guess is said to be one');
  assert.match(worksWords(model, 'image:python')?.text ?? '', /The job contract wants this image from docker\.io\. Jobs here cannot reach it/);
  assert.match(worksWords(model, 'component:build')?.text ?? '', /the job build-image is written there, not here\. 1\.6\.0 is the newest\./);
  assert.match(worksWords(model, jobId('deploy-dev'))?.text ?? '', /Delivers to dev\./);
  // A job that delivers has one way out: the stack of that name hangs on the environment.
  assert.deepEqual(model.ways.filter((way) => way.from === jobId('deploy-dev') && way.how === 'deploys').map((way) => way.to), ['environment:dev']);
  const stack = model.runs.find((run) => run.kind === 'stack');
  assert.ok(stack !== undefined && model.ways.some((way) => way.from === 'environment:dev' && way.to === stack.id && way.certainty === 'guessed'));
  assert.ok(worksPath(model, stack.id).has(jobId('deploy-dev')), 'the jobs that deliver are on the way of the stack');
});

test('a plan names an environment and delivers nothing to it', async () => {
  const model = worksModel(await mapOf(), HOME);
  const stack = model.runs.find((run) => run.kind === 'stack');
  assert.ok(stack !== undefined);
  // It has to do with the stack it plans for, and with no environment.
  assert.deepEqual(model.ways.filter((way) => way.from === jobId('plan:test')).map((way) => [way.to, way.how]), [[stack.id, 'plans']]);
  assert.ok(!model.parts.has('environment:test'), 'only plans name test, so nothing is said to run there');
  assert.deepEqual(model.runs.filter((run) => run.kind === 'environment').map((run) => [run.title, run.sub]), [['dev', 'from deploy-dev'], ['prod', 'from apply:prod']]);
  assert.equal(model.parts.get(jobId('plan:test'))?.sub, 'plans for test');
  assert.match(worksWords(model, jobId('plan:test'))?.text ?? '', /Shows what would change in test, in .*, and changes nothing there: it delivers nothing\./);
  assert.match(worksWords(model, stack.id)?.text ?? '', /The jobs plan:dev, plan:test and plan:prod only plan for it and change nothing\./);
  // Picked, the plan and its stack are lit together. No way is drawn between them, at any density.
  assert.ok(worksPath(model, jobId('plan:test')).has(stack.id) && worksPath(model, stack.id).has(jobId('plan:test')));
  for (let dense = 0; dense <= DENSEST; dense += 1) {
    const laid = worksLayout(model, { dense });
    assert.deepEqual(laid.wires.filter((wire) => wire.from.some((id) => id.startsWith('job:plan:')) && !wire.to.startsWith('image:')), [], `dense ${dense}`);
  }
});

test('at rest only the main way is strong: what is built on, the build, the push, the delivery', async () => {
  const model = worksModel(await mapOf(), HOME);
  const laid = worksLayout(model);
  const main = laid.wires.filter((wire) => wire.main).map((wire) => `${wire.from[0] ?? ''} > ${wire.to}`);
  assert.deepEqual(main.sort(), ['image:node > job:build-image', 'job:apply:prod > environment:prod', 'job:build-image > image:checkout', 'job:deploy-dev > environment:dev']);
  assert.ok(laid.wires.length > main.length + 5, 'every other way is there, and steps back');
  // From the last stage, where it runs is straight across: out of the job, up or down, in.
  const across = laid.wires.find((wire) => wire.from[0] === jobId('deploy-dev') && wire.to === 'environment:dev');
  assert.equal(across?.points.length, 4);
  // What is out of reach ends at the line above its lot.
  const cut = laid.wires.find((wire) => wire.from[0] === 'image:python');
  assert.ok(cut?.cut !== undefined && laid.border !== undefined);
  assert.equal(cut.points[cut.cut]?.y, laid.border.y);
  assert.equal(cut.ghost, 'after');
});

test('the usual repository is seen at a glance in an editor with its side bar open', async () => {
  const model = worksModel(await mapOf(), HOME);
  // A window 1280 wide leaves about 850 for the picture, and it is shown no smaller than three
  // quarters: wider than this and it would have to be scrolled.
  const sizes = [0, 1, 2].map((dense) => worksLayout(model, { dense }));
  for (const laid of sizes) {
    assert.ok(laid.width <= 1130, `${laid.width} wide`);
  }
  assert.ok((sizes[1]?.height ?? 0) <= 580, `${sizes[1]?.height ?? 0} high without what jobs hand on`);
  assert.ok((sizes[1]?.height ?? 0) < (sizes[0]?.height ?? 0), 'a denser picture is lower');
  // The zones carry their names themselves: nothing stands in a column of its own at the left.
  const left = Math.min(...sizes[0]?.boxes.map((box) => box.x) ?? [0]);
  assert.ok(left <= 24, `the first box starts at ${left}`);
});

test('a question is offered only where the map has an answer', async () => {
  const model = worksModel(await mapOf(), HOME);
  assert.deepEqual(worksAsks(model).map((ask) => ask.text), ['How is our image made?', 'What does the component build do?', 'What is blocked?', 'What is outdated?']);
  const bare = worksModel(await mapOf({ empty: true }), HOME);
  assert.deepEqual(worksAsks(bare), []);
  assert.equal(bare.hasPipeline, false);
  const map = await mapOf();
  // Without an image that is built and without anything blocked, neither is asked about.
  const plain: RepoMap = { ...map, edges: map.edges.filter((edge) => edge.kind !== 'publishes' && edge.blocked !== true), ...(map.works === undefined ? {} : { works: { ...map.works, stages: map.works.stages.map((stage) => ({ ...stage, jobs: stage.jobs.map((job) => ({ ...job, links: job.links.filter((link) => link.how !== 'builds' && link.how !== 'pushes' && link.blocked !== true) })) })) } }) };
  const asked = worksAsks(worksModel(plain, HOME)).map((ask) => ask.text);
  assert.ok(!asked.includes('How is our image made?') && !asked.includes('What is blocked?'), asked.join(' | '));
});

test('no way of the works runs through a box or through words, whatever the size', async () => {
  const cases: [string, StandInOptions][] = [
    ['the usual repository', {}],
    ['without Terraform', { noTerraform: true }],
    ['a small repository', { small: true }],
    ['an empty repository', { empty: true }],
    ['sixty jobs', { jobs: 60 }],
    ['one hundred and forty jobs', { jobs: 140 }],
  ];
  for (const [name, options] of cases) {
    const model = worksModel(await mapOf(options), HOME);
    const folded = worksLayout(model);
    assert.deepEqual(faults(folded), [], `${name}, folded`);
    for (let dense = 1; dense <= DENSEST; dense += 1) {
      assert.deepEqual(faults(worksLayout(model, { dense })), [], `${name}, denser by ${dense}`);
      assert.deepEqual(faults(worksLayout(model, { dense, open: everything(worksLayout(model, { dense })) })), [], `${name}, denser by ${dense} and unfolded`);
    }
    assert.deepEqual(worksLayout(model), folded, `${name}: the same picture twice`);
    const open = worksLayout(model, { open: everything(folded) });
    assert.deepEqual(faults(open), [], `${name}, unfolded`);
    // What is picked stays in sight although it would be folded away.
    const hidden = [...model.parts.values()].find((part) => part.kind === 'job' && !folded.boxes.some((box) => box.id === part.id));
    if (hidden !== undefined) {
      const kept = worksLayout(model, { keep: new Set([hidden.id]) });
      assert.ok(kept.boxes.some((box) => box.id === hidden.id), `${name}: the picked job is shown`);
      assert.deepEqual(faults(kept), [], `${name}, with a picked job`);
    }
  }
});

test('a large repository is folded and unfolded, and its boxes keep their size', async () => {
  const model: WorksModel = worksModel(await mapOf({ jobs: 60 }), HOME);
  const jobs = model.stages.reduce((sum, stage) => sum + stage.jobs.length, 0);
  assert.equal(jobs, 60);
  assert.ok(model.stores.length >= 4, 'several registries, and one that is out of reach');
  const folded = worksLayout(model);
  const shown = folded.boxes.filter((box) => box.shape === 'job').length;
  assert.ok(shown < jobs && folded.folds.some((fold) => fold.key.startsWith('stage:')), `${shown} of ${jobs} jobs are shown, the rest is one press away`);
  const open = worksLayout(model, { open: everything(folded) });
  assert.equal(open.boxes.filter((box) => box.shape === 'job').length, jobs);
  // A box keeps its size: nothing gets smaller because there is more.
  const widths = new Set(open.boxes.filter((box) => box.shape === 'job').map((box) => box.width));
  assert.equal(widths.size, 1);
  assert.deepEqual([...widths], [...new Set(folded.boxes.filter((box) => box.shape === 'job').map((box) => box.width))]);
  // Denser, more is folded away, and what counts stays: the jobs that build and deliver.
  const dense = worksLayout(model, { dense: DENSEST });
  assert.ok(dense.boxes.filter((box) => box.shape === 'job').length < shown);
  assert.ok(dense.height < folded.height);
  assert.ok(dense.boxes.some((box) => box.id === jobId('build-image')) && dense.boxes.some((box) => box.id === jobId('deploy-dev')));
});

test('a folder is a line for everything shared, with a stop at every repository that uses it', async () => {
  const model = linesModel(await mapOf({}, 'folder'));
  const build = model.lines.find((line) => line.id === 'component:build');
  assert.equal(build?.origin?.label, 'platform/ci-modules');
  assert.equal(build?.newest, '1.6.0');
  const stops = new Map(build?.stops.map((stop) => [model.byId.get(stop.repo)?.label ?? '', stop]));
  assert.equal(stops.get('shop/checkout-service')?.state, 'old');
  assert.equal(stops.get('shop/checkout-service')?.version, '1.4.0');
  assert.equal(stops.get('shop/storefront')?.state, 'current');
  assert.equal(model.lines.find((line) => line.id === 'component:deploy')?.stops.find((stop) => stop.repo === HOME)?.state, 'moves');
  // The image this repository builds starts here and stops at those who run it.
  const image = model.lines.find((line) => line.id === 'image:checkout');
  assert.equal(image?.origin?.id, HOME);
  assert.deepEqual(image?.stops.map((stop) => model.byId.get(stop.repo)?.label), ['shop/search', 'shop/storefront']);
  assert.match(linesWords(model, 'component:build')?.text ?? '', /made in platform\/ci-modules\. \d+ repositories here use it\..*behind: the newest is 1\.6\.0/);
  assert.ok(linesPath(model, 'component:build').has(HOME));
  assert.ok(linesPath(model, HOME).has('component:build'));
  assert.ok(linesAsks(model).some((ask) => ask.text === 'Who uses the component build?'));

  const laid = linesLayout(model, { home: HOME });
  assert.equal(laid.columns[0]?.id, HOME, 'the repository one stands in comes first');
  for (const row of laid.rows) {
    assert.ok(row.stops.every((stop) => stop.y === row.y && stop.x >= row.from), 'a stop is on its line');
    assert.equal(new Set(row.stops.map((stop) => stop.x)).size, row.stops.length, 'no two stops of a line share a place');
  }
});

test('many repositories are folded by their group, and a line keeps one stop for each', async () => {
  const model = linesModel(await mapOf({ huge: 40 }, 'folder'));
  assert.ok(model.repos.length >= 40);
  const folded = linesLayout(model, { home: HOME });
  assert.ok(folded.columns.length < model.repos.length / 2, `${folded.columns.length} columns for ${model.repos.length} repositories`);
  const group = folded.spaces.find((space) => space.folded);
  assert.ok(group !== undefined);
  const open = linesLayout(model, { home: HOME, open: new Set(folded.spaces.map((space) => space.key)) });
  assert.equal(open.columns.length, new Set(open.rows.flatMap((row) => row.line.stops.map((stop) => stop.repo))).size);
  assert.ok(open.spaces.every((space) => !space.folded));
  // A picked repository is taken out of its folded group.
  const inside = model.repos.find((repo) => folded.columns.every((column) => column.id !== repo.id));
  assert.ok(inside !== undefined);
  assert.ok(linesLayout(model, { home: HOME, keep: new Set([inside.id]) }).columns.some((column) => column.id === inside.id));
  // A folded group has one stop that counts those behind it.
  const many = folded.rows.flatMap((row) => row.stops).find((stop) => stop.stops.length > 1);
  assert.match(many?.text ?? '', /^\d+ use it$/);
  const none = linesLayout(linesModel(await mapOf({ empty: true }, 'folder')));
  assert.deepEqual(none.rows, []);
});

test('no page writes a style attribute, which the policy of its panel would drop', () => {
  // The harness page has no such policy, so a place written as an attribute looks right there
  // and leaves every box in the corner of the real panel.
  const pages = ['src/workbench/page', 'src/webview'].flatMap((folder) => readdirSync(join(process.cwd(), folder), { recursive: true, encoding: 'utf8' }).map((name) => join(folder, name)));
  const sources = pages.filter((path) => path.endsWith('.ts'));
  assert.ok(sources.length > 10, String(sources.length));
  for (const path of sources) {
    const text = readFileSync(join(process.cwd(), path), 'utf8');
    assert.doesNotMatch(text, /\bstyle: |\bstyle,|setAttribute\('style'|cssText/, path);
  }
});
