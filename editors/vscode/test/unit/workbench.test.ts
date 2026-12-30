import assert from 'node:assert/strict';
import { test } from 'node:test';
import { layout, type Layout, NODE_HEIGHT, NODE_WIDTH, type Placed, reach, touching } from '../../src/shared/mapLayout';
import { versionHints } from '../../src/shared/versionHints';
import type { MapEdge, MapNode, RepoMap, VersionUse } from '../../src/shared/workbench';
import { failureOf, fromWorkbench, isPart, READ_METHODS } from '../../src/shared/workbenchMessages';
import { distance, gitlabStatus, gitStatus, jobLog, moduleAnswer, outcome, overview, pipelineDetail, pipelineRuns, planAnswer, planAnswers, prepared, protectedRefs, repoMap, strategyPlan, templateAnswer, terraform, versions } from '../../src/shared/workbenchRead';
import { branchName, isRefName, namePiece, nextStep, pinWords, planProgress, since, useStateWords } from '../../src/shared/workbenchWords';
import { StandIn } from '../standin/workbench';

const CWD = '/work/shop/checkout-service';

test('the workbench page may read what it shows and can name nothing that changes anything', () => {
  assert.deepEqual(fromWorkbench({ type: 'ready', extra: 1 }), { type: 'ready' });
  assert.deepEqual(fromWorkbench({ type: 'read', id: 1, method: 'repo/map', params: { scope: 'folder' } }), { type: 'read', id: 1, method: 'repo/map', params: { scope: 'folder' } });
  assert.deepEqual(fromWorkbench({ type: 'run', id: 2, preview: 'p1', typed: '2.8.0', confirm: true }), { type: 'run', id: 2, preview: 'p1', typed: '2.8.0' });
  assert.deepEqual(fromWorkbench({ type: 'tokenPage', scope: 'read_api' }), { type: 'tokenPage', scope: 'read_api' });
  assert.deepEqual(fromWorkbench({ type: 'part', part: 'versions' }), { type: 'part', part: 'versions' });
  // A question for the chat may name the chat it opens, and a chat the host named can be shown.
  assert.deepEqual(fromWorkbench({ type: 'askChat', about: 'The job failed.', log: 'not ok 14', title: 'Failed job unit', send: true }), { type: 'askChat', about: 'The job failed.', log: 'not ok 14', title: 'Failed job unit' });
  assert.deepEqual(fromWorkbench({ type: 'askChat', about: 'The job failed.', log: 'not ok 14', title: 'x'.repeat(200) }), { type: 'askChat', about: 'The job failed.', log: 'not ok 14' });
  assert.deepEqual(fromWorkbench({ type: 'showChat', key: 'c2', place: 'tab' }), { type: 'showChat', key: 'c2' });
  assert.equal(fromWorkbench({ type: 'showChat', key: '' }), undefined);
  assert.equal(fromWorkbench({ type: 'showChat', key: 7 }), undefined);

  const refused: unknown[] = [
    undefined,
    'ready',
    { type: 'eval' },
    { type: 'read', id: 1, method: 'actions/run', params: {} },
    { type: 'read', id: 1, method: 'actions/preview', params: {} },
    { type: 'read', id: 1, method: 'gitlab/signIn', params: {} },
    { type: 'read', id: 1, method: 'session/prompt', params: {} },
    { type: 'read', id: 1.5, method: 'repo/map', params: {} },
    { type: 'read', id: 1, method: 'repo/map', params: [] },
    { type: 'preview', id: 1, request: { kind: 7 } },
    { type: 'preview', id: 1, request: {} },
    { type: 'run', id: 1 },
    { type: 'signIn', id: 1, host: 'gitlab.example.com' },
    { type: 'tokenPage', scope: 'sudo' },
    { type: 'command', name: 'workbench.action.terminal.new' },
    { type: 'part', part: 'settings' },
    { type: 'open', path: 7 },
  ];
  for (const message of refused) {
    assert.equal(fromWorkbench(message), undefined, JSON.stringify(message));
  }
  for (const method of READ_METHODS) {
    assert.doesNotMatch(method, /^actions\/|signIn|signOut|save|share/i, `${method} only reads`);
  }
  assert.equal(isPart('map'), true);
  assert.equal(isPart('__proto__'), false);
});

test('a refusal keeps its reason and what belongs to it, and an unknown one is not passed off as known', () => {
  assert.equal(failureOf({ code: -32601, message: 'Method not found' }).reason, 'unsupported');
  assert.equal(failureOf({ message: 'gone', closed: true }).reason, 'stopped');
  assert.deepEqual(failureOf({ code: -32000, message: 'Slow down.', data: { reason: 'rate_limited', retryAfter: 30 } }), { reason: 'rate_limited', message: 'Slow down.', retryAfter: 30 });
  assert.deepEqual(failureOf({ code: -32000, message: 'No.', data: { reason: 'forbidden', scope: 'api' } }), { reason: 'forbidden', message: 'No.', scope: 'api' });
  assert.equal(failureOf({ code: -32000, message: 'x', data: { reason: 'made_up' } }).reason, 'other');
  assert.equal(failureOf({ code: -32000, message: 'x', data: 'failed' }).reason, 'other');
  const half = failureOf({ code: -32000, message: 'Stopped halfway.', data: { reason: 'incomplete', done: ['Deleted the package'], left: ['Create the tag', 7], resume: { kind: 'gitlab.replaceVersion', tag: '2.8.0' } } });
  assert.deepEqual(half.done, ['Deleted the package']);
  assert.deepEqual(half.left, ['Create the tag']);
  assert.deepEqual(half.resume, { kind: 'gitlab.replaceVersion', tag: '2.8.0' });
  // What only belongs to one reason does not ride along with another.
  assert.equal(failureOf({ code: -32000, message: 'x', data: { reason: 'offline', resume: { kind: 'git.push' } } }).resume, undefined);
});

test('every answer of the stand-in reads whole, and an answer of the wrong shape reads as empty rather than as something', async () => {
  const program = new StandIn();
  const about = overview(await program.call('repo/overview', { cwd: CWD }));
  assert.equal(about.project, 'shop/checkout-service');
  assert.equal(about.findings.length, 3);
  const map = repoMap(await program.call('repo/map', { cwd: CWD, scope: 'repository' }));
  assert.ok(map.nodes.length >= 10 && map.edges.some((edge) => edge.blocked === true));
  const uses = versions(await program.call('repo/versions', { cwd: CWD }));
  assert.equal(uses.uses.length, 11);
  const status = gitStatus(await program.call('git/status', { cwd: CWD }));
  assert.equal(status.branch, 'feature/SHOP-412-retry-payments');
  assert.deepEqual(status.stages.map((stage) => stage.branch), ['dev', 'test', 'main']);
  const server = gitlabStatus(await program.call('gitlab/status', { cwd: CWD }));
  assert.equal(server.signedIn, true);
  assert.ok(server.features.some((feature) => feature.id === 'createMergeRequest' && feature.available));
  const runs = pipelineRuns(await program.call('gitlab/pipelines', { cwd: CWD, limit: 20 }));
  assert.equal(runs[0]?.id, 8124);
  const detail = pipelineDetail(await program.call('gitlab/pipeline', { cwd: CWD, id: 8124 }));
  assert.deepEqual(detail?.stages.map((stage) => stage.name), ['build', 'plan', 'test', 'package', 'deploy']);
  const far = distance(await program.call('repo/distance', { cwd: CWD }));
  assert.deepEqual([far?.differences.length, far?.intended.length], [11, 2]);
  assert.equal(templateAnswer(await program.call('repo/template', { cwd: CWD })).candidates.length, 2);
  assert.equal(moduleAnswer(await program.call('repo/module', { cwd: CWD, module: 'component:build' }))?.inputs.length, 2);
  const refs = protectedRefs(await program.call('gitlab/refs', { cwd: CWD }));
  assert.ok(refs.branches.some((branch) => branch.name === 'main' && branch.protected && !branch.forcePush));

  for (const wrong of [undefined, null, 7, 'text', [], { nodes: 'many', edges: {}, uses: 3, stages: [1, 2], branches: null }]) {
    assert.deepEqual(repoMap(wrong).nodes, []);
    assert.deepEqual(versions(wrong).uses, []);
    assert.deepEqual(gitStatus(wrong).stages, []);
    assert.deepEqual(pipelineRuns(wrong), []);
    assert.equal(pipelineDetail(wrong), undefined);
    assert.equal(prepared(wrong), undefined);
    assert.equal(gitlabStatus(wrong).signedIn, false);
    assert.deepEqual(protectedRefs(wrong).branches, []);
    assert.deepEqual(jobLog(wrong).sections, []);
  }
  // A grade of care nobody knows is the highest: nothing unknown may look harmless. Without a
  // name to type, such a change cannot be run at all.
  const unknown = prepared({ id: 'p1', preview: { title: 'Push', care: 'harmless', steps: [], warnings: [], blocked: null, undo: null, button: 'Push', confirm: null } });
  assert.equal(unknown?.preview.care, 'danger');
  assert.equal(unknown.preview.confirm, null);
  assert.equal(prepared({ id: 'p1', preview: { care: 'safe', steps: [], button: 'Push' } }), undefined, 'a preview without a title is none');
  assert.equal(prepared({ id: '', preview: { title: 'Push', care: 'safe', button: 'Push' } }), undefined);
});

test('a template, a distance and a module read whole, and what is not said is the careful answer', () => {
  const name = { project: 'platform/service-template', host: 'git.example.com' };
  const template = { name, label: 'platform/service-template', origin: 'private', own: false, folder: '/work/platform/service-template' };
  const answer = templateAnswer({ kind: 'application', kindCertainty: 'read', template, layers: [{ folder: '/work', origin: 'private', templates: { application: name, other: name, library: {} } }], candidates: [{ why: 'no name' }] });
  assert.equal(answer.template?.label, 'platform/service-template');
  assert.deepEqual(answer.layers[0]?.templates, { application: name });
  assert.deepEqual(answer.candidates, []);

  const one = { id: 'component:git.example.com/platform/components/lint|older', aspect: 'component', state: 'older', text: 'Older.', use: 'medium', certainty: 'read', there: { text: '2.0.0' }, here: { text: '1.0.0', place: { path: '/a', line: 3 } } };
  const far = distance({ template, differences: [{ ...one, fix: { kind: 'repo.changeVersion', use: 'u', to: '2.0.0', label: 'Change' } }, { ...one, aspect: 'mood' }, { ...one, fix: { kind: 'shell.run', label: 'Go' } }], intended: [{ ...one, origin: 'shared', reason: 'On purpose' }] });
  assert.deepEqual(far?.differences.map((entry) => entry.fix?.kind), ['repo.changeVersion', undefined]);
  assert.equal(far.intended[0]?.reason, 'On purpose');
  assert.equal(distance({ differences: [one] }), undefined, 'far from nothing');

  const module = moduleAnswer({ id: 'component:x', kind: 'component', name: 'lint', inputs: [{ name: 'stage' }], users: [{ project: 'a/b', folder: '/b', place: { path: '/b/x' }, inputs: { stage: 'test', level: 3 } }] });
  assert.equal(module?.inputs[0]?.required, true);
  assert.deepEqual([module.direct, module.reach.state, module.inputsComplete, module.versionCertainty], [false, 'unknown', false, 'guessed']);
  assert.deepEqual(module.users[0]?.inputs, { stage: 'test' });
  assert.equal(moduleAnswer({ id: 'x', kind: 'virus', name: 'x' }), undefined);
  const hub = moduleAnswer({ id: 'module:x', kind: 'terraform', name: 'hub', source: 'git::https://git.example.com/platform/hub.git', inputs: [{ name: 'key', sensitive: true }, { name: 'size', sensitive: 'no' }] });
  assert.equal(hub?.source, 'git::https://git.example.com/platform/hub.git');
  assert.deepEqual(hub.inputs.map((input) => input.sensitive), [true, undefined]);
  const backend = { ...one, aspect: 'backend' };
  assert.equal(distance({ template, differences: [backend] })?.differences[0]?.aspect, 'backend');
});

test('a task counts only whole, in the preview and in what comes of it', () => {
  const task = { title: 'Add lint', prompt: 'Do it.', cwd: '/work/shop/storefront' };
  const shown = prepared({ id: 'p', preview: { title: 'Add lint', care: 'safe', button: 'Start chat', tasks: [task, { ...task, cwd: '' }, { ...task, prompt: ' ' }] } });
  assert.deepEqual(shown?.preview.tasks, [task]);
  assert.deepEqual(outcome({ text: 'Ready.', tasks: [task, 7] }).tasks, [task]);
  assert.equal('tasks' in outcome({ text: 'Done.' }), false);
});

test('a branch name is built as the program builds it', () => {
  // The examples of the program's own tests: the look-ahead must not promise another name.
  assert.equal(namePiece('Fix the login (ABC-12)!'), 'fix-the-login-ABC-12');
  assert.equal(namePiece('  Gr\u00f6\u00dfere Bilder / v1.2 '), 'groessere-bilder-v1.2');
  assert.equal(namePiece('--force; rm -rf'), 'force-rm-rf');
  assert.equal(namePiece('...'), '');

  assert.deepEqual(branchName('feature/{ticket}-{text}', { ticket: 'SHOP-431', text: 'Retry the payment' }), { name: 'feature/SHOP-431-retry-the-payment', problem: '' });
  assert.match(branchName('feature/{ticket}-{text}', { ticket: 'SHOP-431', text: '' }).problem, /what the branch is for/);
  assert.match(branchName('feature/{ticket}-{text}', { ticket: '', text: 'retry' }).problem, /ticket is still missing/);
  assert.equal(branchName('{user}/{text}', { text: 'retry' }, [], ['user']).name, '{user}/retry');
  assert.match(branchName('feature/{text}', { text: 'retry' }, ['feature/retry']).problem, /exists already/);
  assert.match(branchName('feature/{text}', { text: 'retry' }, ['Feature/Retry']).problem, /exists already/, 'two names that differ in capitals are one on some machines');
  assert.match(branchName('feature/{text}', { text: 'retry' }, ['feature']).problem, /stands in the way/);

  for (const name of ['feature/retry', 'v1.2', 'SHOP-12']) {
    assert.equal(isRefName(name), true, name);
  }
  for (const name of ['', '-force', 'a..b', 'a b', 'a~1', 'a:b', 'x.lock', 'refs/heads/x', 'HEAD', '@', 'a/', '/a', 'a//b', 'a.', 'a@{1}', 'a\\b', 'a\u0007b']) {
    assert.equal(isRefName(name), false, JSON.stringify(name));
  }
});

test('what a version is held by is said calmly, also where nothing can be known', () => {
  assert.equal(useStateWords({ state: 'outdated', newest: '1.6.0' }), 'Outdated, newest is 1.6.0');
  assert.equal(useStateWords({ state: 'unknown', kind: 'image', written: '3.12' }), 'Newer tags are not looked up for images');
  assert.equal(useStateWords({ state: 'unknown', kind: 'component', written: '$BUILD_VERSION' }), 'Decided when the pipeline runs');
  assert.equal(pinWords({ pin: 'none', kind: 'component', written: '$BUILD_VERSION' }), 'comes from a variable');
  assert.equal(since('2031-03-04T09:00:00Z', Date.parse('2031-03-04T09:20:00Z')), '20 min ago');
  assert.equal(since('2031-03-03T09:00:00Z', Date.parse('2031-03-04T09:20:00Z')), 'yesterday');
  assert.equal(since('not a date', 0), '');
  assert.equal(since('2031-03-05T09:00:00Z', Date.parse('2031-03-04T09:20:00Z')), 'just now', 'a clock that is ahead is no reason for a negative time');
});

function chain(length: number, closed: boolean): RepoMap {
  const nodes = Array.from({ length }, (_, index): MapNode => ({ id: `n${index}`, kind: 'repository', label: `group${index % 7}/project-${index}`, certainty: 'read', findings: [] }));
  const edges = Array.from({ length: length - 1 }, (_, index): MapEdge => ({ from: `n${index}`, to: `n${index + 1}`, kind: 'includes', places: [], certainty: 'read' }));
  if (closed) {
    edges.push({ from: `n${length - 1}`, to: 'n0', kind: 'includes', places: [], certainty: 'read' });
  }
  return { scope: 'folder', nodes, edges, truncated: false, findings: [] };
}

test('the map is laid out the same way every time, with the internet beyond the border', async () => {
  const map = repoMap(await new StandIn().call('repo/map', { cwd: CWD, scope: 'repository' }));
  const [one, two] = [layout(map), layout(map)];
  assert.deepEqual(one, two);
  assert.equal(one.nodes.length, map.nodes.length);
  const outside = one.nodes.filter((node) => node.outside);
  assert.ok(outside.length > 0);
  for (const node of one.nodes) {
    assert.equal(node.x >= one.borderX, node.outside, `${node.id} stands on its side of the border`);
  }
  const blocked = one.edges.filter((edge) => edge.blocked);
  assert.ok(blocked.length > 0);
  assert.ok(blocked.some((edge) => outside.some((node) => node.id === edge.to)), 'something blocked lies beyond the border');
  for (const edge of blocked) {
    // What is blocked stops: at the border if it would cross it, and before what it wants otherwise.
    const crosses = outside.some((node) => node.id === edge.to);
    assert.ok(edge.stop !== undefined && (!crosses || Math.abs(edge.stop.x - one.borderX) < 1), 'what is blocked ends at the border');
  }
  // No two boxes on top of each other.
  const seen = new Set<string>();
  for (const node of one.nodes) {
    const spot = `${node.x}:${node.y}`;
    assert.equal(seen.has(spot), false, spot);
    seen.add(spot);
  }
});

/** The connections that run behind a box which is not one of their ends, each named once. */
function behindBoxes(laid: Layout): string[] {
  const columns = new Map<number, Placed[]>();
  for (const node of laid.nodes) {
    columns.set(node.x, [...(columns.get(node.x) ?? []), node]);
  }
  const hits = new Set<string>();
  for (const edge of laid.edges) {
    for (let index = 0; index + 7 < edge.path.length; index += 6) {
      const [x1 = 0, y1 = 0, c1x = 0, c1y = 0, c2x = 0, c2y = 0, x2 = 0, y2 = 0] = edge.path.slice(index, index + 8);
      for (let step = 0; step <= 24; step += 1) {
        const [t, u] = [step / 24, 1 - step / 24];
        const x = u * u * u * x1 + 3 * u * u * t * c1x + 3 * u * t * t * c2x + t * t * t * x2;
        const y = u * u * u * y1 + 3 * u * u * t * c1y + 3 * u * t * t * c2y + t * t * t * y2;
        for (const [left, nodes] of columns) {
          if (x <= left + 1 || x >= left + NODE_WIDTH - 1) {
            continue;
          }
          const under = nodes.find((node) => node.id !== edge.from && node.id !== edge.to && y > node.y + 1 && y < node.y + NODE_HEIGHT - 1);
          if (under !== undefined) {
            hits.add(`${edge.from} to ${edge.to} behind ${under.id}`);
          }
        }
      }
    }
  }
  return [...hits];
}

test('no connection runs behind a box that is not one of its ends', async () => {
  const window = { width: 940, height: 410 };
  for (const scope of ['repository', 'folder']) {
    const map = repoMap(await new StandIn().call('repo/map', { cwd: CWD, scope }));
    assert.deepEqual(behindBoxes(layout(map)), [], scope);
    assert.deepEqual(behindBoxes(layout(map, { window })), [], `${scope} in a window`);
  }
  // What skips a layer is what used to run behind the boxes of that layer.
  const one = layout(repoMap(await new StandIn().call('repo/map', { cwd: CWD, scope: 'repository' })));
  assert.ok(one.edges.some((edge) => edge.path.length > 8), 'something passes a layer through a gap');
  const huge = repoMap(await new StandIn({ huge: 300 }).call('repo/map', { cwd: CWD, scope: 'folder' }));
  const folded = layout(huge, { window });
  assert.deepEqual(behindBoxes(folded), []);
  assert.deepEqual(behindBoxes(layout(huge, { folded: new Map(folded.groups.map((group) => [group.key, false])) })), []);
  // A chain that is squeezed into a few layers bows within them, and a circle goes back: neither hides.
  for (const closed of [false, true]) {
    assert.deepEqual(behindBoxes(layout(chain(240, closed), { folded: new Map([0, 1, 2, 3, 4, 5, 6].map((index) => [`repository:group${index}`, false])) })), [], closed ? 'a circle' : 'a chain');
  }
  // What bows out at the left edge lies inside the picture, so the frame cuts nothing off.
  for (const laid of [folded, layout(chain(240, true), { folded: new Map([0, 1, 2, 3, 4, 5, 6].map((index) => [`repository:group${index}`, false])) })]) {
    const bows = laid.edges.filter((edge) => edge.path[0] === edge.path[6] && edge.path.length === 8);
    assert.ok(bows.length > 0, 'something bows');
    for (const edge of bows) {
      const reach = ((edge.path[0] ?? 0) + 3 * (edge.path[2] ?? 0) + 3 * (edge.path[4] ?? 0) + (edge.path[6] ?? 0)) / 8;
      assert.ok(reach > laid.left && reach < laid.left + laid.width, `${edge.id.replace('\u0000', ' to ')} stays in the picture`);
    }
    assert.ok(laid.left < 0);
  }
  // Every connection is whole: it starts at the one box and ends at the other.
  for (const edge of folded.edges) {
    const [from, to] = [folded.nodes.find((node) => node.id === edge.from), folded.nodes.find((node) => node.id === edge.to)];
    assert.ok(from !== undefined && to !== undefined);
    assert.equal((edge.path.length - 2) % 6, 0);
    assert.equal(edge.path[1], from.y + NODE_HEIGHT / 2);
    assert.equal(edge.path[edge.path.length - 1], to.y + NODE_HEIGHT / 2);
  }
});

test('the layers of a map suit the window it is looked at through', async () => {
  const huge = repoMap(await new StandIn({ huge: 300 }).call('repo/map', { cwd: CWD, scope: 'folder' }));
  const [flat, suited] = [layout(huge), layout(huge, { window: { width: 940, height: 410 } })];
  const fits = (laid: Layout): number => Math.min((940 - 64) / laid.width, (410 - 88) / laid.height);
  assert.ok(fits(suited) > fits(flat), `the whole map is larger in its window: ${fits(suited).toFixed(2)} against ${fits(flat).toFixed(2)}`);
  assert.ok(suited.width < flat.width && suited.height > flat.height, 'it stands narrower and taller');
  assert.equal(suited.nodes.length, flat.nodes.length);
  // A small map that fits as it is keeps its layers, whatever the window.
  const small = repoMap(await new StandIn({ noTerraform: true }).call('repo/map', { cwd: CWD, scope: 'repository' }));
  assert.deepEqual(layout(small, { window: { width: 940, height: 410 } }).nodes.map((node) => node.layer), layout(small).nodes.map((node) => node.layer));
  // The same window gives the same picture.
  assert.deepEqual(layout(huge, { window: { width: 940, height: 410 } }), suited);
});

test('a huge folder folds into groups, stays quick, and a long chain or a circle does not break it', async () => {
  const huge = repoMap(await new StandIn({ huge: 300 }).call('repo/map', { cwd: CWD, scope: 'folder' }));
  assert.ok(huge.nodes.length > 300);
  const started = performance.now();
  const laid = layout(huge);
  const took = performance.now() - started;
  assert.ok(took < 500, `laid out in ${Math.round(took)} ms`);
  assert.ok(laid.nodes.length < 60, `${laid.nodes.length} boxes for ${huge.nodes.length} entries`);
  assert.ok(laid.groups.some((group) => group.folded && group.count > 20));
  assert.ok(laid.width / Math.max(1, laid.height) < 12, 'the picture is not a strip nobody can read');
  // Unfolded, everything is laid out, and only what a window touches is handed on to be drawn.
  const open = layout(huge, { folded: new Map(laid.groups.map((group) => [group.key, false])) });
  assert.equal(open.nodes.length, huge.nodes.length);
  const window = touching(open, { x: open.left, y: open.top, width: 900, height: 500 });
  assert.ok(window.nodes.length > 0 && window.nodes.length < open.nodes.length / 2);

  for (const closed of [false, true]) {
    const long = layout(chain(3000, closed), { folded: new Map([0, 1, 2, 3, 4, 5, 6].map((index) => [`repository:group${index}`, false])) });
    assert.equal(long.nodes.length, 3000);
    assert.ok(new Set(long.nodes.map((node) => node.layer)).size <= 6);
  }
  const depends = reach([
    { from: 'a', to: 'b' },
    { from: 'b', to: 'c' },
    { from: 'c', to: 'a' },
    { from: 'x', to: 'c' },
  ]);
  assert.deepEqual([...depends.dependents('c')].sort(), ['a', 'b', 'x']);
  assert.deepEqual([...depends.users('c')].sort(), ['b', 'x'], 'who uses it itself is told apart from who depends on it through others');
  assert.deepEqual([...depends.uses('x')], ['c']);
});

test('a line of a pipeline file gets one hint, and none where nothing is to do', async () => {
  const uses = versions(await new StandIn().call('repo/versions', { cwd: CWD })).uses;
  const file = uses.find((use) => use.state === 'outdated')?.place.path ?? '';
  const hints = versionHints(uses, file);
  assert.deepEqual(hints.map((hint) => [hint.line, hint.action]), [
    [4, 'Change version'],
    [5, 'Pin it'],
    [6, 'Pin it'],
  ]);
  assert.match(hints[0]?.text ?? '', /1\.4\.0 is behind: 1\.6\.0 is out/);
  assert.deepEqual(versionHints(uses, '/somewhere/else.yml'), []);
  const inVariable: VersionUse = { ...(uses[1] as VersionUse), written: '$DEPLOY_VERSION', pin: 'none', state: 'unknown' };
  assert.deepEqual(versionHints([inVariable], file), [], 'a version from a variable is nothing to change here');
});

test('a plan is read field by field: three questions at most, nothing to do as one way among the others, and a path', async () => {
  const program = new StandIn({ signedIn: false });
  const plan = strategyPlan(await program.call('git/strategy/plan', { cwd: CWD }));
  assert.ok(plan !== undefined);
  assert.ok(plan.questions.length <= 3 && plan.questions.every((question) => question.options.some((option) => option.value === question.suggested)));
  const nothing = plan.options.find((option) => option.id === 'asIs');
  assert.equal(nothing?.strategy, null);
  assert.ok((nothing?.why ?? '') !== '' && (nothing?.costs.length ?? 0) > 0, 'changing nothing has its reasons and its cost like every other way');
  assert.ok(plan.options.some((option) => option.id === plan.choice));
  assert.ok(plan.now.some((fact) => (fact.evidence ?? []).length > 0), 'what holds today comes with how it is known');
  assert.ok(plan.steps.every((step) => step.affects !== '' && step.undo !== ''), 'every step says who notices and the way back');
  assert.ok(plan.unseen.length > 0);
  assert.equal(planProgress(plan), '2 of 6 steps are done.');
  assert.equal(nextStep(plan)?.id, 'save', 'the next step is the first that waits for nothing');
  // Said to be done by hand, where the program cannot see it.
  const marked = strategyPlan(await program.call('git/strategy/plan', { cwd: CWD, done: ['protect:tags', 'no-such-step'] }));
  assert.deepEqual(marked?.done, ['protect:tags']);
  assert.equal(marked?.steps.find((step) => step.id === 'protect:tags')?.state, 'done');
  // Changing nothing is a whole plan: no step, and words that say so without a number to work off.
  const asIs = strategyPlan(await program.call('git/strategy/plan', { cwd: CWD, choice: 'asIs' }));
  assert.deepEqual(asIs?.steps, []);
  assert.equal(asIs === undefined ? '' : planProgress(asIs), 'Nothing to do on this way.');
  assert.equal(asIs === undefined ? '' : nextStep(asIs), undefined);
  // Answers are sent back only as the plan knows them.
  assert.deepEqual(planAnswers(plan, { role: 'application', tryOut: 'seven', review: 'own', other: 'x' }), { role: 'application', review: 'own' });

  // What is not a plan is none, and what is odd in one is left out or read carefully.
  for (const odd of [undefined, null, 7, 'plan', [], {}, { options: [], choice: 'asIs' }, { options: [{ id: 'asIs', name: 'Change nothing' }], choice: 'trunk' }, { options: [{ id: 'made-up', name: 'x' }], choice: 'made-up' }]) {
    assert.equal(strategyPlan(odd), undefined, JSON.stringify(odd));
  }
  const question = (id: string) => ({ id, text: 'A question?', why: '', options: [{ value: 'a', label: 'A', means: '' }], suggested: 'a' });
  const read = strategyPlan({
    options: [{ id: 'asIs', name: 'Change nothing', strategy: { kind: 'trunk' }, costs: 'none' }, { id: 'trunk', name: 'Main only', strategy: { kind: 'trunk', stages: ['main'] } }],
    choice: 'trunk',
    questions: [question('role'), question('tryOut'), question('review'), question('oldVersions'), { ...question('role'), suggested: 'never offered' }, question('made-up')],
    now: [{ id: 'a', text: 'A fact.', certainty: 'certain', evidence: 'none' }, { text: 'no id' }],
    steps: [
      { id: 's1', text: 'By hand', state: 'finished', url: 'javascript:alert(1)', action: { kind: 'git.push' }, in: '', ask: 'yes', after: 'never' },
      { id: 's2', text: 'With a look', state: 'todo', url: 'https://gitlab.example.com/shop/-/settings/repository', action: { kind: 'git.saveStrategy', label: 'Save', strategy: null }, in: '/work/shop/other', ask: true, after: ['s1', 7] },
      { id: 's3', text: 'Unknown action', action: { kind: 'git.deleteEverything', label: 'Go' } },
      { text: 'no id' },
    ],
    done: ['s2', 'elsewhere'],
    unseen: 'nothing',
    since: [1, 'dev moved.'],
  });
  assert.ok(read !== undefined);
  assert.equal(read.options[0]?.strategy, null, 'changing nothing never carries a strategy');
  assert.deepEqual(read.questions.map((entry) => entry.id), ['role', 'tryOut', 'review']);
  assert.deepEqual(read.now, [{ id: 'a', text: 'A fact.', certainty: 'guessed' }]);
  assert.deepEqual(read.steps.map((step) => [step.id, step.state, step.url, step.action?.kind, step.in, step.ask, step.after]), [
    ['s1', 'todo', undefined, undefined, undefined, false, undefined],
    ['s2', 'todo', 'https://gitlab.example.com/shop/-/settings/repository', 'git.saveStrategy', '/work/shop/other', true, ['s1']],
    ['s3', 'todo', undefined, undefined, undefined, false, undefined],
  ]);
  assert.deepEqual([read.done, read.unseen, read.since], [['s2'], [], ['dev moved.']]);
});

test('what was called off or is busy is told apart from what failed, and a gentler way is read whole or not at all', () => {
  assert.equal(failureOf({ code: -32800, message: 'cancelled' }).reason, 'cancelled');
  assert.equal(failureOf({ code: -32000, message: 'Busy.', data: { reason: 'busy' } }).reason, 'busy');
  assert.deepEqual(fromWorkbench({ type: 'cancel', id: 3, extra: true }), { type: 'cancel', id: 3 });
  assert.deepEqual(fromWorkbench({ type: 'preview', id: 4, request: { kind: 'git.push' }, in: '/work/shop/other' }), { type: 'preview', id: 4, request: { kind: 'git.push' }, in: '/work/shop/other' });
  assert.deepEqual(fromWorkbench({ type: 'preview', id: 4, request: { kind: 'git.push' }, in: 7 }), { type: 'preview', id: 4, request: { kind: 'git.push' } });
  assert.ok(READ_METHODS.includes('git/strategy/plan'));
  const shown = (alternative: unknown) => prepared({ id: 'p', preview: { title: 'Replace', care: 'danger', steps: [], warnings: [], blocked: null, undo: null, button: 'Replace', confirm: '2.8.0', alternative } })?.preview.alternative;
  assert.deepEqual(shown({ kind: 'git.newTag', name: '2.8.1', label: 'Publish 2.8.1 Instead' }), { kind: 'git.newTag', name: '2.8.1', label: 'Publish 2.8.1 Instead' });
  for (const odd of [undefined, null, 'git.newTag', { kind: 'git.newTag', name: '2.8.1' }, { kind: 'git.newTag', label: ' ' }, { kind: 'rm -rf', label: 'Go' }, { label: 'Go' }]) {
    assert.equal(shown(odd), undefined, JSON.stringify(odd));
  }
});

const AT = { path: '/work/shop/infra/main.tf', line: 3 };

test('the Terraform of a repository reads field by field, and a sensitive default never gets through', () => {
  const variable = { name: 'admin', required: false, place: AT, default: 'hunter2' };
  const stack = {
    id: 'stack:a//envs/prod', role: 'stack', roleCertainty: 'read', name: 'prod', folder: 'envs/prod', place: AT,
    environments: [{ name: 'prod', by: 'folder', certainty: 'read' }], backend: { kind: 'azurerm', state: 'prod.tfstate', place: AT },
    calls: [{ name: 'network', source: '../../modules/network', from: 'local', place: AT }, { source: 'no name' }],
    groups: [{ id: 'g', kind: 'resourceGroup', name: 'shop', certainty: 'read', count: 1, types: [{ type: 'azurerm_mssql_database', name: 'SQL database', holdsData: true, resources: [{ address: 'azurerm_mssql_database.main', uses: [], place: AT }] }] }],
    variables: [variable, { ...variable, sensitive: true }, { ...variable, name: 'region', sensitive: false, default: '"westeurope"' }],
  };
  const read = terraform({ modules: [stack, { id: 'x' }, 7], findings: [], unread: [{ what: 'Terragrunt', place: AT }] });
  assert.equal(read.modules.length, 1);
  assert.deepEqual(read.modules[0]?.variables.map((one) => one.default), [undefined, undefined, '"westeurope"']);
  assert.equal(read.modules[0]?.calls.length, 1);
  assert.equal(read.modules[0]?.groups[0]?.types[0]?.resources[0]?.address, 'azurerm_mssql_database.main');
  assert.equal(read.unread.length, 1);
  for (const wrong of [undefined, 7, [], { modules: {} }]) {
    assert.deepEqual(terraform(wrong), { modules: [], findings: [], unread: [], truncated: false });
    assert.deepEqual(planAnswer(wrong), { plans: [], notes: [] });
  }
});

test('a plan that was not read whole never looks harmless', () => {
  const change = { address: 'azurerm_mssql_database.main', action: 'obliterate', type: 'azurerm_mssql_database', group: {}, attributes: [{ name: 'collation', forcesReplacement: true }] };
  const plan = { id: '5#1', job: { id: 5, name: 'plan:prod', state: 'success' }, source: 'json', counts: { delete: 1 }, changes: [change, { no: 'address' }], complete: true };
  const [read] = planAnswer({ pipeline: 9, plans: [plan] }).plans;
  assert.equal(read?.changes[0]?.action, 'delete');
  assert.equal(read?.complete, false, 'one change could not be read');
  assert.deepEqual(read?.counts, { create: 0, update: 0, replace: 0, delete: 1, forget: 0, none: 0 });
});
