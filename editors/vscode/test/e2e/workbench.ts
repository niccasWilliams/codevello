// The workbench in the editor: first with the program itself on a small repository made
// here, then with a stand-in that answers as a program with a GitLab server would. Nothing
// leaves the machine: the stand-in is part of this test and speaks to nobody.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import * as vscode from 'vscode';
import type { TestApi } from '../../src/extension';
import { HOST, PIPELINE_FILE, PIPELINE_TEXT, StandIn } from '../standin/workbench';
import type { Tools as Base } from './gitlab';

export interface Tools extends Base {
  /** As in the suite, with more patience where a program has to start first. */
  readonly until: <T>(what: string, probe: () => T | undefined | false | Promise<T | undefined | false>, patience?: number) => Promise<T>;
  readonly shot: (name: string, size?: { width: number; height: number; scale: number; withoutTitle?: boolean; sideBar?: number }) => Promise<void>;
  /** The folder of the project the editor has open. */
  readonly project: string;
  /** Presses the pointer on an element of the workbench page. */
  readonly click: (selector: string) => Promise<unknown>;
  /** What an expression yields in the workbench page, with `doc` and `win` naming it. */
  readonly read: <T>(expression: string) => Promise<T>;
  /** The same in the chat view. */
  readonly readChat: <T>(expression: string) => Promise<T>;
}

const SIZE = { width: 1280, height: 860, scale: 2, withoutTitle: true };
const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));
const quoted = (text: string): string => JSON.stringify(text);

export async function workbench(api: TestApi, tools: Tools): Promise<void> {
  const { until, shot, theme, click, read } = tools;
  const text = (selector: string): Promise<string> => read<string>(`doc.querySelector(${quoted(selector)})?.textContent ?? ''`);
  const count = (selector: string): Promise<number> => read<number>(`doc.querySelectorAll(${quoted(selector)}).length`);
  /** The first button whose words are `words`, marked so that the pointer can find it. */
  const button = async (words: string, within = ''): Promise<string> => {
    const found = await until(`the button ${words}`, () =>
      read<boolean>(
        `(() => { doc.querySelectorAll('[data-e2e]').forEach((el) => el.removeAttribute('data-e2e')); const hit = [...doc.querySelectorAll(${quoted(`${within} button`)})].find((el) => el.textContent.trim() === ${quoted(words)} && !el.disabled && el.getClientRects().length > 0); if (hit) { hit.setAttribute('data-e2e', 'hit'); hit.scrollIntoView({ block: 'center' }); } return hit != null; })()`,
      ),
    );
    assert.ok(found);
    await pause(150);
    return '[data-e2e="hit"]';
  };
  const press = async (words: string, within = ''): Promise<void> => {
    await click(await button(words, within));
  };
  const tab = async (name: string): Promise<void> => {
    // A tab may carry a count behind its name.
    await click(`#wb-tab-${name.toLowerCase()}`);
    await until(`the part ${name}`, async () => (await text('.wb-tab[aria-selected="true"]')).startsWith(name));
  };
  const typeInto = (selector: string, value: string): Promise<string> =>
    read<string>(`(() => { const input = doc.querySelector(${quoted(selector)}); input.focus(); input.value = ${quoted(value)}; input.dispatchEvent(new win.Event('input', { bubbles: true })); return input.value; })()`);

  // ----- the program itself, on a repository made here -----

  const git = (...args: string[]): void => {
    execFileSync('git', ['-c', 'user.name=Robin Example', '-c', 'user.email=robin@example.com', '-c', 'commit.gpgsign=false', ...args], { cwd: tools.project, stdio: 'ignore' });
  };
  writeFileSync(join(tools.project, PIPELINE_FILE), PIPELINE_TEXT);
  git('init', '-q', '-b', 'main');
  git('add', '.');
  git('commit', '-q', '-m', 'Start');
  git('branch', 'dev');
  git('branch', 'test');
  git('checkout', '-q', '-b', 'feature/retry-payments', 'dev');

  // A pipeline file that was open before the program ran gets its hints once it runs.
  const early = vscode.Uri.file(join(tools.project, PIPELINE_FILE));
  await vscode.workspace.openTextDocument(early);
  const hints = async (): Promise<number> => ((await vscode.commands.executeCommand<vscode.CodeLens[]>('vscode.executeCodeLensProvider', early)) ?? []).length;
  assert.equal(api.controller.greeted, false);
  assert.equal(await hints(), 0);

  await vscode.commands.executeCommand('codevello.openWorkbench');
  await until('the workbench page', () => api.workbench.isLoaded);
  await until('the map of the real program', async () => (await count('.map-svg .node')) >= 4, 60_000);
  await until('the hints of the program that runs now', async () => (await hints()) > 0, 15_000);
  assert.equal(await count('.wb-tab'), 5);
  assert.match(await text('.wb-tab[aria-selected="true"]'), /^Map/);
  assert.equal(await count('.notice'), 0, await text('.notice'));
  await shot('workbench-real-map-dark', SIZE);
  await tab('Pipeline');
  await until('the written pipeline of the real program', async () => (await count('.job')) >= 5);
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.pipe-stage h3')].map((el) => el.textContent)`), ['build', 'test', 'package', 'deploy']);
  await shot('workbench-real-pipeline-dark', SIZE);
  await tab('Branches');
  await until('the branch of the real program', async () => (await text('.path-name')) === 'feature/retry-payments');
  assert.ok((await count('.rows .row')) >= 4, 'the branches are listed');
  // A change through the real program: shown first, then made, and the page shows the new state.
  await press('New Branch');
  await typeInto('.branch-form input[type="text"]', 'Try the workbench');
  const named = await text('.name-preview');
  assert.match(named, /try-the-workbench/);
  await press('Create Branch');
  await until('the preview of the real program', async () => (await count('.change .change-steps li')) > 0);
  assert.equal(await read<boolean>(`doc.querySelector('.change').contains(doc.activeElement)`), true, 'the preview takes the focus');
  await shot('workbench-real-preview-dark', SIZE);
  await click('.change button.primary');
  await until('the new branch', async () => (await count('.change-done')) > 0);
  assert.equal(execFileSync('git', ['branch', '--show-current'], { cwd: tools.project, encoding: 'utf8' }).trim(), named.trim(), 'the branch is the one that was shown');
  await until('the page to show the new branch', async () => (await text('.path-name')) === named.trim());
  await shot('workbench-real-branches-dark', SIZE);

  // A plan for another way of working, made by the real program. Looking changes nothing;
  // the plan is kept and forgotten through the same preview as every other change.
  const chosen = (way: string): Promise<boolean> => read<boolean>(`doc.querySelector(${quoted(`.plan [data-option="${way}"]`)})?.getAttribute('aria-checked') === 'true'`);
  await press('Plan Another Way\u2026');
  await until('the plan of the real program', async () => (await count('.plan .plan-option')) >= 2, 30_000);
  assert.ok((await count('.plan-now li')) >= 1, 'what holds today is said');
  assert.equal(await count('.plan [data-option="asIs"]'), 1, 'changing nothing is one of the ways');
  assert.ok((await count('.plan-question')) <= 3, 'few questions');
  assert.equal(await count('.plan button.primary'), 0, 'nothing on the plan pushes');
  await shot('workbench-real-plan-dark', SIZE);
  await click('.plan [data-option="asIs"]');
  await until('changing nothing to be chosen', async () => (await chosen('asIs')) && (await count('.plan-path li')) === 0);
  await press('Keep This Plan');
  await until('the preview of keeping it', async () => (await count('.plan .change .change-steps li')) > 0);
  await click('.plan .change button.primary');
  await until('the plan to be kept', async () => (await count('.plan-kept')) === 1, 30_000);
  await press('Back to Branches');
  await until('the branches again', async () => /You kept a plan/.test(await text('.plan-entry')));
  await press('Go On With the Plan');
  await until('the kept plan', async () => (await count('.plan-kept')) === 1 && (await chosen('asIs')));
  await press('Forget the Plan');
  await until('the preview of forgetting it', async () => (await count('.plan .change .change-steps li')) > 0);
  await click('.plan .change button.primary');
  await until('the plan to be forgotten', async () => (await count('.plan-kept')) === 0 && (await count('.plan .plan-option')) >= 2, 30_000);
  await press('Back to Branches');
  await until('the branches once more', async () => (await count('.rows .row')) >= 4);
  await tab('Versions');
  await until('the versions of the real program', async () => (await count('.use')) >= 4);
  await shot('workbench-real-versions-dark', SIZE);
  await tab('Environment');
  await until('the environment of the real program', async () => (await count('.env-form .field')) >= 4);
  await shot('workbench-real-environment-dark', SIZE);

  // ----- a stand-in with a server, pipelines that run and versions that are behind -----

  const standin = new StandIn({ now: Date.now() });
  api.workbench.useProgram(standin);
  await until('the invented project', async () => (await text('.wb-title h1')) === 'shop/checkout-service');
  await tab('Map');
  await until('the invented map', async () => (await count('.map-svg .node')) >= 10);
  assert.ok((await count('.edge.blocked')) >= 1, 'what cannot be reached is drawn as blocked');
  assert.match(await text('.wb-findings summary'), /1 thing will fail/);
  await shot('workbench-map-dark', SIZE);
  // The map by keyboard: the picture takes the focus, and an arrow picks what it reaches.
  await read(`doc.querySelector('.map-stage').focus()`);
  await tools.key('ArrowRight');
  await until('something picked on the map', async () => (await count('.node.sel')) === 1);
  assert.notEqual(await text('.map-readout h3'), 'This repository');
  // What is picked is named in full right below the picture, with the way to what is told about it.
  assert.equal(await text('.map-caption .caption-name'), await text('.map-readout h3'));
  assert.equal(await count('.map-caption .caption-more'), 1);
  await shot('workbench-map-picked-dark', SIZE);
  await tools.key('Escape');
  await until('nothing picked any more', async () => (await count('.node.sel')) === 0);
  assert.equal(await count('.map-caption .caption-rest'), 1, 'at rest the line says what the picture answers to');

  await tab('Versions');
  await until('the invented versions', async () => (await count('.use')) === 6);
  assert.match(await text('.wb-tab[aria-selected="true"] .wb-badge'), /1 behind/);
  await press('Take 1.6.0');
  await until('the preview', async () => (await count('.change .change-steps li')) > 0);
  assert.match(await text('.change h3'), /1\.6\.0/);
  assert.equal(await text('.change button.primary'), 'Change to 1.6.0', 'the button says what happens');
  assert.equal(standin.calls.some((call) => call.method === 'actions/run'), false, 'nothing was changed by looking');
  await shot('workbench-change-dark', SIZE);
  await click('.change button.primary');
  await until('the change to be made', async () => (await count('.change-done')) > 0);
  assert.equal(standin.calls.filter((call) => call.method === 'actions/run').length, 1);
  await until('the row to show the new version', async () => (await count('.use.outdated')) === 0);
  await shot('workbench-changed-dark', SIZE);

  // What replaces a published version asks for its name, and the button never has the focus.
  await press('Show Both Ways');
  assert.match(await text('.ways .way:first-child h4'), /new version/i, 'the safer way stands first');
  await press('Look at What It Would Do');
  await until('the dangerous preview', async () => (await count('.change[data-care="danger"]')) === 1);
  assert.equal(await read<string>(`doc.activeElement?.className ?? ''`), 'change-typed');
  // What cannot be taken back is decided with every step in sight, and the gentler way beside it.
  assert.equal(await read<boolean>(`doc.querySelector('.change .change-steps').hidden`), false, 'the steps are open');
  assert.ok((await count('.change .change-steps li')) >= 4);
  assert.equal(await count('.change .change-all'), 0, 'there is nothing to unfold');
  assert.equal(await text('.change .change-other'), 'Publish 2.8.1 Instead');
  assert.equal(await read<boolean>(`doc.querySelector('.change .danger-go').disabled`), true);
  await typeInto('.change-typed', '2.8');
  assert.equal(await read<boolean>(`doc.querySelector('.change .danger-go').disabled`), true);
  await shot('workbench-danger-dark', SIZE);
  await tools.key('Enter');
  await pause(300);
  assert.equal(standin.calls.filter((call) => call.method === 'actions/run').length, 1, 'Enter with the wrong name does nothing');
  await press('Cancel', '.change');

  // An action somebody else proposes, as a card in the chat does: the workbench shows the
  // usual preview at the part it belongs to, and nothing happens before its button.
  const runs = standin.calls.filter((call) => call.method === 'actions/run').length;
  assert.equal(await vscode.commands.executeCommand('codevello.previewAction', { kind: 'rm -rf', label: 'Go' }), false, 'what is no action of the workbench is not shown');
  assert.equal(await vscode.commands.executeCommand('codevello.previewAction', { kind: 'git.newTag', name: '2.8.1', label: 'Publish 2.8.1' }), true);
  await until('the proposed change in Branches', async () => (await text('.wb-tab[aria-selected="true"]')).startsWith('Branches') && /2\.8\.1/.test(await text('.change h3')));
  assert.equal(standin.calls.filter((call) => call.method === 'actions/run').length, runs, 'showing a proposal runs nothing');
  assert.deepEqual(Object.keys(standin.calls.filter((call) => call.method === 'actions/preview').pop()?.params ?? {}).sort(), ['cwd', 'kind', 'name'], 'the words of the button are no part of what is asked');
  await shot('workbench-proposed-dark', SIZE);
  await press('Cancel', '.change');

  // What one leaves is called off: the program is told, and the part asks again when one comes back.
  const asked = (): number => standin.calls.filter((call) => call.method === 'repo/versions').length;
  const before = asked();
  standin.set({ delay: 2500 });
  await click('.wb-side .icon-btn');
  await click('#wb-tab-versions');
  await until('the versions to be asked for', () => asked() > before);
  await click('#wb-tab-map');
  await until('the question to be called off', () => standin.calledOff.includes('repo/versions'), 10_000);
  standin.set({ delay: 0 });
  assert.equal(await count('.notice'), 0, 'being called off is said nowhere');
  await tab('Versions');
  await until('the versions after coming back', async () => (await count('.use')) === 6);

  // A pipeline is followed while the tab is in sight: the run fails without a press.
  await tab('Pipeline');
  await until('the running pipeline', async () => (await count('.job.running')) >= 1);
  assert.match(await text('.pipe-live'), /live/i);
  await shot('workbench-pipeline-dark', SIZE);
  await until('the run to fail by itself', async () => (await count('.job.failed')) >= 1, 40_000);
  await press('Why did it fail?');
  await until('the log', async () => (await count('.log-lines li')) > 5);
  assert.match(await text('.log-diagnosis'), /Most likely/);
  assert.ok((await count('.log-lines li.marked')) >= 1, 'the line it failed at is marked');
  await shot('workbench-log-dark', SIZE);

  // Signing in: the token goes to the host and is gone from the page at once.
  standin.set({ signedIn: false });
  await click('.wb-side .icon-btn');
  await until('signed out', async () => (await text('.wb-gitlab')) === 'Sign in to GitLab');
  await click('.wb-gitlab');
  await until('the sign-in', async () => (await count('.signin .rights li')) >= 5);
  assert.equal(await read<string>(`doc.querySelector('.signin-token').type`), 'password');
  await shot('workbench-signin-dark', SIZE);
  await typeInto('.signin-token', 'glpat-invented-for-this-test');
  await press('Sign In', '.signin');
  await until('signed in', async () => (await text('.wb-gitlab')) === 'robin.example');
  assert.equal(await read<boolean>(`[...doc.querySelectorAll('input')].some((input) => input.value.includes('glpat-'))`), false, 'the token does not stay in the page');
  assert.deepEqual(standin.calls.filter((call) => call.method === 'gitlab/signIn').map((call) => Object.keys(call.params).sort()), [['cwd', 'host']], 'the stand-in keeps no token');
  assert.equal(standin.calls.find((call) => call.method === 'gitlab/signIn')?.params['host'], HOST);

  await click('.signin .icon-btn');
  await until('the sign-in to close', async () => (await count('.signin .rights li')) === 0);

  await tab('Branches');
  await until('the invented branches', async () => (await count('.path > li')) === 4);
  await shot('workbench-branches-dark', SIZE);
  for (const [name, look] of [['light', 'Default Light Modern'], ['hc-dark', 'Default High Contrast'], ['hc-light', 'Default High Contrast Light']] as const) {
    await theme(look);
    await tab('Branches');
    await shot(`workbench-branches-${name}`, SIZE);
    await tab('Map');
    await until('the map again', async () => (await count('.map-svg .node')) >= 10);
    await shot(`workbench-map-${name}`, SIZE);
  }
  await theme('Default Dark Modern');

  // The strip above the chat, opened from the title of the view.
  await vscode.commands.executeCommand('codevello.showOverview');
  await vscode.commands.executeCommand('codevello.focus');
  // The view is opened by the command; until its page is there, asking it is refused.
  await until('the strip', () => tools.readChat<string>(`doc.querySelector('.glance-name')?.textContent ?? ''`).then((name) => name.includes('retry-payments'), () => false));
  assert.equal(await tools.readChat<number>(`doc.querySelectorAll('.glance-path li').length`), 3);
  assert.equal(await tools.readChat<string>(`doc.querySelector('.glance-next button')?.textContent ?? ''`), 'Update from dev');
  // The workbench is named where the repository is shown, and offered in an empty chat.
  assert.equal(await tools.readChat<string>(`doc.querySelector('.glance-open')?.textContent ?? ''`), 'Workbench');
  assert.equal(await tools.readChat<number>(`doc.querySelectorAll('.welcome .tour-entry').length`), 1);
  assert.equal(await tools.readChat<boolean>(`doc.documentElement.scrollWidth <= win.innerWidth`), true, 'the strip does not make the view scroll sideways');
  await shot('workbench-strip-dark', { ...SIZE, sideBar: 300 });
  // What only concerns the chat, such as a cursor that moves, asks no server.
  await pause(1_500);
  const looks = (): number => standin.calls.filter((call) => call.method === 'gitlab/pipelines').length;
  const looked = looks();
  api.controller.settingsChanged();
  await pause(1_500);
  assert.equal(looks(), looked, 'the strip is not read again for a change of the chat alone');
  await vscode.commands.executeCommand('codevello.hideOverview');
  await until('the strip to go', () => tools.readChat<boolean>(`doc.querySelector('.glance')?.hidden !== false`));

  // In the pipeline file, a line above what is behind or moves; and none when switched off.
  const file = vscode.Uri.file(join(tools.project, PIPELINE_FILE));
  await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(file));
  api.lenses.again();
  const lenses = async (): Promise<string[]> => ((await vscode.commands.executeCommand<vscode.CodeLens[]>('vscode.executeCodeLensProvider', file, 20)) ?? []).map((lens) => `${lens.range.start.line + 1}: ${lens.command?.title ?? ''}`);
  await until('the hints in the file', async () => (await lenses()).some((line) => /^5: .*Not pinned/.test(line)));
  await pause(600);
  await shot('workbench-lens-dark', SIZE);
  const settings = vscode.workspace.getConfiguration('codevello');
  await settings.update('versionHints', false, vscode.ConfigurationTarget.Global);
  await until('no hints with the setting off', async () => (await lenses()).length === 0);
  await settings.update('versionHints', undefined, vscode.ConfigurationTarget.Global);

  // An older program: every part says so calmly, and nothing breaks.
  api.workbench.useProgram(new StandIn({ missing: ['repo', 'git', 'gitlab', 'actions'] }));
  await vscode.commands.executeCommand('codevello.openWorkbench', 'pipeline');
  await until('the notice about the older program', async () => /older than this page/.test(await text('.notice')));
  await shot('workbench-older-program-dark', SIZE);
  console.log('  ok  workbench');
}
