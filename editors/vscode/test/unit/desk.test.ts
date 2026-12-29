import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { Outcome, Prepared } from '../../src/shared/workbench';
import { fromWorkbench, type Failure, type ToWorkbench } from '../../src/shared/workbenchMessages';
import { Desk, logQuestion, type Ports, tokenPage } from '../../src/workbench/desk';
import { readStrip } from '../../src/workbench/strip';
import { HOST, StandIn, type StandInOptions } from '../standin/workbench';

const CWD = '/work/shop/checkout-service';

/** A desk over the stand-in, with everything the editor would do written down instead. */
function desk(options: StandInOptions = {}, more: Partial<Ports> = {}) {
  const program = new StandIn(options);
  const posted: ToWorkbench[] = [];
  const did: string[] = [];
  let id = 0;
  const made = new Desk(program, {
    post: (message) => void posted.push(message),
    cwd: () => CWD,
    open: (path, line) => void did.push(`open ${path}:${String(line)}`),
    openUrl: (url) => void did.push(`url ${url}`),
    compose: (request) => void did.push(`compose ${request}`),
    confirm: () => Promise.resolve(true),
    command: (name) => void did.push(`command ${name}`),
    log: (line) => void did.push(`log ${line}`),
    changed: () => void did.push('changed'),
    roots: () => [],
    saved: () => Promise.resolve(true),
    ...more,
  });
  /** Sends what a page would send, checked as the host checks it, and gives the answer. */
  const ask = async (message: Record<string, unknown>): Promise<{ result?: unknown; failure?: Failure }> => {
    id += 1;
    const checked = fromWorkbench({ ...message, id });
    assert.ok(checked !== undefined, `the host takes ${JSON.stringify(message)}`);
    await made.receive(checked);
    const answer = posted.filter((entry) => entry.type === 'answer' && entry.id === id).pop();
    return answer?.type === 'answer' ? answer : {};
  };
  const preview = async (request: Record<string, unknown>): Promise<Prepared> => (await ask({ type: 'preview', request })).result as Prepared;
  return { program, desk: made, did, ask, preview };
}

test('where else repositories lie is said by the user\u2019s own settings and never by the page', async () => {
  const { program, ask } = desk({}, { roots: () => ['/work', '/srv/repos'] });
  await ask({ type: 'read', method: 'repo/map', params: { scope: 'folder', roots: ['/'], cwd: '/etc' } });
  await ask({ type: 'read', method: 'git/status', params: { roots: ['/'] } });
  await ask({ type: 'preview', request: { kind: 'repo.changeVersion', use: 'component:build', to: '1.6.0', roots: ['/'] } });
  await ask({ type: 'preview', request: { kind: 'git.push', roots: ['/'] } });
  assert.deepEqual(
    program.calls.map((call) => [call.method, call.params['roots'], call.params['cwd']]),
    [
      ['repo/map', ['/work', '/srv/repos'], CWD],
      ['git/status', undefined, CWD],
      ['actions/preview', ['/work', '/srv/repos'], CWD],
      ['actions/preview', undefined, CWD],
    ],
  );
});

test('a change is made only as it was shown: once, and never from what the page says about it', async () => {
  const { program, desk: made, did, ask, preview } = desk();
  const shown = await preview({ kind: 'git.updateBranch' });
  assert.equal(shown.preview.care, 'safe');
  assert.equal(made.kept, 1);
  const done = await ask({ type: 'run', preview: shown.id });
  assert.match((done.result as Outcome).text, /refs\/codevello\/backup\//, 'where the work was kept is passed on whole');
  assert.deepEqual(did, ['changed']);
  assert.equal(made.kept, 0);
  // A second press does nothing a second time.
  assert.equal((await ask({ type: 'run', preview: shown.id })).failure?.reason, 'expired');
  assert.equal((await ask({ type: 'run', preview: 'never-shown' })).failure?.reason, 'expired');
  assert.equal(program.calls.filter((call) => call.method === 'actions/run').length, 1);
});

test('what is blocked is not asked for, and what replaces something waits for the name typed exactly', async () => {
  const { program, ask, preview } = desk({ branch: 'test' });
  const push = await preview({ kind: 'git.push' });
  assert.match(push.preview.blocked ?? '', /protected/);
  const refused = await ask({ type: 'run', preview: push.id });
  assert.equal(refused.failure?.reason, 'blocked');
  assert.match(refused.failure?.message ?? '', /merge request/, 'the way out is passed on');

  const replace = await preview({ kind: 'gitlab.replaceVersion', tag: '2.8.0', commit: 'a41c9e7' });
  assert.equal(replace.preview.care, 'danger');
  assert.equal(replace.preview.confirm, '2.8.0');
  for (const typed of [undefined, '', '2.8', '2.8.0 ', 'yes']) {
    assert.equal((await ask({ type: 'run', preview: replace.id, ...(typed === undefined ? {} : { typed }) })).failure?.reason, 'unconfirmed', JSON.stringify(typed));
  }
  assert.equal(program.calls.filter((call) => call.method === 'actions/run').length, 0, 'nothing reached the program so far');
  const done = await ask({ type: 'run', preview: replace.id, typed: '2.8.0' });
  assert.ok(done.failure === undefined, done.failure?.message);
  assert.deepEqual(program.calls.filter((call) => call.method === 'actions/run').map((call) => call.params['confirm']), ['2.8.0']);
});

test('a replacement that stops halfway says what is done, what is left and how to go on', async () => {
  const { did, ask, preview } = desk({ halfway: true });
  const replace = await preview({ kind: 'gitlab.replaceVersion', tag: '2.8.0', commit: 'a41c9e7' });
  const stopped = await ask({ type: 'run', preview: replace.id, typed: '2.8.0' });
  assert.equal(stopped.failure?.reason, 'incomplete');
  assert.ok((stopped.failure?.done ?? []).length > 0);
  assert.ok((stopped.failure?.left ?? []).length > 0);
  assert.equal(stopped.failure?.resume?.kind, 'gitlab.replaceVersion');
  assert.deepEqual(did, ['changed'], 'others look again also after a change that failed: some of it happened');
  // Going on is a change like any other: shown first, with the name typed again.
  const rest = await preview(stopped.failure?.resume ?? {});
  assert.equal(rest.preview.care, 'danger');
  assert.equal((await ask({ type: 'run', preview: rest.id })).failure?.reason, 'unconfirmed');
  assert.ok((await ask({ type: 'run', preview: rest.id, typed: rest.preview.confirm ?? '' })).failure === undefined);
});

test('a file with unsaved changes is saved before the program writes it, or nothing happens', async () => {
  const asked: string[][] = [];
  let agree = false;
  const { program, desk: made, ask, preview } = desk({}, { saved: (paths) => (asked.push([...paths]), Promise.resolve(agree)) });
  await ask({ type: 'read', method: 'repo/versions', params: {} });
  const change = await preview({ kind: 'repo.changeVersion', use: 'component:build', to: '1.6.0' });
  const declined = await ask({ type: 'run', preview: change.id });
  assert.equal(declined.failure?.reason, 'unconfirmed');
  assert.equal(made.kept, 1, 'the change is still there to be made');
  assert.equal(program.calls.filter((call) => call.method === 'actions/run').length, 0);
  assert.ok(asked[0]?.some((path) => path.endsWith('.gitlab-ci.yml')), 'the file the change is in is among those asked about');
  agree = true;
  assert.ok((await ask({ type: 'run', preview: change.id })).failure === undefined);
  // A change that writes no file of the working copy does not ask.
  const before = asked.length;
  const update = await preview({ kind: 'git.updateBranch' });
  await ask({ type: 'run', preview: update.id });
  assert.equal(asked.length, before);
});

test('a token goes only to the server the program named, is trimmed, and never comes back', async () => {
  const { program, did, ask } = desk({ signedIn: false });
  const early = await ask({ type: 'signIn', host: HOST, token: 'glpat-invented' });
  assert.match(early.failure?.message ?? '', /not the server of this repository/, 'before the program named a server, none is believed');
  await ask({ type: 'read', method: 'gitlab/status', params: {} });
  assert.match((await ask({ type: 'signIn', host: 'gitlab.example.org', token: 'glpat-invented' })).failure?.message ?? '', /not the server/);
  const signed = await ask({ type: 'signIn', host: HOST, token: '  glpat-invented\n' });
  assert.equal((signed.result as { signedIn?: boolean }).signedIn, true);
  assert.equal(JSON.stringify(signed).includes('glpat-'), false);
  assert.equal(did.join('\n').includes('glpat-'), false);
  assert.equal(program.calls.filter((call) => call.method === 'gitlab/signIn').length, 1);

  // Signing out is asked about by the editor, not by the page.
  const { program: other, ask: askOther } = desk({}, { confirm: () => Promise.resolve(false) });
  await askOther({ type: 'read', method: 'gitlab/status', params: {} });
  assert.deepEqual((await askOther({ type: 'signOut', host: HOST })).result, { declined: true });
  assert.equal(other.calls.some((call) => call.method === 'gitlab/signOut'), false);
});

test('only places and addresses the program named are opened', async () => {
  const { did, desk: made, ask } = desk();
  await ask({ type: 'read', method: 'gitlab/status', params: {} });
  await ask({ type: 'read', method: 'repo/versions', params: {} });
  const runs = (await ask({ type: 'read', method: 'gitlab/pipelines', params: { limit: 20 } })).result as { url: string }[];
  const send = async (message: Record<string, unknown>): Promise<void> => {
    const checked = fromWorkbench(message);
    assert.ok(checked !== undefined);
    await made.receive(checked);
  };
  await send({ type: 'open', path: '/etc/passwd' });
  await send({ type: 'openUrl', url: 'https://example.org/elsewhere' });
  await send({ type: 'openUrl', url: 'file:///etc/passwd' });
  await send({ type: 'open', path: `${CWD}/.gitlab-ci.yml`, line: 4 });
  await send({ type: 'openUrl', url: runs[0]?.url ?? '' });
  await send({ type: 'tokenPage', scope: 'api' });
  assert.deepEqual(did.filter((line) => !line.startsWith('log ')), [`open ${CWD}/.gitlab-ci.yml:4`, `url https://${HOST}/shop/checkout-service/-/pipelines/8124`, `url https://${HOST}/-/user_settings/personal_access_tokens?name=Codevello&scopes=api`]);
  assert.equal(did.filter((line) => line.startsWith('log ')).length, 3);

  assert.equal(tokenPage(`https://${HOST}/-/user_settings/personal_access_tokens?name=Codevello&scopes=read_api`, HOST, 'api'), `https://${HOST}/-/user_settings/personal_access_tokens?name=Codevello&scopes=api`);
  assert.equal(tokenPage('https://elsewhere.example.org/tokens', HOST, 'api'), undefined, 'a page on another server is not opened');
  assert.equal(tokenPage('javascript:alert(1)', HOST, 'api'), undefined);
  assert.equal(tokenPage(undefined, HOST, 'api'), undefined);
  assert.match(logQuestion('unit', 'not ok 14'), /unit[^]*not ok 14/);
});

test('a program that knows no repositories yet is answered for calmly', async () => {
  const { ask } = desk({ missing: ['repo', 'git', 'gitlab', 'actions'] });
  assert.equal((await ask({ type: 'read', method: 'repo/overview', params: {} })).failure?.reason, 'unsupported');
  assert.equal((await ask({ type: 'preview', request: { kind: 'git.push' } })).failure?.reason, 'unsupported');
  const none = desk({}, { cwd: () => undefined });
  assert.equal((await none.ask({ type: 'read', method: 'repo/overview', params: {} })).failure?.reason, 'stopped');
  assert.equal(none.program.calls.length, 0);
});

test('the strip says in a few facts where the branch stands, and what there is to say when it cannot', async () => {
  const usual = await readStrip(new StandIn(), CWD, 'checkout-service');
  assert.equal(usual.strip.branch, 'feature/SHOP-412-retry-payments');
  assert.deepEqual(usual.strip.base, { name: 'dev', ahead: 5, behind: 2 });
  assert.deepEqual(usual.strip.stages.map((stage) => stage.branch), ['dev', 'test', 'main']);
  assert.equal(usual.strip.version, '2.8.0');
  assert.equal(usual.strip.problems, 2);
  assert.deepEqual(usual.strip.pipeline, { state: 'running', ref: 'feature/SHOP-412-retry-payments' });
  assert.equal(usual.live, true);
  assert.equal(usual.strip.next?.label, 'Update from dev');
  assert.equal(usual.next?.action?.kind, 'git.updateBranch');

  assert.deepEqual((await readStrip(new StandIn({ signedIn: false }), CWD, 'x')).strip.pipeline, { state: 'signedOut' });
  assert.deepEqual((await readStrip(new StandIn({ offline: true }), CWD, 'x')).strip.pipeline, { state: 'offline' });
  assert.equal((await readStrip(new StandIn({ signedIn: false }), CWD, 'x')).live, false);
  assert.equal((await readStrip(new StandIn({ noGit: true }), CWD, 'x')).strip.empty?.reason, 'no_repository');
  assert.equal((await readStrip(new StandIn({ missing: ['repo', 'git', 'gitlab'] }), CWD, 'x')).strip.empty?.reason, 'unsupported');
  // An older program that knows branches but no server still gets its strip.
  const partly = await readStrip(new StandIn({ missing: ['gitlab'] }), CWD, 'x');
  assert.equal(partly.strip.empty, undefined);
  assert.equal(partly.strip.pipeline, undefined);
});
