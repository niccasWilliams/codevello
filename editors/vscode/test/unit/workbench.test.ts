import assert from 'node:assert/strict';
import { test } from 'node:test';
import { layout, reach, touching } from '../../src/shared/mapLayout';
import { versionHints } from '../../src/shared/versionHints';
import type { MapEdge, MapNode, RepoMap, VersionUse } from '../../src/shared/workbench';
import { failureOf, fromWorkbench, isPart, READ_METHODS } from '../../src/shared/workbenchMessages';
import { gitlabStatus, gitStatus, jobLog, overview, pipelineDetail, pipelineRuns, prepared, protectedRefs, repoMap, versions } from '../../src/shared/workbenchRead';
import { branchName, isRefName, namePiece, pinWords, since, useStateWords } from '../../src/shared/workbenchWords';
import { StandIn } from '../standin/workbench';

const CWD = '/work/shop/checkout-service';

test('the workbench page may read what it shows and can name nothing that changes anything', () => {
  assert.deepEqual(fromWorkbench({ type: 'ready', extra: 1 }), { type: 'ready' });
  assert.deepEqual(fromWorkbench({ type: 'read', id: 1, method: 'repo/map', params: { scope: 'folder' } }), { type: 'read', id: 1, method: 'repo/map', params: { scope: 'folder' } });
  assert.deepEqual(fromWorkbench({ type: 'run', id: 2, preview: 'p1', typed: '2.8.0', confirm: true }), { type: 'run', id: 2, preview: 'p1', typed: '2.8.0' });
  assert.deepEqual(fromWorkbench({ type: 'tokenPage', scope: 'read_api' }), { type: 'tokenPage', scope: 'read_api' });
  assert.deepEqual(fromWorkbench({ type: 'part', part: 'versions' }), { type: 'part', part: 'versions' });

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
  assert.equal(uses.uses.length, 6);
  const status = gitStatus(await program.call('git/status', { cwd: CWD }));
  assert.equal(status.branch, 'feature/SHOP-412-retry-payments');
  assert.deepEqual(status.stages.map((stage) => stage.branch), ['dev', 'test', 'main']);
  const server = gitlabStatus(await program.call('gitlab/status', { cwd: CWD }));
  assert.equal(server.signedIn, true);
  assert.ok(server.features.some((feature) => feature.id === 'createMergeRequest' && feature.available));
  const runs = pipelineRuns(await program.call('gitlab/pipelines', { cwd: CWD, limit: 20 }));
  assert.equal(runs[0]?.id, 8124);
  const detail = pipelineDetail(await program.call('gitlab/pipeline', { cwd: CWD, id: 8124 }));
  assert.deepEqual(detail?.stages.map((stage) => stage.name), ['build', 'test', 'package', 'deploy']);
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
  for (const edge of blocked) {
    assert.ok(edge.stop !== undefined && Math.abs(edge.stop.x - one.borderX) < 1, 'what is blocked ends at the border');
  }
  // No two boxes on top of each other.
  const seen = new Set<string>();
  for (const node of one.nodes) {
    const spot = `${node.x}:${node.y}`;
    assert.equal(seen.has(spot), false, spot);
    seen.add(spot);
  }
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
