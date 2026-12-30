import assert from 'node:assert/strict';
import { test } from 'node:test';
import { environmentSaid, lanes, listed, openLanes, rulesSaid, sides, templateSaid, unsaid, variablesBy } from '../../src/shared/tabWords';
import type { Around, Environment } from '../../src/shared/workbench';
import { distance, environment, templateAnswer } from '../../src/shared/workbenchRead';
import { StandIn, type StandInOptions } from '../standin/workbench';

const CWD = '/work/shop/checkout-service';

async function template(options: StandInOptions = {}): Promise<[ReturnType<typeof templateAnswer>, ReturnType<typeof distance>]> {
  const program = new StandIn(options);
  const answer = templateAnswer(await program.call('repo/template', { cwd: CWD }));
  const usable = answer.template !== undefined && !answer.template.own && answer.template.folder !== undefined && answer.problem === undefined;
  return [answer, usable ? distance(await program.call('repo/distance', { cwd: CWD })) : undefined];
}

async function here(options: StandInOptions = {}): Promise<Environment> {
  return environment(await new StandIn(options).call('repo/environment', { cwd: CWD }));
}

const NOTHING: Around = { places: [], runners: [], untagged: 0, targets: [], variables: [], findings: [], jobs: 3, incomplete: false };

test('every difference from the template stands in one lane, and the lane with the most useful one comes first', async () => {
  const [, far] = await template();
  assert.ok(far !== undefined);
  const all = lanes(far);
  assert.deepEqual([all.new.length, all.differs.length, all.purpose.length, all.same.length], [8, 3, 2, 11]);
  assert.equal(all.new.length + all.differs.length, far.differences.length, 'none is left out and none counted twice');
  assert.ok(all.new.every((one) => one.state !== 'changed') && all.differs.every((one) => one.state === 'changed'));
  assert.deepEqual(openLanes(all), ['new', 'differs']);
  // What is done differently comes first once it is what helps most.
  const [first] = all.differs;
  assert.ok(first !== undefined);
  assert.deepEqual(openLanes({ ...all, new: all.new.map((one) => ({ ...one, use: 'low' as const })), differs: [{ ...first, use: 'high' }] }), ['differs', 'new']);
  assert.deepEqual(openLanes({ ...all, new: [] }), ['differs'], 'a lane with nothing in it is not opened');
});

test('the first sentence about the template says the state, whatever the state is', async () => {
  const [answer, far] = await template();
  assert.deepEqual(templateSaid(answer, far), { tone: 'warn', text: '11 things differ from its template `platform/service-template`.', more: 'Settling 3 of them helps a lot.' });
  assert.ok(far !== undefined);
  assert.deepEqual(templateSaid(answer, { ...far, differences: [] }), { tone: 'ok', text: 'This repository matches its template `platform/service-template`.' });
  const [one] = far.differences;
  assert.ok(one !== undefined);
  assert.deepEqual(templateSaid(answer, { ...far, differences: [{ ...one, use: 'low' }] }), { tone: 'info', text: '1 thing differs from its template `platform/service-template`.' });
  assert.equal(templateSaid(answer, { ...far, differences: [{ ...one, use: 'high' }] }).more, 'Settling it helps a lot.');
  // Compared with a repository that is not named: said, so that nobody takes it for the template.
  assert.match(templateSaid(answer, far, 'shop/payments').more ?? '', /not named as the template/);

  const [none] = await template({ template: 'none' });
  assert.deepEqual([templateSaid(none, undefined).tone, templateSaid(none, undefined).text], ['info', 'No template is named for applications yet.']);
  assert.match(templateSaid(none, undefined).more ?? '', /^Pick one below\./);
  assert.match(templateSaid({ ...none, candidates: [] }, undefined).more ?? '', /^None was found on this machine\./);
  const [own] = await template({ template: 'own' });
  assert.deepEqual([templateSaid(own, undefined).tone, templateSaid(own, undefined).text], ['ok', 'This repository is the template for applications.']);
  const [missing] = await template({ template: 'missing' });
  assert.deepEqual([templateSaid(missing, undefined).tone, templateSaid(missing, undefined).text], ['warn', 'The template `platform/blueprint` is not on this machine.']);
  // A name with a backtick of its own cannot end the name early.
  assert.ok(answer.template !== undefined);
  assert.match(templateSaid({ ...answer, template: { ...answer.template, label: 'a`b' } }, { ...far, template: { ...far.template, label: 'a`b' }, differences: [] }).text, /`a'b`/);
});

test('the first sentence about the environment names what fails before anything else', async () => {
  const failing = await here();
  assert.deepEqual(environmentSaid(failing), { tone: 'err', text: '1 job cannot get its image here.', more: 'Jobs run in `Company network`, without internet. Images may come from `registry.example.com/docker`.' });
  const around = failing.around;
  assert.ok(around !== undefined);
  const [finding] = around.findings;
  assert.ok(finding !== undefined);
  assert.equal(environmentSaid({ ...failing, around: { ...around, findings: [finding, finding] } }).text, '2 jobs cannot get their images here.');
  // Nothing fails, and something still lies behind the border.
  assert.deepEqual([environmentSaid({ ...failing, around: { ...around, findings: [] } }).tone, environmentSaid({ ...failing, around: { ...around, findings: [] } }).text], ['warn', '2 places the files name are out of reach for jobs.']);
  const calm = { ...around, findings: [], places: around.places.filter((place) => place.reach !== 'no') };
  assert.deepEqual([environmentSaid({ ...failing, around: calm }).tone, environmentSaid({ ...failing, around: calm }).text], ['ok', 'Nothing the files name is out of reach for jobs.']);
  assert.match(environmentSaid({ ...failing, around: calm }).more ?? '', /^For 1 place nobody said whether jobs get there\./);
  assert.equal(environmentSaid({ ...failing, around: { ...calm, places: calm.places.filter((place) => place.reach === 'yes') } }).text, 'Jobs reach everything the files name.');
  assert.equal(environmentSaid({ ...failing, around: { ...NOTHING, jobs: 0 } }).text, 'This repository has no pipeline, so no jobs run for it.');
  // An older program says nothing about what is around: the rules are all there is to say.
  const older: Environment = { rules: failing.rules, origins: failing.origins, layers: failing.layers, suggested: failing.suggested };
  assert.deepEqual(environmentSaid(older), { tone: 'info', text: 'Jobs run in `Company network`, without internet. Images may come from `registry.example.com/docker`.' });
});

test('where nobody answered, nothing is called out of reach, and the hint of the files is offered', async () => {
  const open = await here({ unanswered: true });
  assert.equal(unsaid(open.rules), true);
  assert.equal(rulesSaid(open.rules), '');
  const said = environmentSaid(open);
  assert.deepEqual([said.tone, said.text], ['info', 'Nobody said yet what the jobs of this repository can reach.']);
  assert.match(said.more ?? '', /^The files give a hint\. Confirm it/);
  assert.match(environmentSaid({ ...open, suggested: {} }).more ?? '', /^Answer the questions below/);
  const { inside, outside, unknown } = sides(open.around);
  assert.deepEqual([inside.length, outside.length], [0, 0]);
  assert.equal(unknown.length, open.around?.places.length);
  assert.deepEqual(open.around?.findings, []);
  // A name or a note alone says nothing about what jobs reach.
  assert.equal(unsaid({ name: 'Build network', notes: 'Ask the platform team.' }), true);
  assert.equal(unsaid({ internet: 'yes' }), false);
  assert.equal(rulesSaid({ internet: 'proxy', registries: ['a', 'b', 'c', 'd'] }), 'Jobs run with internet through a proxy. Images may come from `a`, `b`, `c` and 1 more.');
  assert.equal(rulesSaid({ registries: ['a'] }), 'Jobs run and nobody said whether they reach the internet. Images may come from `a`.');
});

test('what the files name is sorted by whether jobs get there, and a variable is its name and nothing else', async () => {
  const around = (await here()).around;
  assert.ok(around !== undefined);
  const { inside, outside, unknown } = sides(around);
  assert.deepEqual(outside.map((place) => place.name), ['docker.io', 'pypi.org']);
  assert.deepEqual(inside.map((place) => place.name), ['registry.example.com', 'npm.example.com']);
  assert.deepEqual(unknown.map((place) => place.name), ['templates.example.com']);
  assert.deepEqual(sides(undefined), { inside: [], outside: [], unknown: [] });
  const { nowhere, given } = variablesBy(around);
  assert.deepEqual([nowhere.map((variable) => variable.name), given.map((variable) => variable.name)], [['DEPLOY_TOKEN', 'SONAR_HOST_URL'], ['NODE_ENV', 'REPORT_DIR']]);
  // Whatever an answer carries beside the name of a variable is not read: there is no place a value could stand in.
  const read = environment({ rules: {}, around: { ...NOTHING, variables: [{ name: 'DEPLOY_TOKEN', value: 'glpat-not-a-real-one', default: 'x', given: 'nowhere', jobs: ['deploy'], more: 0, certainty: 'guessed' }] } });
  assert.deepEqual(read.around?.variables, [{ name: 'DEPLOY_TOKEN', given: 'nowhere', jobs: ['deploy'], more: 0, certainty: 'guessed' }]);
  assert.equal(JSON.stringify(read).includes('glpat'), false);
  // A place the program says nothing certain about is one nobody knows, never one within reach.
  assert.equal(environment({ rules: {}, around: { ...NOTHING, places: [{ kind: 'vault', name: 'x.example.com', reach: 'certainly' }] } }).around?.places[0]?.reach, 'unknown');
  assert.equal(environment({ rules: {} }).around, undefined, 'a program that says nothing about it is not taken to say there is nothing');
  assert.equal(listed(['a', 'b', 'c', 'd'], 2), 'a, b, c and 3 more');
  assert.equal(listed(['a'], 0), 'a');
});
