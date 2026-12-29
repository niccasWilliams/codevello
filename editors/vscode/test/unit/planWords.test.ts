import assert from 'node:assert/strict';
import { test } from 'node:test';
import { addressParts, byGroup, commitWords, countsShort, forcing, laidWords, lay, noPlanWords, planCaveats, planSentence, planTone, resourceKey, tally, tallyWords, whyWords, worst } from '../../src/shared/planWords';
import type { PipelinePlan, PlannedAction, PlannedChange, TerraformModule } from '../../src/shared/workbench';

const AT = { path: '/work/shop/infrastructure/main.tf', line: 1 };

function counts(given: Partial<Record<PlannedAction, number>>): Record<PlannedAction, number> {
  return { create: 0, update: 0, replace: 0, delete: 0, forget: 0, none: 0, ...given };
}

function change(address: string, action: PlannedAction, more: Partial<PlannedChange> = {}): PlannedChange {
  return { address, action, type: address.split('.').slice(-2)[0] ?? '', typeName: 'Thing', service: 'Things', provider: 'azurerm', group: { kind: 'service', name: 'Things' }, attributes: [], moreAttributes: 0, imported: false, ...more };
}

function plan(more: Partial<PipelinePlan> = {}): PipelinePlan {
  const changes = more.changes ?? [];
  return { id: 'p1', job: { id: 7, name: 'plan:prod', state: 'success', url: '' }, source: 'json', counts: counts(tally(changes)), dangers: changes.filter((one) => one.danger !== undefined).length, changes, outputs: [], complete: true, ...more };
}

function module(id: string, role: TerraformModule['role'], name: string, addresses: readonly string[], calls: TerraformModule['calls'] = []): TerraformModule {
  return {
    id,
    role,
    roleCertainty: 'read',
    name,
    folder: name,
    place: AT,
    environments: [],
    usesWorkspaces: false,
    providers: [],
    calls,
    groups: [{ id: `${id}/g`, kind: 'service', name: 'Things', certainty: 'read', count: addresses.length, types: [{ type: 'thing', name: 'Thing', provider: 'azurerm', service: 'Things', holdsData: false, resources: addresses.map((address) => ({ address, many: false, uses: [], place: AT })) }] }],
    counts: { resources: addresses.length, data: 0, variables: 0, outputs: 0 },
    variables: [],
    outputs: [],
    reads: [],
    incomplete: false,
  };
}

test('a plan is one sentence with its numbers, and what is lost is said beside it', () => {
  const full = plan({ counts: counts({ create: 3, update: 2, replace: 1, delete: 1, none: 40 }), dangers: 1 });
  assert.equal(planSentence(full), 'Would create 3, change 2, replace 1 and delete 1 resources.');
  assert.deepEqual(planCaveats(full), ['1 of them holds data that would be lost.', 'Only kinds known to hold data are marked. Look at what else is deleted or replaced.']);
  // Where every deletion is marked, there is nothing more to warn of.
  assert.deepEqual(planCaveats(plan({ counts: counts({ delete: 1 }), dangers: 1 })), ['1 of them holds data that would be lost.']);
  assert.equal(planTone(full), 'err');
  assert.equal(planSentence(plan({ counts: counts({ update: 1 }) })), 'Would change 1 resource.');
  assert.equal(planTone(plan({ counts: counts({ replace: 1 }) })), 'warn');
  assert.equal(countsShort(full.counts), '+3 ~2 \u00b11 \u22121');
  assert.equal(tallyWords(full.counts), '3 created, 2 changed, 1 replaced and 1 deleted');
});

test('only a whole plan says that nothing changes', () => {
  assert.equal(planSentence(plan()), 'Nothing changes.');
  assert.equal(planTone(plan()), 'ok');
  // A log that was cut, or numbers alone, never read as "nothing changes".
  const cut = plan({ source: 'log', complete: false });
  assert.equal(planSentence(cut), 'No change was read, but this is not the whole plan.');
  assert.notEqual(planTone(cut), 'ok');
  const numbers = plan({ source: 'counts', complete: false });
  assert.equal(planSentence(numbers), 'The report of this job counts no changes.');
  assert.notEqual(planTone(numbers), 'ok');
  assert.match(planCaveats(plan({ source: 'log', complete: false, counts: counts({ create: 1 }) }))[0] ?? '', /log does not show everything/);
  assert.match(planCaveats(plan({ source: 'counts', complete: false, counts: counts({ create: 2, delete: 2 }) }))[0] ?? '', /counted as created and deleted/);
});

test('finding no plan is not told as "nothing changes"', () => {
  assert.equal(noPlanWords({ plans: [], notes: ['The job kept no plan file.'] }), 'What this pipeline would change could not be read.');
  assert.equal(noPlanWords({ plans: [], notes: [] }), 'No job of this pipeline planned anything with Terraform.');
});

test('a replacement names the settings that force it', () => {
  const replaced = change('azurerm_mssql_database.orders', 'replace', {
    attributes: [
      { name: 'collation', forcesReplacement: true, sensitive: false, known: true },
      { name: 'sku_name', forcesReplacement: false, sensitive: false, known: true },
    ],
  });
  assert.deepEqual(forcing(replaced), ['collation']);
  assert.equal(whyWords(replaced), 'because `collation` changes, which cannot be done in place');
  assert.equal(whyWords(change('a.b', 'delete', { reason: 'It is no longer in the files.' })), 'It is no longer in the files.');
  assert.equal(worst([change('a.b', 'update'), change('a.c', 'delete'), change('a.d', 'create')]), 'delete');
});

test('a plan of another commit than the one checked out says so', () => {
  const commit = '4f0c2d9a71b3e8f6a5d4c3b2a1908f7e6d5c4b3a';
  assert.deepEqual(commitWords(commit, '4f0c2d9a'), { text: 'Planned for the commit checked out here, `4f0c2d9a`.', other: false });
  const other = commitWords(commit, '9e8d7c6b5a4f3e2d1c0b9a8f7e6d5c4b3a291807');
  assert.equal(other?.other, true);
  assert.match(other?.text ?? '', /not the one checked out here \(`9e8d7c6b`\)/);
  assert.equal(commitWords(commit, undefined)?.other, false);
  assert.equal(commitWords(undefined, 'abc'), undefined);
});

test('an address is told apart into the modules it is in and its name there', () => {
  assert.deepEqual(addressParts('azurerm_storage_account.media'), { modules: [], local: 'azurerm_storage_account.media' });
  assert.deepEqual(addressParts('module.network.azurerm_subnet.app[0]'), { modules: ['network'], local: 'azurerm_subnet.app' });
  assert.deepEqual(addressParts('module.apps["checkout"].module.dns.azurerm_dns_a_record.this["www"]'), { modules: ['apps', 'dns'], local: 'azurerm_dns_a_record.this' });
});

test('a plan is laid over the stack whose addresses it names, and through the modules that stack calls', () => {
  const network = module('module:shop/infrastructure//modules/network', 'module', 'modules/network', ['azurerm_subnet.app']);
  const data = module('stack:shop/infrastructure//data', 'stack', 'data', ['azurerm_mssql_database.orders', 'azurerm_storage_account.media'], [{ name: 'network', source: '../modules/network', from: 'local', module: network.id, place: AT }]);
  const monitoring = module('stack:shop/infrastructure//monitoring', 'stack', 'monitoring', ['azurerm_log_analytics_workspace.main']);
  const planned = plan({
    changes: [change('azurerm_mssql_database.orders', 'replace', { danger: 'The data in it is lost.' }), change('module.network.azurerm_subnet.app[1]', 'update'), change('azurerm_redis_cache.sessions', 'create')],
  });
  const laid = lay(planned, [data, monitoring, network]);
  assert.equal(laid.stack, data.id);
  assert.equal(laid.certainty, 'read');
  assert.equal(laid.placed, 2);
  assert.deepEqual([...laid.byResource.keys()], [resourceKey(data.id, 'azurerm_mssql_database.orders'), resourceKey(network.id, 'azurerm_subnet.app')]);
  // What is new is in no file yet: it is listed, not dropped.
  assert.deepEqual(laid.unplaced.map((one) => one.address), ['azurerm_redis_cache.sessions']);
  assert.match(laidWords(laid, planned), /2 of 3 changes found in the files/);
});

test('where no address fits, the name of the job is a guess and says so', () => {
  const data = module('stack:shop/infrastructure//data', 'stack', 'data', ['azurerm_mssql_database.orders']);
  const monitoring = module('stack:shop/infrastructure//monitoring', 'stack', 'monitoring', ['azurerm_log_analytics_workspace.main']);
  const numbers = plan({ job: { id: 9, name: 'plan:monitoring', state: 'success', url: '' }, source: 'counts', counts: counts({ create: 2 }), complete: false });
  const laid = lay(numbers, [data, monitoring]);
  assert.equal(laid.stack, monitoring.id);
  assert.equal(laid.certainty, 'guessed');
  assert.equal(laid.byResource.size, 0);
  assert.match(laidWords(laid, numbers), /Only numbers are known/);
  // A name that fits no stack, among several: no stack is picked at all.
  assert.equal(lay(plan({ job: { id: 9, name: 'plan', state: 'success', url: '' }, changes: [change('x.y', 'create')] }), [data, monitoring]).stack, undefined);
});

test('changes are grouped by where they are', () => {
  const groups = byGroup([change('a.one', 'create', { group: { kind: 'resourceGroup', name: 'rg-shop-prod' } }), change('a.two', 'update', { group: { kind: 'resourceGroup', name: 'rg-shop-prod' } }), change('b.three', 'delete')]);
  assert.deepEqual(groups.map((group) => [group.kind, group.name, group.changes.length]), [['resourceGroup', 'rg-shop-prod', 2], ['service', 'Things', 1]]);
});
