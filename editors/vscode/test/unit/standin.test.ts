import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { Outcome, Prepared, Terraform } from '../../src/shared/workbench';
import { distance, gitStatus, moduleAnswer, outcome, overview, pipelineDetail, planAnswer, prepared, repoMap, templateAnswer, terraform, versions, writtenPipeline } from '../../src/shared/workbenchRead';
import { INSTALLABLE, TEMPLATE_REPOSITORY } from '../standin/template';
import {
  ALERTS_MODULE,
  DOWNSTREAM_PIPELINE,
  HOME_STACK,
  INFRASTRUCTURE_STACKS,
  LANDING_ZONE_STACK,
  PLAN_COMMITS,
  PLAN_JOBS,
  PLAN_MERGE_REQUEST,
  PLAN_PIPELINES,
  QUEUE_MODULE,
  SHARED_MODULES,
  TERRAFORM_REPOSITORIES,
  TERRAFORM_USES,
  writtenAddress,
} from '../standin/terraform';
import { Refusal, StandIn, type StandInOptions } from '../standin/workbench';

const PARENT = '/work/shop';
const CWD = `${PARENT}/checkout-service`;

/** Every answer asked for, so that all of them can be searched for what must never be in one. */
const seen: unknown[] = [];

async function ask(program: StandIn, method: string, params: Record<string, unknown> = {}, cwd = CWD): Promise<unknown> {
  const answer = await program.call(method, { cwd, ...params });
  seen.push(answer);
  return answer;
}

/**
 * What a reader made of an answer has to be the answer: an entry a reader drops is one the
 * page never shows, and nobody would notice.
 */
function whole<T>(read: T, raw: unknown): T {
  assert.deepEqual(JSON.parse(JSON.stringify(read)), raw);
  return read;
}

async function preview(program: StandIn, request: Record<string, unknown>, cwd = CWD): Promise<Prepared> {
  const shown = whole(prepared(await ask(program, 'actions/preview', request, cwd)), seen.at(-1));
  assert.ok(shown !== undefined);
  return shown;
}

async function run(program: StandIn, request: Record<string, unknown>, cwd = CWD): Promise<Outcome> {
  const shown = await preview(program, request, cwd);
  return whole(outcome(await ask(program, 'actions/run', { id: shown.id }, cwd)), seen.at(-1));
}

async function reason(asked: Promise<unknown>): Promise<unknown> {
  try {
    await asked;
  } catch (error) {
    return error instanceof Refusal ? error.data['reason'] : error;
  }
  return 'answered';
}

const resources = (answer: Terraform): number => answer.modules.reduce((sum, module) => sum + module.counts.resources, 0);
const inModule = (module: Terraform['modules'][number]): string[] => module.groups.flatMap((group) => group.types.flatMap((type) => type.resources.map((resource) => resource.address)));
const addresses = (answer: Terraform): string[] => answer.modules.flatMap(inModule);

test('the Terraform of every invented repository reads whole', async () => {
  const program = new StandIn();
  const home = whole(terraform(await ask(program, 'repo/terraform')), seen.at(-1));
  assert.deepEqual(home.modules.map((module) => [module.id, module.role]), [[HOME_STACK, 'stack'], [QUEUE_MODULE, 'module'], [`${QUEUE_MODULE}/examples/basic`, 'example']]);
  const [stack] = home.modules;
  assert.equal(stack?.counts.resources, 45);
  assert.equal(stack.groups.reduce((sum, group) => sum + group.count, 0), 45, 'every resource is in one group');
  assert.ok(stack.groups.length >= 5 && stack.groups.length <= 6);
  assert.deepEqual(stack.calls.map((call) => call.from), ['local', 'git', 'registry']);
  assert.deepEqual(stack.calls.map((call) => call.module), [QUEUE_MODULE, SHARED_MODULES.postgres, ALERTS_MODULE]);
  assert.deepEqual(stack.reads.map((read) => [read.stack, read.certainty]), [[INFRASTRUCTURE_STACKS.network, 'read'], [LANDING_ZONE_STACK, 'guessed']]);
  assert.ok(stack.environments.some((environment) => environment.certainty === 'guessed'));
  // A default is never told for what is a secret or sounds like one.
  const secrets = stack.variables.filter((variable) => variable.sensitive || /password|key|token|secret/.test(variable.name));
  assert.ok(secrets.length >= 2);
  assert.deepEqual(secrets.filter((variable) => variable.default !== undefined), []);
  assert.ok(stack.outputs.some((output) => output.sensitive));
  assert.deepEqual([home.findings.map((finding) => finding.id), home.unread.map((file) => file.what)], [['secret-in-default'], ['Terragrunt']]);

  const infrastructure = whole(terraform(await ask(program, 'repo/terraform', {}, `${PARENT}/infrastructure`)), seen.at(-1));
  assert.deepEqual(infrastructure.modules.filter((module) => module.role === 'stack').map((module) => module.id).sort(), Object.values(INFRASTRUCTURE_STACKS).sort());
  assert.ok(resources(infrastructure) >= 110 && resources(infrastructure) <= 150, `${resources(infrastructure)} resources`);
  assert.ok(infrastructure.modules.some((module) => module.usesWorkspaces));
  assert.ok(infrastructure.modules.some((module) => module.incomplete));
  assert.ok(infrastructure.modules.some((module) => module.roleCertainty === 'guessed'));
  assert.deepEqual(infrastructure.findings.map((finding) => finding.id), ['no-lock-file']);

  const shared = whole(terraform(await ask(program, 'repo/terraform', {}, `${PARENT}/terraform-modules`)), seen.at(-1));
  assert.deepEqual(shared.modules.filter((module) => module.role === 'module').map((module) => module.id).sort(), Object.values(SHARED_MODULES).sort());
  assert.deepEqual(terraform(await ask(program, 'repo/terraform', {}, `${PARENT}/storefront`)).modules, []);

  // On Windows a path is written with its own separator throughout.
  const windows = terraform(await ask(program, 'repo/terraform', {}, 'C:\\work\\shop\\checkout-service'));
  assert.equal(windows.modules[0]?.place.path, 'C:\\work\\shop\\checkout-service\\infra\\main.tf');
  assert.ok(windows.modules.every((module) => !module.place.path.includes('/')));
});

test('a repository with many resources has about as many as were asked for', async () => {
  for (const [asked, least, most] of [[500, 450, 550], [2000, 1800, 2200]] as const) {
    const answer = terraform(await new StandIn({ resources: asked }).call('repo/terraform', { cwd: `${PARENT}/infrastructure` }));
    assert.ok(resources(answer) >= least && resources(answer) <= most, `${resources(answer)} resources for ${asked}`);
    for (const module of answer.modules) {
      assert.equal(new Set(inModule(module)).size, module.counts.resources, `${module.name} has no address twice`);
    }
    assert.equal(answer.truncated, false);
  }
  // The same question has the same answer: nothing in here is drawn by chance.
  const twice = [await new StandIn({ resources: 500 }).call('repo/terraform', { cwd: `${PARENT}/infrastructure` }), await new StandIn({ resources: 500 }).call('repo/terraform', { cwd: `${PARENT}/infrastructure` })];
  assert.deepEqual(twice[0], twice[1]);
});

test('the maps have the stacks and modules, and every edge has both of its ends', async () => {
  const program = new StandIn();
  const own = whole(repoMap(await ask(program, 'repo/map', { scope: 'repository' })), seen.at(-1));
  const ids = (kind: string, map = own): string[] => map.nodes.filter((node) => node.kind === kind).map((node) => node.id);
  assert.deepEqual(ids('stack').sort(), [HOME_STACK, INFRASTRUCTURE_STACKS.network, LANDING_ZONE_STACK].sort());
  assert.deepEqual(ids('module').sort(), [QUEUE_MODULE, SHARED_MODULES.postgres, ALERTS_MODULE].sort());
  assert.deepEqual(own.edges.filter((edge) => edge.from === HOME_STACK).map((edge) => [edge.kind, edge.to]), [['module', QUEUE_MODULE], ['module', SHARED_MODULES.postgres], ['module', ALERTS_MODULE], ['state', INFRASTRUCTURE_STACKS.network], ['state', LANDING_ZONE_STACK]]);
  assert.ok(own.edges.some((edge) => edge.kind === 'stack' && edge.from === 'repo:checkout' && edge.to === HOME_STACK));
  assert.ok(own.edges.some((edge) => edge.kind === 'module' && edge.pin === 'moving'), 'a module without a version moves');

  const folder = whole(repoMap(await ask(program, 'repo/map', { scope: 'folder' })), seen.at(-1));
  for (const id of [HOME_STACK, ...Object.values(INFRASTRUCTURE_STACKS), ...Object.values(SHARED_MODULES), ...Object.values(TERRAFORM_REPOSITORIES), ...Object.values(INSTALLABLE), TEMPLATE_REPOSITORY]) {
    assert.ok(folder.nodes.some((node) => node.id === id), `${id} is on the folder map`);
  }
  assert.equal(new Set(folder.nodes.map((node) => node.id)).size, folder.nodes.length);
  assert.ok(folder.edges.some((edge) => edge.kind === 'state' && edge.from !== HOME_STACK), 'stacks read the state of each other');
  // The id of a stack on the map is the one `repo/terraform` gives it.
  const stacks = terraform(await program.call('repo/terraform', { cwd: `${PARENT}/infrastructure` })).modules.filter((module) => module.role === 'stack');
  assert.deepEqual(ids('stack', folder).filter((id) => id.includes('/shop/infrastructure//')).sort(), stacks.map((module) => module.id).sort());
});

test('modules and providers are uses of a version like any other, and can be changed', async () => {
  const program = new StandIn();
  const before = whole(versions(await ask(program, 'repo/versions')), seen.at(-1));
  assert.equal(before.uses.length, 11);
  const terraformUses = before.uses.filter((use) => use.kind === 'module' || use.kind === 'provider');
  assert.deepEqual(terraformUses.map((use) => use.id), Object.values(TERRAFORM_USES));
  assert.deepEqual([...new Set(terraformUses.map((use) => use.state))].sort(), ['current', 'missing', 'moving', 'outdated']);
  assert.equal(before.uses[0]?.id, 'component:build', 'what was there stays where it was');
  assert.equal(overview(await ask(program, 'repo/overview')).counts.outdated, 3);

  const module = await preview(program, { kind: 'repo.changeVersion', use: TERRAFORM_USES.postgres, to: 'v2.5.0' });
  assert.match(module.preview.steps[0]?.text ?? '', /`v2\.5\.0` in place of `v2\.3\.0` in `infra\/modules\.tf`, line \d+/);
  assert.match((await run(program, { kind: 'repo.changeVersion', use: TERRAFORM_USES.postgres, to: 'v2.5.0' })).text, /v2\.5\.0/);
  const provider = await preview(program, { kind: 'repo.changeVersion', use: TERRAFORM_USES.azurerm, to: '4.12.0' });
  assert.match(provider.preview.steps[0]?.text ?? '', /`~> 4\.12` in place of `~> 3\.90` in `infra\/versions\.tf`/);
  assert.match(provider.preview.warnings.join(' '), /lock file still holds `3\.117\.0`/);
  await run(program, { kind: 'repo.changeVersion', use: TERRAFORM_USES.azurerm, to: '4.12.0' });
  await run(program, { kind: 'repo.changeVersion', use: TERRAFORM_USES.alerts, to: '1.4.2' });

  const after = versions(await ask(program, 'repo/versions'));
  const state = (id: string): unknown => after.uses.find((use) => use.id === id)?.state;
  assert.deepEqual([state(TERRAFORM_USES.postgres), state(TERRAFORM_USES.alerts)], ['current', 'current']);
  // The lock file holds a version the new range does not admit: `init` stops until it is renewed.
  assert.equal(state(TERRAFORM_USES.azurerm), 'missing');
  const stack = terraform(await ask(program, 'repo/terraform')).modules[0];
  assert.equal(stack?.calls.find((call) => call.name === 'postgres')?.version, 'v2.5.0');
  assert.equal(stack.providers.find((one) => one.name === 'azurerm')?.written, '~> 4.12');
  assert.equal(repoMap(await ask(program, 'repo/map', { scope: 'repository' })).edges.find((edge) => edge.to === SHARED_MODULES.postgres && edge.kind === 'module')?.label, '?ref=v2.5.0');
});

test('the plans of a pipeline read whole, by pipeline, merge request and job', async () => {
  const program = new StandIn();
  const answer = whole(planAnswer(await ask(program, 'gitlab/plan', { pipeline: PLAN_PIPELINES.changes })), seen.at(-1));
  assert.deepEqual(answer.plans.map((plan) => [plan.job.name, plan.source, plan.complete, plan.changes.length, plan.dangers]), [
    ['plan:prod', 'json', true, 16, 3],
    ['plan:data', 'json', true, 5, 1],
    ['plan:test', 'log', false, 5, 0],
    ['plan:dev', 'counts', false, 0, 0],
  ]);
  assert.equal(answer.notes.length, 1);
  assert.match(answer.notes[0] ?? '', /`plan:dev`/);
  const [prod, data, , dev] = answer.plans;
  assert.ok(prod !== undefined && data !== undefined && dev !== undefined);
  assert.deepEqual([...new Set(prod.changes.map((change) => change.action))].sort(), ['create', 'delete', 'forget', 'replace', 'update']);
  for (const plan of answer.plans.filter((one) => one.source !== 'counts')) {
    // What stays as it is, is counted and not listed.
    const counted = Object.fromEntries(Object.keys(plan.counts).map((action) => [action, action === 'none' ? plan.counts.none : plan.changes.filter((change) => change.action === action).length]));
    assert.deepEqual(plan.counts, counted, `${plan.job.name} counts what it lists`);
    assert.equal(plan.changes.filter((change) => change.danger !== undefined).length, plan.dangers);
  }
  assert.deepEqual([dev.counts.create, dev.counts.update, dev.counts.delete], [4, 1, 1]);
  assert.equal(data.project, 'shop/infrastructure');
  assert.equal(prod.environment?.production, true);
  assert.ok(prod.changes.some((change) => change.movedFrom !== undefined) && prod.changes.some((change) => change.imported));
  assert.ok(prod.changes.some((change) => change.attributes.some((attribute) => attribute.sensitive)) && prod.changes.some((change) => change.attributes.some((attribute) => !attribute.known)));
  // Only names: a plan holds secrets, so no value of an attribute is ever told.
  const raw = seen.at(-1) as { plans: { changes: { attributes: Record<string, unknown>[] }[] }[] };
  const keys = new Set(raw.plans.flatMap((plan) => plan.changes.flatMap((change) => change.attributes.flatMap((attribute) => Object.keys(attribute)))));
  assert.deepEqual([...keys].sort(), ['forcesReplacement', 'known', 'name', 'sensitive']);

  // What is planned for the stack is in its files, but for what a module from elsewhere makes and what the files no longer have.
  const written = addresses(terraform(await program.call('repo/terraform', { cwd: CWD })));
  const elsewhere = prod.changes.filter((change) => !written.includes(writtenAddress(change.address)));
  assert.deepEqual(elsewhere.map((change) => change.address), ['module.postgres.azurerm_postgresql_flexible_server_configuration.this["max_connections"]', 'azurerm_storage_account.legacy_exports']);
  const others = addresses(terraform(await program.call('repo/terraform', { cwd: `${PARENT}/infrastructure` })));
  assert.deepEqual(data.changes.filter((change) => !others.includes(writtenAddress(change.address))), []);

  assert.deepEqual(planAnswer(await ask(program, 'gitlab/plan', { mergeRequest: PLAN_MERGE_REQUEST })), answer);
  // The plans are for the commit of the pipeline. Here somebody has committed since.
  const head = gitStatus(await program.call('git/status', { cwd: CWD })).head ?? 'none';
  assert.equal(answer.commit, PLAN_COMMITS.changes);
  assert.ok(!PLAN_COMMITS.changes.startsWith(head) && PLAN_COMMITS.nothing.startsWith(head));

  const nothing = whole(planAnswer(await ask(program, 'gitlab/plan', { pipeline: PLAN_PIPELINES.nothing })), seen.at(-1));
  assert.deepEqual(nothing.plans.map((plan) => [plan.source, plan.complete, plan.changes.length]), [['json', true, 0]]);
  assert.equal(nothing.commit, PLAN_COMMITS.nothing);
  const expired = whole(planAnswer(await ask(program, 'gitlab/plan', { pipeline: PLAN_PIPELINES.expired })), seen.at(-1));
  assert.deepEqual([expired.plans.length, expired.notes.length], [0, 1]);
  assert.match(expired.notes[0] ?? '', /`plan:prod` kept have expired/);
  const none = whole(planAnswer(await ask(program, 'gitlab/plan', { pipeline: PLAN_PIPELINES.none })), seen.at(-1));
  assert.deepEqual([none.plans, none.notes], [[], []]);

  for (const [job, name] of [[PLAN_JOBS.prod, 'plan:prod'], [PLAN_JOBS.test, 'plan:test'], [PLAN_JOBS.dev, 'plan:dev'], [PLAN_JOBS.data, 'plan:data']] as const) {
    const alone = whole(planAnswer(await ask(program, 'gitlab/plan', { job })), seen.at(-1));
    assert.deepEqual(alone.plans.map((plan) => plan.job.name), [name]);
    assert.deepEqual(alone.plans[0], answer.plans.find((plan) => plan.job.id === job));
  }
  assert.equal(planAnswer(await ask(program, 'gitlab/plan', { job: PLAN_JOBS.data })).pipeline, DOWNSTREAM_PIPELINE);
  assert.equal(await reason(program.call('gitlab/plan', { cwd: CWD, pipeline: 1 })), 'other');
  assert.equal(await reason(new StandIn({ signedIn: false }).call('gitlab/plan', { cwd: CWD, pipeline: PLAN_PIPELINES.changes })), 'signed_out');
});

test('the jobs that plan are in the pipeline, written and run', async () => {
  const program = new StandIn();
  const written = whole(writtenPipeline(await ask(program, 'repo/pipeline')), seen.at(-1));
  assert.deepEqual(written.stages.map((stage) => stage.name), ['build', 'plan', 'test', 'package', 'deploy']);
  assert.deepEqual(written.stages[1]?.jobs.map((job) => job.name), ['plan:dev', 'plan:test', 'plan:prod']);
  assert.deepEqual(written.stages.at(-1)?.jobs.find((job) => job.name === 'apply:prod')?.needs, ['plan:prod']);

  const detail = whole(pipelineDetail(await ask(program, 'gitlab/pipeline', { id: PLAN_PIPELINES.changes })), seen.at(-1));
  const jobs = detail?.stages.flatMap((stage) => stage.jobs) ?? [];
  assert.equal(jobs.length, 11);
  assert.deepEqual(jobs.filter((job) => /^(plan|apply):/.test(job.name)).map((job) => [job.id, job.name, job.state]), [
    [PLAN_JOBS.dev, 'plan:dev', 'success'],
    [PLAN_JOBS.test, 'plan:test', 'success'],
    [PLAN_JOBS.prod, 'plan:prod', 'success'],
    [PLAN_JOBS.apply, 'apply:prod', 'manual'],
  ]);
  assert.deepEqual(detail?.downstream.map((down) => [down.id, down.project]), [[DOWNSTREAM_PIPELINE, 'shop/infrastructure']]);
  // The job of another pipeline is the one its plan names.
  const other = pipelineDetail(await ask(program, 'gitlab/pipeline', { id: PLAN_PIPELINES.nothing }));
  const planned = planAnswer(await program.call('gitlab/plan', { cwd: CWD, pipeline: PLAN_PIPELINES.nothing })).plans[0]?.job.id;
  assert.ok(other?.stages.some((stage) => stage.jobs.some((job) => job.id === planned && job.name === 'plan:dev')));
  assert.deepEqual(other?.downstream, []);
});

test('without Terraform nothing of it is there, and the rest is as it was', async () => {
  for (const options of [{ noTerraform: true }, { empty: true }] satisfies StandInOptions[]) {
    const program = new StandIn(options);
    assert.deepEqual(await ask(program, 'repo/terraform'), { modules: [], findings: [], unread: [], truncated: false });
    assert.deepEqual(await ask(program, 'gitlab/plan', { pipeline: PLAN_PIPELINES.changes }), { pipeline: PLAN_PIPELINES.changes, plans: [], notes: [] });
    for (const scope of ['repository', 'folder']) {
      const map = repoMap(await ask(program, 'repo/map', { scope }));
      assert.deepEqual(map.nodes.filter((node) => node.kind === 'stack' || node.kind === 'module' || Object.values(TERRAFORM_REPOSITORIES).includes(node.id as 'repo:infrastructure')), []);
      assert.deepEqual(map.edges.filter((edge) => edge.kind === 'stack' || edge.kind === 'module' || edge.kind === 'state'), []);
    }
  }
  const program = new StandIn({ noTerraform: true });
  assert.equal(versions(await ask(program, 'repo/versions')).uses.length, 6);
  assert.deepEqual(writtenPipeline(await ask(program, 'repo/pipeline')).stages.map((stage) => stage.name), ['build', 'test', 'package', 'deploy']);
  const detail = pipelineDetail(await ask(program, 'gitlab/pipeline', { id: 8124 }));
  assert.deepEqual([detail?.stages.flatMap((stage) => stage.jobs).length, detail?.downstream.length], [7, 0]);
  assert.deepEqual(overview(await ask(program, 'repo/overview')).counts, { jobs: 7, includes: 3, outdated: 1, users: 2 });
  const far = distance(await ask(program, 'repo/distance'));
  assert.deepEqual(far?.differences.filter((one) => one.aspect === 'module' || one.aspect === 'backend'), []);
  assert.equal(moduleAnswer(await ask(program, 'repo/module', { module: SHARED_MODULES.postgres }))?.missing[0]?.id, 'stack');
});

test('a template is named, compared with and changed, and the next answer shows it', async () => {
  const program = new StandIn();
  const named = whole(templateAnswer(await ask(program, 'repo/template')), seen.at(-1));
  assert.equal(named.template?.label, 'platform/service-template');
  assert.equal(named.template.folder, `${PARENT}/service-template`);
  assert.deepEqual([named.candidates.length, named.layers.length], [2, 1]);

  const far = whole(distance(await ask(program, 'repo/distance')), seen.at(-1));
  assert.ok(far !== undefined);
  assert.deepEqual([far.differences.length, far.alike.length, far.intended.length, far.unseen.length], [11, 11, 2, 1]);
  assert.ok(['module', 'backend'].every((aspect) => far.differences.some((one) => one.aspect === aspect)));
  assert.ok(far.alike.some((one) => one.aspect === 'environments'));
  assert.deepEqual(far.differences.flatMap((one) => (one.fix === undefined ? [] : [one.fix.kind])), ['repo.changeVersion', 'repo.addInclude']);
  assert.ok(far.differences.some((one) => one.certainty === 'guessed') && far.differences.some((one) => one.optional));

  // Declared as intended, a difference moves, with the reason. Taken back, it counts again.
  const [first] = far.differences;
  assert.ok(first !== undefined);
  await run(program, { kind: 'repo.keepDifference', difference: first.id, reason: 'Done by another team.' });
  const kept = distance(await ask(program, 'repo/distance'));
  assert.deepEqual([kept?.differences.length, kept?.intended.length], [10, 3]);
  assert.equal(kept?.intended.find((one) => one.id === first.id)?.reason, 'Done by another team.');
  await run(program, { kind: 'repo.keepDifference', difference: first.id, keep: false });
  const [shared] = far.intended;
  assert.ok(shared !== undefined);
  await run(program, { kind: 'repo.keepDifference', difference: shared.id, keep: false });
  const back = distance(await ask(program, 'repo/distance'));
  assert.deepEqual([back?.differences.length, back?.intended.length], [12, 1]);
  assert.equal(await reason(program.call('actions/preview', { cwd: CWD, kind: 'repo.keepDifference', difference: 'nothing' })), 'invalid_value');

  // The two that can be mended at once are gone once they are.
  await run(program, { kind: 'repo.changeVersion', use: 'component:build', to: '1.6.0' });
  await run(program, { kind: 'repo.addInclude', module: INSTALLABLE.direct, version: '1.2.0' });
  await run(program, { kind: 'repo.changeVersion', use: TERRAFORM_USES.postgres, to: 'v2.5.0' });
  const mended = distance(await ask(program, 'repo/distance'));
  assert.deepEqual([mended?.differences.length, mended?.alike.length], [9, 13]);
  assert.deepEqual(mended?.differences.filter((one) => one.fix !== undefined), []);

  await run(program, { kind: 'repo.saveTemplate', for: 'application', template: { project: 'shop/basket-service' } });
  const other = templateAnswer(await ask(program, 'repo/template'));
  assert.equal(other.template?.label, 'shop/basket-service');
  assert.ok(!other.candidates.some((candidate) => candidate.label === 'shop/basket-service'));
  assert.equal(distance(await ask(program, 'repo/distance'))?.template.label, 'shop/basket-service');
  await run(program, { kind: 'repo.saveTemplate', for: 'application', template: null });
  assert.equal(templateAnswer(await ask(program, 'repo/template')).template, undefined);
  assert.equal(await reason(program.call('repo/distance', { cwd: CWD })), 'blocked');
  // Another one can be tried without naming it.
  assert.equal(distance(await ask(program, 'repo/distance', { with: `${PARENT}/payments` }))?.template.origin, 'guessed');
});

test('the template that is missing, one\'s own and none each say so', async () => {
  const none = new StandIn({ template: 'none' });
  const unnamed = whole(templateAnswer(await ask(none, 'repo/template')), seen.at(-1));
  assert.deepEqual([unnamed.template, unnamed.layers.length, unnamed.candidates.length], [undefined, 0, 3]);
  await assert.rejects(none.call('repo/distance', { cwd: CWD }), { message: 'No template is named for applications here. Choose one first.' });
  assert.equal(await reason(none.call('repo/distance', { cwd: CWD })), 'blocked');

  const own = new StandIn({ template: 'own' });
  assert.equal(whole(templateAnswer(await ask(own, 'repo/template')), seen.at(-1)).template?.own, true);
  assert.equal(await reason(own.call('repo/distance', { cwd: CWD })), 'blocked');

  const missing = new StandIn({ template: 'missing' });
  const lost = whole(templateAnswer(await ask(missing, 'repo/template')), seen.at(-1));
  assert.deepEqual([lost.template?.folder, lost.template?.own], [undefined, false]);
  assert.match(lost.problem ?? '', /not among the repositories on this machine/);
  assert.equal(await reason(missing.call('repo/distance', { cwd: CWD })), 'blocked');
  // Naming one that is there mends it, while the page is open as well.
  missing.set({ template: 'none' });
  assert.equal(templateAnswer(await ask(missing, 'repo/template')).template, undefined);
});

test('what it takes to use a module reads whole, for each kind', async () => {
  const program = new StandIn();
  const ask1 = async (params: Record<string, unknown>) => {
    const answer = whole(moduleAnswer(await ask(program, 'repo/module', params)), seen.at(-1));
    assert.ok(answer !== undefined);
    return answer;
  };
  const lint = await ask1({ module: INSTALLABLE.needsInput });
  assert.deepEqual([lint.kind, lint.direct, lint.inputs.length, lint.users.length, lint.missing.map((one) => one.id)], ['component', false, 4, 2, ['input']]);
  assert.equal((await ask1({ module: INSTALLABLE.needsInput, version: '1.9.1' })).version, '1.9.1');
  const scan = await ask1({ module: INSTALLABLE.direct });
  assert.deepEqual([scan.direct, scan.whyNot, scan.reach.state], [true, undefined, 'yes']);
  const sdk = await ask1({ module: INSTALLABLE.outOfReach });
  assert.deepEqual([sdk.kind, sdk.reach.state, sdk.versionCertainty], ['package', 'no', 'guessed']);
  const templates = await ask1({ module: INSTALLABLE.include });
  assert.deepEqual([templates.kind, templates.files.length, templates.file, templates.inputsComplete], ['include', 4, undefined, false]);
  assert.equal((await ask1({ module: INSTALLABLE.include, file: '/jobs/release.yml' })).missing[0]?.id, 'stage');
  assert.equal((await ask1({ module: INSTALLABLE.installed })).installed?.version, '1.4.0');
  assert.equal(await reason(program.call('repo/module', { cwd: CWD, module: 'component:x' })), 'invalid_value');
  assert.equal(await reason(program.call('repo/module', { cwd: CWD, module: INSTALLABLE.needsInput, version: '9.9.9' })), 'invalid_value');

  // A module of Terraform is never added at once, and of what others give it only where it comes from is told.
  for (const id of [...Object.values(SHARED_MODULES), ALERTS_MODULE]) {
    const module = await ask1({ module: id });
    assert.deepEqual([module.kind, module.direct], ['terraform', false]);
    assert.ok(module.whyNot !== undefined && module.source !== undefined);
    assert.ok(module.inputs.some((input) => input.required));
    assert.ok(module.users.length > 0);
    for (const given of module.users.flatMap((user) => Object.values(user.inputs))) {
      assert.match(given, /^(var|local|module|each|data|azurerm_[a-z_]+)\.[\w.]+$/);
    }
  }
  const postgres = await ask1({ module: SHARED_MODULES.postgres });
  assert.deepEqual(postgres.inputs.filter((input) => input.sensitive === true).map((input) => [input.name, input.default]), [['administrator_password', undefined]]);
  assert.equal(postgres.installed?.version, 'v2.3.0');
  assert.equal(postgres.whyNot, 'It is called here already, in `infra`.');
  // The inputs are the variables its own repository shows.
  const variables = terraform(await program.call('repo/terraform', { cwd: `${PARENT}/terraform-modules` })).modules.find((module) => module.id === SHARED_MODULES.postgres)?.variables;
  assert.deepEqual(postgres.inputs.map((input) => [input.name, input.required]), variables?.map((variable) => [variable.name, variable.required]));
  const namespace = await ask1({ module: SHARED_MODULES.namespace });
  assert.deepEqual(namespace.missing.map((one) => one.id), ['input', 'provider']);
  assert.equal(namespace.installed, undefined);
  assert.equal(await reason(program.call('actions/preview', { cwd: CWD, kind: 'repo.addInclude', module: SHARED_MODULES.storage })), 'invalid_value');
});

/** A task is the words of the program, then what was read as data: one fact a line, each with its source. */
function facts(prompt: string): Record<string, unknown>[] {
  const lines = prompt.split('\n');
  assert.ok(lines.length >= 25 && lines.length <= 41, `${lines.length} lines`);
  assert.equal(lines.at(-1), '', 'it ends with a line break');
  const [from, to] = [lines.indexOf('<repository_data>'), lines.indexOf('</repository_data>')];
  assert.ok(from > 0 && to > from + 1);
  for (const heading of ['## Goal', '## How', '## Limits', '## Done when', '## What was found']) {
    assert.ok(lines.indexOf(heading) > 0 && lines.indexOf(heading) < from, heading);
  }
  return lines.slice(from + 1, to).map((line) => {
    const fact = JSON.parse(line) as Record<string, unknown>;
    assert.ok(typeof fact['source'] === 'string' && fact['source'] !== '', line);
    return fact;
  });
}

test('an include is added at once only if that is all it takes', async () => {
  const program = new StandIn();
  const shown = await preview(program, { kind: 'repo.addInclude', module: INSTALLABLE.direct });
  assert.deepEqual([shown.preview.blocked, shown.preview.steps.length], [null, 1]);
  const added = await run(program, { kind: 'repo.addInclude', module: INSTALLABLE.direct });
  assert.match(added.text, /secret-scan/);
  const now = moduleAnswer(await ask(program, 'repo/module', { module: INSTALLABLE.direct }));
  assert.deepEqual([now?.direct, now?.installed?.version], [false, '1.2.0']);

  const blocked = await preview(program, { kind: 'repo.addInclude', module: INSTALLABLE.needsInput });
  assert.match(blocked.preview.blocked ?? '', /The input `paths` needs a value/);
  assert.deepEqual([blocked.preview.alternative?.kind, blocked.preview.alternative?.['module']], ['repo.install', INSTALLABLE.needsInput]);
  assert.equal(await reason(program.call('actions/run', { cwd: CWD, id: blocked.id })), 'blocked');
  assert.equal(await reason(program.call('actions/preview', { cwd: CWD, kind: 'repo.addInclude', module: INSTALLABLE.outOfReach })), 'invalid_value');
});

test('what an agent is to do is previewed as tasks, and running it hands over the same', async () => {
  const program = new StandIn();
  const one = await preview(program, { kind: 'repo.install', module: INSTALLABLE.needsInput, inputs: { paths: 'src test' } });
  assert.equal(one.preview.button, 'Start Chat');
  assert.deepEqual(one.preview.tasks?.map((task) => task.cwd), [CWD]);
  const [task] = one.preview.tasks ?? [];
  assert.ok(task !== undefined);
  const told = facts(task.prompt);
  assert.ok(told.some((fact) => fact['about'] === 'chosen by the user'));
  assert.ok(!told.some((fact) => fact['about'] === 'missing here'), 'an input that was given is not missing');
  const done = whole(outcome(await ask(program, 'actions/run', { id: one.id })), seen.at(-1));
  assert.deepEqual(done.tasks, one.preview.tasks);

  // For several repositories there is one task each, and those that have it already are named.
  const targets = ['search', 'storefront', 'basket-service'].map((name) => `${PARENT}/${name}`);
  const several = await preview(program, { kind: 'repo.install', module: INSTALLABLE.needsInput, inputs: { paths: 'src' }, targets: [CWD, ...targets] });
  assert.equal(several.preview.button, 'Start 3 Chats');
  assert.deepEqual(several.preview.tasks?.map((each) => each.cwd), [CWD, `${PARENT}/search`, `${PARENT}/basket-service`]);
  assert.ok(several.preview.steps.some((step) => step.text.startsWith('No task for shop/storefront')));
  several.preview.tasks?.forEach((each) => facts(each.prompt));
  const many = Array.from({ length: 21 }, () => CWD);
  for (const kind of ['repo.install', 'repo.align']) {
    assert.equal(await reason(program.call('actions/preview', { cwd: CWD, kind, module: INSTALLABLE.needsInput, targets: many })), 'invalid_value');
    assert.equal(await reason(program.call('actions/preview', { cwd: CWD, kind, module: INSTALLABLE.needsInput, targets: [`${PARENT}/unknown`] })), 'invalid_value');
  }
  assert.equal((await preview(program, { kind: 'repo.install', module: INSTALLABLE.needsInput, targets: Array.from({ length: 20 }, () => CWD) })).preview.tasks?.length, 20);

  // Of a module of Terraform, an agent writes the call. What it does to what exists, only the pipeline plans.
  const module = await preview(program, { kind: 'repo.install', module: SHARED_MODULES.namespace, targets: [CWD, `${PARENT}/infrastructure`, `${PARENT}/storefront`] });
  assert.equal(module.preview.tasks?.length, 3);
  for (const each of module.preview.tasks ?? []) {
    facts(each.prompt);
    assert.match(each.prompt, /Do not run `terraform apply`, `destroy`, `import` or `state`/);
    assert.match(each.prompt, /The plan that counts is that of the pipeline\./);
  }
  assert.match(module.preview.tasks?.[0]?.prompt ?? '', /Call it from the stack `infra`/);
  assert.match(module.preview.tasks?.[1]?.prompt ?? '', /Ask the user which of them it belongs to/);
  assert.match(module.preview.tasks?.[2]?.prompt ?? '', /No folder here runs Terraform yet/);
  const again = await preview(program, { kind: 'repo.install', module: SHARED_MODULES.postgres });
  assert.match(again.preview.tasks?.[0]?.prompt ?? '', /It is called here already/);

  const aligned = await preview(program, { kind: 'repo.align' });
  assert.equal(aligned.preview.tasks?.length, 1);
  assert.equal(facts(aligned.preview.tasks?.[0]?.prompt ?? '').filter((fact) => fact['about'] === 'difference').length, 11);
  assert.equal(aligned.preview.warnings.length, 1);
  const chosen = await preview(program, { kind: 'repo.align', differences: ['check:security|missing'], targets: [CWD, `${PARENT}/payments`, `${PARENT}/search`, `${PARENT}/orders-sdk`] });
  assert.deepEqual(chosen.preview.tasks?.map((each) => each.cwd), [CWD, `${PARENT}/payments`]);
  assert.equal(chosen.preview.steps.filter((step) => step.text.startsWith('No task for ')).length, 2);
  const nobody = await preview(new StandIn({ template: 'none' }), { kind: 'repo.align' });
  assert.deepEqual([nobody.preview.tasks, nobody.preview.blocked], [undefined, 'shop/checkout-service: No template is named for applications here. Choose one first.']);

  const fresh = `${PARENT}/returns-service`;
  const started = await preview(program, { kind: 'repo.startFromTemplate', folder: fresh });
  assert.deepEqual(started.preview.tasks?.map((each) => [each.cwd, each.attachments]), [[fresh, [`${PARENT}/service-template/.gitlab-ci.yml`]]]);
  assert.equal(started.preview.steps[0]?.text, `Create the empty folder ${fresh}.`);
  facts(started.preview.tasks?.[0]?.prompt ?? '');
  const made = whole(outcome(await ask(program, 'actions/run', { id: started.id })), seen.at(-1));
  assert.deepEqual(made.tasks, started.preview.tasks);
  assert.match((await preview(program, { kind: 'repo.startFromTemplate', folder: `${PARENT}/storefront` })).preview.blocked ?? '', /exists already/);
  assert.equal(await reason(program.call('actions/preview', { cwd: CWD, kind: 'repo.startFromTemplate' })), 'invalid_value');
  assert.equal(await reason(new StandIn({ template: 'none' }).call('actions/preview', { cwd: CWD, kind: 'repo.startFromTemplate', folder: fresh })), 'blocked');
});

/** Every text in a value, with the names of its fields. */
function texts(value: unknown): string[] {
  if (typeof value === 'string') {
    return [value];
  }
  if (Array.isArray(value)) {
    return value.flatMap(texts);
  }
  return typeof value === 'object' && value !== null ? Object.entries(value).flatMap(([key, inner]) => [key, ...texts(inner)]) : [];
}

// Runs last: it looks at everything the tests above were answered.
test('no answer holds anything that looks like the value of a credential', async () => {
  const program = new StandIn({ resources: 2000 });
  for (const cwd of [CWD, `${PARENT}/infrastructure`, `${PARENT}/terraform-modules`]) {
    await ask(program, 'repo/terraform', {}, cwd);
  }
  assert.ok(seen.length > 80, `${seen.length} answers`);
  const marks = [
    /glpat-|ghp_|xox[bp]-|AKIA[0-9A-Z]{12,}|-----BEGIN|\beyJ[\w-]{8,}/,
    // A name of that kind followed by what is given to it, unless that is a reference or a placeholder.
    /(password|passwd|secret|token|api_?key|access_?key|connection_?string)\w*["']?\s*[=:]\s*["']?(?!var\.|local\.|module\.|data\.|each\.|null\b|\$|\{|<|…)[^\s"'`,}]{6,}/i,
    // Whoever writes a URL with a user and a password in it.
    /:\/\/[^\s/:@]+:[^\s/@]+@/,
  ];
  // Something long of mixed letters and digits is a key more often than a word.
  const random = /(?=[\w+-]*[a-z])(?=[\w+-]*[A-Z])(?=[\w+-]*\d)[\w+-]{24,}/;
  const all = new Set(seen.flatMap(texts));
  assert.ok(all.size > 1000);
  for (const text of all) {
    for (const mark of [...marks, random]) {
      assert.doesNotMatch(text, mark);
    }
  }
});
