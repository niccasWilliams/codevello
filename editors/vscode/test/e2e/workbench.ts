// The workbench in the editor: first with the program itself on a small repository made
// here, then with a stand-in that answers as a program with a GitLab server would. Nothing
// leaves the machine: the stand-in is part of this test and speaks to nobody.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import * as vscode from 'vscode';
import type { TestApi } from '../../src/extension';
import type { Program } from '../../src/workbench/desk';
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
  /** Puts the pointer down on an element of the workbench page and leaves it there. */
  readonly hold: (selector: string) => Promise<unknown>;
  /** Lets the pointer go where it was put down. */
  readonly release: () => Promise<unknown>;
  /** What an expression yields in the workbench page, with `doc` and `win` naming it. */
  readonly read: <T>(expression: string) => Promise<T>;
  /** The same while the window is as large as a picture of `size` is taken at. */
  readonly sized: <T>(size: { width: number; height: number; scale: number; sideBar?: number }, expression: string) => Promise<T>;
  /** The same in the chat view. */
  readonly readChat: <T>(expression: string) => Promise<T>;
}

const SIZE = { width: 1280, height: 860, scale: 2, withoutTitle: true };
/** The window as somebody has it at work: not large, with the chat open in the side bar. */
const BESIDE = { width: 1280, height: 800, scale: 1, sideBar: 300 };
/** The whole window as somebody has it open, with the side bar beside the tab. */
const WIDE = { width: 1280, height: 800, scale: 2, sideBar: 300 };
/** The themes beside the dark one that pictures are taken in. */
const OTHER_LOOKS = [['light', 'Default Light Modern'], ['hc-dark', 'Default High Contrast'], ['hc-light', 'Default High Contrast Light']] as const;
/** For an expression in the page: on how many lines the elements in sight that match stand. */
const LINES = `const lines = (at) => [...doc.querySelectorAll(at)].filter((el) => el.getClientRects().length > 0).map((el) => el.getBoundingClientRect().top + el.getBoundingClientRect().height / 2).sort((a, b) => a - b).reduce((count, y, index, all) => count + (index === 0 || y - all[index - 1] > 10 ? 1 : 0), 0);`;
const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));
const quoted = (text: string): string => JSON.stringify(text);

export async function workbench(api: TestApi, tools: Tools): Promise<void> {
  const { until, shot, theme, click, read, sized } = tools;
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
  /**
   * Shows the map as the graph of every connection, which most steps below move around in.
   * The picture that tells it, works or lines, is what the map opens with.
   */
  const graph = (): Promise<boolean> => read<boolean>(`(() => { const hit = [...doc.querySelectorAll('.map-tools [role="radio"]')].find((el) => el.textContent.trim() === 'Graph'); if (hit && hit.getAttribute('aria-checked') !== 'true') { hit.click(); } return hit != null; })()`);
  const tab = async (name: string): Promise<void> => {
    // A tab may carry a count behind its name.
    await click(`#wb-tab-${name.toLowerCase()}`);
    await until(`the part ${name}`, async () => (await text('.wb-tab[aria-selected="true"]')).startsWith(name));
  };
  /** What is in sight, once more in each other theme. Only pictures: a person looks at them. */
  const inEveryLook = async (name: string): Promise<void> => {
    for (const [short, look] of OTHER_LOOKS) {
      await theme(look);
      await shot(`${name}-${short}`, SIZE);
    }
    await theme('Default Dark Modern');
  };
  /** A part with the chat open beside it, dark and light. Only pictures: a run without them skips this. */
  const besideTheChat = async (name: string): Promise<void> => {
    if (process.env['CODEVELLO_E2E_SHOTS'] === undefined) {
      return;
    }
    await vscode.commands.executeCommand('codevello.focus');
    await read<number>(`doc.querySelector('.wb-panel').scrollTop = 0`);
    await shot(`${name}-beside-dark`, BESIDE);
    await theme('Default Light Modern');
    await shot(`${name}-beside-light`, BESIDE);
    await theme('Default Dark Modern');
    await vscode.commands.executeCommand('workbench.action.closeSidebar');
    await vscode.commands.executeCommand('workbench.action.focusActiveEditorGroup');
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
  // The real program says which job has to do with what: the works are drawn from that.
  await until('the works of the real program', async () => (await count('.works .wk-job')) >= 4, 60_000);
  await until('the hints of the program that runs now', async () => (await hints()) > 0, 15_000);
  assert.equal(await count('.wb-tab'), 6);
  assert.match(await text('.wb-tab[aria-selected="true"]'), /^Map/);
  assert.equal(await count('.notice'), 0, await text('.notice'));
  await shot('workbench-real-map-dark', SIZE);
  await tab('Pipeline');
  await until('the written pipeline of the real program', async () => (await count('.pl-job')) >= 5);
  // The stages come first. What could not be read is one line under them, which opens.
  assert.equal(await count('.pipeline-part .part-head'), 0, 'no heading stands between the tabs and the stages');
  assert.match(await text('.pl-more-fold'), /^2 included files could not be read$/);
  assert.ok(await read<boolean>(`(doc.querySelector('.pl-board').compareDocumentPosition(doc.querySelector('.pl-more')) & 4) !== 0`), 'what the file says stands under the stages');
  assert.equal(await count('.pl-more .finding'), 0);
  await click('.pl-more-fold');
  await until('what could not be read', async () => (await count('.pl-more .finding')) === 2);
  await click('.pl-more-fold');
  await until('the line to fold again', async () => (await count('.pl-more .finding')) === 0);
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.pl-stage h3')].map((el) => el.textContent)`), ['build', 'test', 'package', 'deploy']);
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
  // The real program compares the checkout with its server. This one has none, and says so.
  await until('the comparison of the real program', async () => /no server yet/.test(await text('.sync-top')));
  assert.equal(await count('.sync-row, .sync-fold'), 0);
  assert.equal(await text('#wb-tab-branches .wb-badge'), '');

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
  // The program says what the files name around the jobs, and the page draws it as a picture:
  // the jobs within reach, and the rules to answer, since nobody said anything here yet.
  await until('the environment of the real program', async () => (await count('.reach .reach-jobs')) === 1 && (await count('.env-form .field')) >= 4);
  assert.match(await text('.reach-jobs .reach-name'), /^\d+ jobs?$/);
  assert.match(await text('.environment-part .tab-said'), /Nobody said yet what the jobs of this repository can reach\./);
  await shot('workbench-real-environment-dark', SIZE);
  await besideTheChat('workbench-real-environment');
  await tab('Template');
  await until('the template of the real program', async () => (await count('.template-part .tab-said')) === 1);
  await besideTheChat('workbench-real-template');

  // ----- a stand-in with a server, pipelines that run and versions that are behind -----

  const standin = new StandIn({ now: Date.now() });
  api.workbench.useProgram(standin);
  await until('the invented project', async () => (await text('.wb-title h1')) === 'shop/checkout-service');
  await tab('Map');
  // The map opens as works with a warehouse: jobs on the belt, images in the registry they stand in.
  await until('the invented works', async () => (await count('.works .wk-job')) >= 8);
  assert.equal(await count('.works .wk-crate.built'), 1, 'the image that is built here stands in its warehouse');
  assert.ok((await count('.works .wk-crate.blocked')) >= 1, 'what cannot be reached stands behind the border');
  assert.equal(await count('.works .wk-border'), 1);
  assert.match(await text('.wb-findings summary'), /1 thing will fail/);
  // The works are seen at a glance: all of them in their frame, nothing to scroll there, and the
  // frame ends inside the window. Their words stay readable however small the boxes are shown.
  const fitted = (): Promise<{ over: number; zoom: number; below: number; words: number }> =>
    read(
      `(() => { const scene = doc.querySelector('.scene.fits'); const zoom = Number(win.getComputedStyle(scene).getPropertyValue('--z')); const words = [...scene.querySelectorAll('.wk-name, .wk-sub, .wk-label strong, .wk-label span, .wk-mark, .wk-fold, .wk-tab')].filter((el) => el.getClientRects().length > 0 && el.textContent.trim() !== '').map((el) => parseFloat(win.getComputedStyle(el).fontSize) * zoom); return { over: Math.max(scene.scrollWidth - scene.clientWidth, scene.scrollHeight - scene.clientHeight), zoom, below: scene.getBoundingClientRect().bottom - doc.querySelector('.wb-panel').getBoundingClientRect().bottom, words: Math.min(...words) }; })()`,
    );
  const atFirst = await until('the works fitted into their room', async () => {
    const now = await fitted();
    // In a window as low as some screens leave it, they are as small as words allow and are scrolled.
    const low = (await read<number>('win.innerHeight')) < 700;
    return (now.over <= 1 && now.below <= 0) || (low && now.zoom === 0.75) ? now : undefined;
  });
  assert.ok(atFirst !== undefined && atFirst.zoom >= 0.75, `the works are shown at ${atFirst?.zoom ?? 0}`);
  assert.ok(atFirst.words >= 10.99, `the smallest words are ${atFirst.words} pixels`);
  // At rest only the main way is strong: what the image is built on, the build, and the two deliveries.
  assert.equal(await count('.works .wk-wires:not(.over) .wk-wire.main'), 4);
  assert.ok((await count('.works .wk-wires:not(.over) .wk-wire:not(.main)')) >= 8, 'every other way is there, stepped back');
  // The mark of what is blocked shows its sign, and no way leads from a plan to where it runs.
  assert.ok((await count('.works .wk-crate.blocked .wk-mark svg')) >= 1);
  assert.equal(await text('.works [data-id="job:plan:test"] .wk-sub'), 'plans for test');
  await shot('workbench-works-dark', SIZE);
  // Larger by the button below the picture, and fitted again.
  await click('.scene-zoom button[aria-label="Zoom in"]');
  await until('the works shown larger', async () => (await fitted()).zoom > atFirst.zoom + 0.05);
  await click('.scene-zoom button[aria-label="Show everything"]');
  await until('the works fitted again', async () => Math.abs((await fitted()).zoom - atFirst.zoom) < 0.01);
  // By keyboard: the picture takes the focus, an arrow picks a part, and only its way stays.
  await read(`doc.querySelector('.scene').focus()`);
  await tools.key('ArrowRight');
  await until('something picked in the works', async () => (await count('.wk-box.sel')) === 1);
  assert.notEqual(await text('.map-readout h3'), 'This repository');
  assert.equal(await count('.map-story .story-said'), 1, 'what is picked is explained in a sentence above the picture');
  await tools.key('Escape');
  await until('nothing picked in the works', async () => (await count('.wk-box.sel')) === 0);
  // A question the data can answer picks the part that answers it.
  await press('How is our image made?', '.map-story');
  await until('the way of the image', async () => (await count('.wk-box.on')) >= 3 && (await count('.wk-wire.on')) >= 2);
  assert.match(await text('.map-story .story-said'), /The job build-image builds this image/);
  await shot('workbench-works-picked-dark', SIZE);
  await press('Show Everything', '.map-story');
  await until('everything again', async () => (await count('.works.has-focus')) === 0);
  // A plan is no delivery: picked, it says so, and its stack is lit with it.
  await read(`(doc.querySelector('.works [data-id="job:plan:test"]').click(), true)`);
  await until('the plan picked', async () => /delivers nothing/.test(await text('.map-story .story-said')));
  assert.ok((await count('.works .kind-stack.on')) >= 1, 'the stack it plans for is lit with it');
  await press('Show Everything', '.map-story');
  await until('everything once more', async () => (await count('.works.has-focus')) === 0);
  // A whole folder is drawn as lines: one for every shared part, through the repositories that use it.
  await press('Whole folder', '.map-tools');
  await until('the lines of the folder', async () => (await count('.lines .ln-row')) >= 5 && (await count('.lines .ln-stop')) >= 10);
  await shot('workbench-lines-dark', SIZE);
  await press('This repository', '.map-tools');
  await until('the works again', async () => (await count('.works .wk-job')) >= 8);

  // The graph of every connection is one of the ways to look at the same map.
  await until('the invented map', async () => (await graph()) && (await count('.map-svg .node')) >= 10);
  assert.ok((await count('.edge.blocked')) >= 1, 'what cannot be reached is drawn as blocked');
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

  // ----- the page looks again at moments nobody chose: a file was saved, the window came back -----

  const calls = (method: string): number => standin.calls.filter((call) => call.method === method).length;
  /** Has the page look again, and waits until what it asked for was answered and drawn. */
  const lookAgain = async (...methods: string[]): Promise<void> => {
    const before = methods.map(calls);
    api.workbench.stale();
    await until(`the page to ask again for ${methods.join(', ')}`, () => methods.every((method, at) => calls(method) > (before[at] ?? 0)));
    await pause(500);
  };
  // With the same facts, no element is made anew: the focus stays, and so does a change that
  // was begun from the notes above the parts.
  await click('.wb-findings summary');
  await press('Change to 1.6.0', '.wb-notes');
  await until('the preview in the notes', async () => (await count('.wb-notes .change .change-steps li')) > 0);
  const KEPT = '.wb-tab, .wb-gitlab, .wb-side .icon-btn, .wb-findings summary, .wb-notes .change, .wb-notes .change button, .wb-panel button, .map-svg .node';
  const kept = (): Promise<number> => read<number>(`[...doc.querySelectorAll(${quoted(KEPT)})].filter((el) => el.e2eKept === true && el.isConnected).length`);
  const marked = await read<number>(`(() => { const all = [...doc.querySelectorAll(${quoted(KEPT)})]; all.forEach((el) => { el.e2eKept = true; }); return all.length; })()`);
  assert.ok(marked >= 20, `the frame, the notes and the map are there: ${marked}`);
  await read(`doc.querySelector('#wb-tab-map').focus()`);
  await lookAgain('repo/overview', 'gitlab/status', 'repo/map');
  assert.equal(await kept(), marked, 'a refresh with the same facts replaces nothing');
  assert.equal(await count(KEPT), marked, 'and adds nothing');
  assert.equal(await read<string>(`doc.activeElement?.id ?? ''`), 'wb-tab-map', 'the focus stays where it was');
  assert.equal(await read<boolean>(`doc.querySelector('.wb-findings').open`), true, 'the notes stay open');
  await press('Cancel', '.wb-notes .change');
  await click('.wb-findings summary');

  // ----- the program that answers changes while it is still asked -----

  // Another program takes the place of one that still owes its answers. What the page shows
  // afterwards is said by the new one, the head included: what the one before still owed is
  // neither waited for nor taken for news.
  await read(`(() => { win.addEventListener('message', (event) => { if (event.data?.type === 'state') { win.e2eState = event.data.state; } }); return true; })()`);
  const owed = ['repo/overview', 'gitlab/status', 'repo/map'];
  const owedBefore = owed.map(calls);
  standin.set({ delay: 4000 });
  api.workbench.stale();
  await until('the page to ask the program that is about to be replaced', () => owed.every((method, at) => calls(method) > (owedBefore[at] ?? 0)));
  api.workbench.useProgram(new StandIn({ now: Date.now(), signedIn: false }));
  standin.set({ delay: 0 });
  // Soon, and not when the window happens to come to the front again half a minute later.
  await until('the head as the new program says it', async () => (await text('.wb-gitlab')) === 'Sign in to GitLab', 10_000);
  await until('the map of the new program', async () => (await graph()) && (await count('.map-svg .node')) >= 10 && (await count('.wb-panel .state.busy')) === 0);

  // The program ends in the middle of its answers and is started again, as after a crash, an
  // update or a changed setting. The page hears of it as it does then: the state says that the
  // program is gone, what was still asked ends as stopped, and the state says that it is back.
  // Whatever waited is asked again by itself: the head, the map, and what was being opened in it.
  let held: { readonly method: string; readonly end: () => void }[] | undefined;
  const ending: Program = {
    call: (method, params, calledOff) => {
      const waiting = held;
      if (waiting === undefined) {
        return standin.call(method, params, calledOff);
      }
      return new Promise((_, failed) => waiting.push({ method, end: () => failed(Object.assign(new Error('The agent ended.'), { name: 'ConnectionClosed' })) }));
    },
  };
  const isHeld = (...methods: string[]): boolean => methods.every((method) => held?.some((one) => one.method === method) === true);
  api.workbench.useProgram(ending);
  await until('the head of the program that is put back', async () => (await text('.wb-gitlab')) === 'robin.example');
  const stack = '.map-svg .node.kind-stack.prod';
  await until('the stack of the checkout service', async () => (await count(stack)) >= 1 && (await count('.wb-panel .state.busy')) === 0);
  // In a low window the graph begins at what is read first, and the stack stands below its edge.
  await click('.map-tools button[aria-label="Show everything"]');
  await until('the stack in the frame', () => read<boolean>(`(() => { const [box, frame] = [doc.querySelector('${stack}'), doc.querySelector('.map-svg')].map((el) => el.getBoundingClientRect()); return box.top >= frame.top && box.bottom <= frame.bottom; })()`));
  await click(stack);
  await until('the stack to be picked before the program ends', async () => (await text('.map-caption .caption-name')) === 'infra');
  held = [];
  api.workbench.stale();
  await until('the page to ask for its head and its map', () => isHeld(...owed));
  await press('Look Inside', '.map-caption');
  await until('the page to ask for the inside of the stack', () => isHeld('repo/terraform'));
  const state = await read<Record<string, unknown>>('win.e2eState');
  assert.equal(state['usable'], true);
  const tell = (now: Record<string, unknown>): Promise<boolean> => read<boolean>(`(win.dispatchEvent(new win.MessageEvent('message', { data: { type: 'state', state: ${JSON.stringify(now)} } })), true)`);
  await tell({ ...state, usable: false, why: 'Codevello is starting\u2026' });
  const unanswered = held;
  held = undefined;
  for (const one of unanswered) {
    one.end();
  }
  await until('the page to say that the program is starting', async () => (await count('.wb-unusable')) === 1);
  await tell(state);
  await until('the inside of the stack once the program is back', async () => (await count('.district')) >= 3);
  await until('the head once the program is back', async () => (await text('.wb-title h1')) === 'shop/checkout-service' && (await text('.wb-gitlab')) === 'robin.example');
  assert.equal(await count('.wb-panel .state.busy'), 0, 'nothing is left waiting for a program that is back');
  await read(`doc.querySelector('.district button').focus()`);
  await tools.key('Escape');
  await until('the map once the program is back', async () => (await count('.inside-crumbs')) === 0 && (await graph()) && (await count('.map-svg .node')) >= 10);
  await read(`doc.querySelector('.map-stage').focus()`);
  await tools.key('Escape');
  await until('nothing picked after the program came back', async () => (await count('.node.sel')) === 0);

  // A press takes its time. A refresh that arrives while the pointer is down must not cost
  // the click: the press ends on the element it began on. In every part.
  const heldAcross = async (what: string, find: string | (() => Promise<string>), method: string): Promise<void> => {
    // The part has come to rest: what it draws from here on is drawn because of the refresh.
    await pause(600);
    // The program takes its time, so that its answers come when the pointer is down.
    standin.set({ delay: 2000 });
    const before = calls(method);
    api.workbench.stale();
    await until(`the page to ask again under ${what}`, () => calls(method) > before);
    const selector = typeof find === 'string' ? find : await find();
    // Counted at the page and not at the element: the click has to reach whatever is there then.
    await read(
      `(() => { win.e2ePressed = 0; win.e2eSelector = ${quoted(selector)};
        if (win.e2eAnswers === undefined) { win.e2eAnswers = 0; win.addEventListener('message', (event) => { if (event.data?.type === 'answer') { win.e2eAnswers += 1; } });
          doc.addEventListener('click', (event) => { if (event.target.closest(win.e2eSelector) !== null) { win.e2ePressed += 1; } }, true); } return true; })()`,
    );
    await tools.hold(selector);
    const answered = await read<number>('win.e2eAnswers');
    await until(`answers to arrive while the pointer is down on ${what}`, async () => (await read<number>('win.e2eAnswers')) > answered, 10_000);
    await pause(150);
    await tools.release();
    standin.set({ delay: 0 });
    await until(`the press on ${what} to count`, async () => (await read<number>('win.e2ePressed')) === 1, 5_000);
    // What was held back is drawn now; nothing is left waiting.
    await pause(400);
  };
  /** Marks the first thing to press in the part that has these words, by text or by name. */
  const mark = async (words: string): Promise<string> => {
    assert.ok(
      await until(`something called ${words}`, () =>
        read<boolean>(
          `(() => { doc.querySelectorAll('[data-e2e]').forEach((el) => el.removeAttribute('data-e2e')); const hit = [...doc.querySelectorAll('.wb-panel button')].find((el) => (el.textContent.trim() === ${quoted(words)} || el.getAttribute('aria-label') === ${quoted(words)}) && !el.disabled && el.getClientRects().length > 0); if (hit) { hit.setAttribute('data-e2e', 'hit'); hit.scrollIntoView({ block: 'center' }); } return hit != null; })()`,
        ),
      ),
    );
    await pause(150);
    return '[data-e2e="hit"]';
  };
  await heldAcross('a tab', '#wb-tab-branches', 'repo/overview');
  await until('the part Branches after a press that a refresh crossed', async () => (await text('.wb-tab[aria-selected="true"]')).startsWith('Branches'));
  await until('the invented branches under the pointer', async () => (await count('.path > li')) === 4);
  await heldAcross('New Branch', () => mark('New Branch'), 'git/status');
  await until('the form for a new branch', async () => (await count('.branch-form input[type="text"]')) === 1);
  await press('Cancel', '.branch-form');
  await tab('Versions');
  await until('the invented versions under the pointer', async () => (await count('.use')) === 11);
  await heldAcross('a filter of the versions', () => mark('Worth a look (7)'), 'repo/versions');
  await until('the versions worth a look', async () => (await count('.use')) === 7);
  await click(await mark('All (11)'));
  await tab('Pipeline');
  await until('the invented pipeline under the pointer', async () => (await count('.pl-job')) >= 5);
  await heldAcross('the choice of a run', '.pl-run', 'repo/pipeline');
  await until('the runs to choose from', async () => (await count('.menu .menu-item')) >= 2);
  await tools.key('Escape');
  await tab('Template');
  await until('the invented distance under the pointer', async () => (await count('.tick-row')) >= 4);
  const ticked = await read<string>(`doc.querySelector('.tick-row').getAttribute('aria-checked')`);
  await heldAcross('a difference', '.tick-row', 'repo/template');
  await until('the tick to change', async () => (await read<string>(`doc.querySelector('.tick-row').getAttribute('aria-checked')`)) !== ticked);
  await click('.tick-row');
  await tab('Environment');
  // What fails stands first, with the one change that settles it; behind the border lies what jobs do not reach.
  await until('the invented environment', async () => (await count('.reach-outside .reach-place')) >= 1 && (await count('.env-form .field')) >= 4);
  assert.match(await text('.environment-part .tab-said'), /1 job cannot get its image here\./);
  assert.match(await text('.reach-outside'), /Behind the border[\s\S]*docker\.io[\s\S]*python:3\.12/i);
  assert.match(await text('.reach-inside'), /registry\.example\.com/);
  assert.equal(await text('.tab-attention .primary'), 'Use registry.example.com/docker/python:3.12');
  // Of a variable there is its name and who uses it, and nothing else.
  assert.match(await text('#env-needs'), /DEPLOY_TOKEN\s*used by deploy-dev/);
  await besideTheChat('workbench-environment');
  // The rules are answered already, so they are folded away. Unfolded, they are no second main thing to do.
  assert.equal(await read<boolean>(`doc.querySelector('#env-rules').open`), false);
  await click('#env-rules > summary');
  await until('the rules to unfold', () => read<boolean>(`doc.querySelector('#env-rules').open`));
  assert.equal(await read<number>(`[...doc.querySelectorAll('.environment-part button.primary')].filter((el) => el.getClientRects().length > 0).length`), 1, 'one main thing to do');
  // Answers that are being given are not read again under one's hands; the frame around them is.
  await heldAcross('an answer about the environment', () => mark('Through a proxy'), 'repo/overview');
  await until('the answer to be taken', () => read<boolean>(`[...doc.querySelectorAll('.env-form [role="radio"]')].some((el) => el.textContent.trim() === 'Through a proxy' && el.getAttribute('aria-checked') === 'true')`));
  await tab('Map');
  await until('the invented map after the presses', async () => (await graph()) && (await count('.map-svg .node')) >= 10);
  await heldAcross('a button of the map', () => mark('Zoom in'), 'repo/map');

  // ----- Terraform: on the map, one step further in, and with a plan laid over it -----

  await until('the stack of the checkout service on the map', async () => (await count(stack)) >= 1);
  assert.ok((await count('.map-svg .node.kind-module')) >= 2, 'the modules it calls are drawn');
  assert.ok((await count('.map-svg .node.kind-stack.guessed')) >= 1, 'a stack that is only guessed looks guessed');
  await click(stack);
  await until('the stack to be picked', async () => (await text('.map-caption .caption-name')) === 'infra');
  await shot('workbench-terraform-map-dark', SIZE);
  await press('Look Inside', '.map-caption');
  await until('the inside of the stack', async () => (await count('.district')) >= 3);
  assert.match(await text('.inside-crumbs'), /Map.*shop\/checkout-service.*infra/);
  assert.match(await text('.inside-explain'), /Terraform is run in this folder\. It looks after 45 resources/, 'somebody new to it is told what a stack is');
  assert.ok((await count('.env-chip')) >= 3, 'the environments are told apart');
  await shot('workbench-terraform-stack-dark', SIZE);
  // By keyboard: Enter goes into the group in focus, Escape comes back out, step by step.
  await read(`doc.querySelector('.district button').focus()`);
  await tools.key('Enter');
  await until('the resources of a group by name', async () => (await count('.res.tile')) >= 5);
  await shot('workbench-terraform-group-dark', SIZE);
  await tools.key('Escape');
  await until('the stack again', async () => (await count('.district')) >= 3);
  await tools.key('Escape');
  await until('the map again after Escape', async () => (await count('.inside-crumbs')) === 0 && (await count(stack)) >= 1);

  // Into the same stack again, and a file is saved while it is being read: the answer to the
  // second question says what was drawn the last time, and is drawn all the same.
  // The line below the picture names what the pointer rests on before what is picked, and the
  // pointer is still where the button into the stack was: it is put where nothing answers to it.
  await click('.wb-title h1');
  await until('the stack to be picked still', async () => (await text('.map-caption .caption-name')) === 'infra');
  // The page forgets the Terraform it knew, and has drawn whatever comes of that.
  api.workbench.stale();
  await pause(600);
  standin.set({ delay: 1500 });
  const askedBefore = calls('repo/terraform');
  await press('Look Inside', '.map-caption');
  await until('the page to ask for the inside again', () => calls('repo/terraform') > askedBefore);
  api.workbench.stale();
  await until('the page to ask once more', () => calls('repo/terraform') > askedBefore + 1);
  standin.set({ delay: 0 });
  await until('the inside of the stack across a refresh', async () => (await count('.district')) >= 3, 10_000);
  assert.equal(await read<boolean>(`doc.activeElement?.closest('.inside') != null`), true, 'the keys go on inside');
  await tools.key('Escape');
  await until('the map after the second look inside', async () => (await count('.inside-crumbs')) === 0 && (await count(stack)) >= 1);

  // A plan of a merge request over the map. Nothing of it is a value, and nothing is applied.
  await click('.map-plan');
  await until('the plans to choose from', async () => (await count('.menu .menu-item')) >= 2);
  await click('.menu .menu-item');
  await until('the plan over the map', async () => (await count('.map-over')) === 1 && (await count('.map-svg .node .node-plan')) >= 1, 20_000);
  assert.match(await text('.map-over'), /would lose data/);
  assert.match(await text('.map-over'), /not the one checked out here/, 'a plan of another commit says so');
  assert.match(await text('.map-over'), /only the numbers|Not all of it could be read/, 'what could not be read is said');
  // The strip is one line above the picture; the plans and the notes are a press away, and a
  // name in a note is set as a name, not between the marks that say so.
  assert.equal(await count('.map-over .over-fold:not([open])'), 1, 'the lines of the plans are folded');
  assert.ok((await count('.map-over .over-plans > li')) >= 2, 'every plan has a line');
  assert.ok((await count('.map-over .over-notes code')) >= 1, 'a name in a note is set as one');
  assert.doesNotMatch(await text('.map-over'), /`/);
  assert.ok((await read<number>(`doc.querySelector('.map-over').getBoundingClientRect().height`)) < 120, 'the strip leaves the room to the map');
  await shot('workbench-terraform-plan-map-dark', SIZE);
  await inEveryLook('workbench-terraform-plan-map');
  await press('Read the Plan', '.map-over');
  await until('the plan in the pipeline part', async () => (await text('.wb-tab[aria-selected="true"]')).startsWith('Pipeline') && (await count('.planned .plan-card')) >= 3, 20_000);
  assert.match(await text('.planned .plan-sentence'), /Would create 3, change 6, replace 4, delete 2 and let go of 1 resources\./);
  assert.match(await text('.planned'), /forces the replacement/);
  assert.match(await text('.planned'), /Codevello never applies/);
  assert.equal(await read<boolean>(`/Nothing changes/.test(doc.querySelector('.planned').textContent)`), false, 'a plan that is only numbers is never called empty');
  assert.equal(standin.calls.some((call) => call.method === 'actions/run' && /apply/.test(JSON.stringify(call.params))), false);
  await shot('workbench-plan-dark', SIZE);
  await inEveryLook('workbench-plan');
  await tab('Map');
  await until('the map with the plan still over it', async () => (await count('.map-over')) === 1);
  await press('Take Off', '.map-over');
  await until('the plan to be taken off', async () => (await count('.map-over:not([hidden]) *')) === 0);

  await tab('Versions');
  await until('the invented versions', async () => (await count('.use')) === 11);
  // Modules and providers of Terraform stand among the versions, and count like the others.
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.block[data-kind]')].map((el) => el.dataset.kind).filter((kind) => kind === 'module' || kind === 'provider')`), ['module', 'provider']);
  assert.match(await text('.wb-tab[aria-selected="true"] .wb-badge'), /3 behind/);
  await press('Take 1.6.0');
  await until('the preview', async () => (await count('.change .change-steps li')) > 0);
  assert.match(await text('.change h3'), /1\.6\.0/);
  assert.equal(await text('.change button.primary'), 'Change to 1.6.0', 'the button says what happens');
  assert.equal(standin.calls.some((call) => call.method === 'actions/run'), false, 'nothing was changed by looking');
  await shot('workbench-change-dark', SIZE);
  await click('.change button.primary');
  await until('the change to be made', async () => (await count('.change-done')) > 0);
  assert.equal(standin.calls.filter((call) => call.method === 'actions/run').length, 1);
  await until('the row to show the new version', async () => (await count('.use.outdated')) === 2);
  assert.match(await text('.wb-tab[aria-selected="true"] .wb-badge'), /2 behind/, 'what is left behind is of Terraform');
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
  await until('the versions after coming back', async () => (await count('.use')) === 11);

  // A pipeline is followed while the tab is in sight. The run was looked at above already,
  // so it starts once more, and stays as it is until the steps below have seen it run.
  standin.set({ looks: 0, holds: true });
  await tab('Pipeline');
  await until('the running pipeline', async () => (await count('.pl-job.running')) >= 1);
  // The plan that was read above is closed, so that the run itself is in sight.
  if ((await count('.planned .planned-head')) > 0) {
    await click('.planned .planned-head .icon-btn');
    await until('the plan to close', async () => (await count('.planned .planned-head')) === 0);
  }
  assert.match(await text('.pl-head .pl-live'), /live/i);
  assert.match(await text('.pl-looked-words'), /^Looked/, 'when the server was asked last is in sight');
  assert.match(await text('.pl-facts'), /Robin Example/, 'who started the run');
  // Jobs that wait for a press are named above the stages, and each of them says so itself.
  assert.match(await text('.pl-waits'), /2 jobs wait for you/);
  assert.equal(await count('.pl-job.manual > .pl-job-act'), 2);
  assert.match(await text('.pl-job.created .pl-job-why'), /Waits for the stage/, 'a job that has not run says what is in its way');
  assert.equal(await count('.pl-job.manual .pl-job-why'), 0, 'a job that waits for a press says so once, in the word for its state');
  // What the stand-in says of the file has taken the place of what the real program said.
  assert.match(await text('.pl-more-fold'), /^1 thing will fail in the file$/);
  assert.equal(await count('.pl-more .finding'), 1, 'what will fail is open without a press');
  // In a window as somebody has it open, the run is two lines and every stage is in sight
  // with its first job, without scrolling.
  const stagesAtFirst = await sized<{ lines: number; stages: boolean[]; scrolled: number }>(
    WIDE,
    `(() => { ${LINES} const panel = doc.querySelector('.wb-panel'); const bottom = panel.getBoundingClientRect().bottom; const within = (el) => el.getBoundingClientRect().bottom <= bottom; return { lines: lines('.pl-head button'), stages: [...doc.querySelectorAll('.pl-stage')].map((stage) => within(stage.querySelector('header')) && within(stage.querySelector('.pl-job'))), scrolled: panel.scrollTop }; })()`,
  );
  assert.deepEqual(stagesAtFirst, { lines: 2, stages: [true, true, true, true, true], scrolled: 0 });
  await shot('workbench-pipeline-dark', WIDE);

  // The log of a job that still runs is followed: lines arrive without a press.
  await click('[data-key="job:test/unit"]');
  await until('the log of the running job', async () => (await count('.pl-log-body .pl-line')) > 5);
  assert.match(await text('.pl-log-bar .pl-live'), /following/i);
  const size = await text('.pl-log-size');
  await until('lines that arrive by themselves', async () => (await text('.pl-log-size')) !== size, 20_000);
  // With a job open the room is its log's: the run is one line, the jobs a narrow list beside
  // it, and the log is what scrolls. A tab too narrow for two columns stacks them instead.
  const fits = await sized<{ page: number[]; panel: number[]; head: number; log: number[]; side: number[]; left: number }>(
    WIDE,
    `(() => { ${LINES} const box = (at) => doc.querySelector(at).getBoundingClientRect(); const panel = doc.querySelector('.wb-panel'); return { page: [doc.scrollingElement.scrollHeight, win.innerHeight], panel: [panel.scrollHeight, panel.clientHeight, box('.wb-panel').bottom], head: lines('.pl-head button'), log: [box('.pl-log-body').height, box('.pl-log-body').bottom], side: [doc.querySelector('.pl-side').scrollHeight, doc.querySelector('.pl-side').clientHeight], left: box('.pl-left').width }; })()`,
  );
  const said = JSON.stringify(fits);
  assert.ok((fits.page[0] ?? 0) <= (fits.page[1] ?? 0) + 1, `the page does not scroll: ${said}`);
  assert.ok((fits.panel[0] ?? 0) <= (fits.panel[1] ?? 0) + 1, `nor does the tab: ${said}`);
  assert.ok((fits.side[0] ?? 0) <= (fits.side[1] ?? 0) + 1, `nor the job beside the stages: ${said}`);
  assert.equal(fits.head, 1, `the run is one line: ${said}`);
  assert.ok(fits.left <= 240, `the jobs are a narrow list: ${said}`);
  assert.ok((fits.log[0] ?? 0) >= 300 && (fits.log[1] ?? 0) <= (fits.panel[2] ?? 0), `the log has the room that is left: ${said}`);
  await shot('workbench-log-live-dark', WIDE);

  // Somebody else starts a pipeline. With a job open it is told, and what is read stays.
  const lists = calls('gitlab/pipelines');
  standin.set({ newRun: true });
  await until('the new run to be told without a press', async () => (await count('.pl-news')) === 1, 45_000);
  assert.ok(calls('gitlab/pipelines') > lists, 'the list of runs is asked for by itself');
  assert.match(await text('.pl-news'), /New pipeline #8131 on dev/);
  await until('who started it', async () => /Sam Example.*started by hand/.test(await text('.pl-news')));
  assert.match(await text('.pl-run'), /#8124/, 'the run that is read stays in sight');
  assert.match(await text('.pl-side-head h3'), /unit/, 'and so does the job that is open');
  await read(`(() => { doc.querySelector('.pl-news').scrollIntoView({ block: 'center' }); return true; })()`);
  await shot('workbench-pipeline-news-dark', WIDE);
  await press('Show It', '.pl-news');
  await until('the new run', async () => /#8131/.test(await text('.pl-run')) && (await count('.pl-job.running')) >= 2);
  assert.equal(await count('.pl-news'), 0);
  assert.equal(await read<boolean>(`doc.querySelector('.pl-side').hidden`), true, 'what was open of the other run is closed');
  // A run that is gone from the server is left for the newest one there is.
  standin.set({ newRun: false });
  await click('[data-key="look"]');
  await until('the run from before', async () => /#8124/.test(await text('.pl-run')) && (await count('.pl-job.manual')) >= 2);
  // Whoever looks at the newest run and has nothing open is taken along to a newer one.
  const follows = calls('gitlab/pipelines');
  standin.set({ newRun: true });
  await until('the new run to be followed without a press', async () => /#8131/.test(await text('.pl-run')) && (await count('.pl-job.running')) >= 2, 45_000);
  assert.ok(calls('gitlab/pipelines') > follows, 'it was seen by asking again, by itself');
  assert.equal(await count('.pl-news'), 0, 'nothing has to be pressed, so nothing asks for it');
  standin.set({ newRun: false });
  await click('[data-key="look"]');
  await until('the run from before, once more', async () => /#8124/.test(await text('.pl-run')) && (await count('.pl-job.manual')) >= 2);

  // Starting a job by hand: the button is at the job, what it would do is shown first, and
  // nothing starts before the press there.
  const [previews, started] = [calls('actions/preview'), calls('actions/run')];
  await press('Start\u2026', '.pl-job.manual');
  await until('what starting the job would do', async () => (await count('.pl-side .change .change-steps li')) >= 1);
  assert.equal(calls('actions/preview'), previews + 1);
  assert.equal(standin.calls.filter((call) => call.method === 'actions/preview').at(-1)?.params['kind'], 'gitlab.runManualJob');
  assert.equal(calls('actions/run'), started, 'nothing is started before the press on what was shown');
  assert.match(await text('.pl-side-head h3'), /browser/);
  assert.equal(await count('.pl-side .pl-side-why'), 0, 'that it waits to be started is said once, by its state');
  // What starting would do is in sight at once, with the button that does it.
  const inSight = await sized<{ top: number; bottom: number; panel: number[]; scrolled: number[] }>(
    WIDE,
    `(() => { const panel = doc.querySelector('.wb-panel'); const hit = [...doc.querySelectorAll('.pl-side .change button')].find((el) => el.textContent.trim() === 'Start Job').getBoundingClientRect(); return { top: hit.top, bottom: hit.bottom, panel: [panel.getBoundingClientRect().top, panel.getBoundingClientRect().bottom], scrolled: [panel.scrollTop, doc.querySelector('.pl-side').scrollTop] }; })()`,
  );
  assert.ok(inSight.top >= (inSight.panel[0] ?? 0) && inSight.bottom <= (inSight.panel[1] ?? 0), `the button that starts the job is in sight: ${JSON.stringify(inSight)}`);
  assert.deepEqual(inSight.scrolled, [0, 0], 'and nothing was scrolled for it');
  await shot('workbench-pipeline-start-dark', WIDE);
  await press('Start Job', '.pl-side .change');
  await until('the job to be started', () => calls('actions/run') === started + 1);

  // A reporter sees the jobs and may not start them: the reason stands there, and no button.
  await click('.pl-side-close');
  await until('the job to close', () => read<boolean>(`doc.querySelector('.pl-side').hidden`));
  standin.set({ role: 'reporter' });
  await click('[data-key="look"]');
  await until('why the jobs cannot be started', async () => /Your role in .* is Reporter/.test(await text('.pl-waits.cannot')));
  assert.equal(await count('.pl-job-act'), 0);
  // With such a job open, the reason stands at the job and not above the stages as well.
  await click('.pl-job.manual .pl-job-main');
  await until('the reason at the job', async () => /Reporter/.test(await text('.pl-side .pl-cannot')));
  assert.equal(await count('.pl-waits'), 0);
  await click('.pl-side-close');
  await until('the job to close again', () => read<boolean>(`doc.querySelector('.pl-side').hidden`));
  standin.set({ role: 'developer', holds: false });
  await click('[data-key="look"]');
  await until('the buttons again', async () => (await count('.pl-job.manual > .pl-job-act')) >= 1);

  // The run goes on by itself now, and fails without a press.
  await until('the run to fail by itself', async () => (await count('.pl-job.failed')) >= 1, 40_000);
  assert.equal(await count('.pl-head .pl-live'), 0, 'a run that is over is not followed');
  // The part is left while the log is still being read. Come back to, it asks for the log again.
  const logs = calls('gitlab/log');
  standin.set({ delay: 3000 });
  await click('[data-key="job:test/unit"]');
  await until('the log to be asked for', () => calls('gitlab/log') > logs);
  await tab('Branches');
  standin.set({ delay: 0 });
  await tab('Pipeline');
  await until('the log', async () => (await count('.pl-log-body .pl-line')) > 5);
  // What matters of a failure stands first: the cause in a sentence, and the lines that say it.
  assert.match(await text('.pl-cause'), /Most likely/);
  assert.equal(await read<string>(`win.getComputedStyle(doc.querySelector('.pl-side .pl-failure')).display`), 'none', 'the cause is said once: the sentence every failure gets has made way for it');
  // The number of a line stands back behind what the line says.
  assert.ok(Number(await read<string>(`win.getComputedStyle(doc.querySelector('.pl-log-body .pl-line-no')).opacity`)) < 1);
  assert.equal(await read<string>(`win.getComputedStyle(doc.querySelector('.pl-log-body .pl-line-no')).color`), await read<string>(`win.getComputedStyle(doc.querySelector('.pl-log-size')).color`), 'in the colour of what is said aside, not that of a link');
  assert.ok((await count('.pl-cause-lines .pl-line')) >= 2);
  assert.equal(await count('.pl-log-body .pl-line.cause'), 1, 'the line it failed at is marked');
  assert.ok((await count('.pl-log-body .pl-line.error')) >= 2, 'errors are told from other lines');
  assert.ok((await count('.pl-log-body .pl-line.command')) >= 1, 'and so are the commands of the script');
  // The colours the job wrote in are classes that the theme fills, and the text stays text.
  assert.ok((await count('.pl-log .ansi-fg-red, .pl-log .ansi-fg-bright-red')) >= 2);
  assert.notEqual(await read<string>(`win.getComputedStyle(doc.querySelector('.pl-log .ansi-fg-bright-red')).color`), await read<string>(`win.getComputedStyle(doc.querySelector('.pl-log-body')).color`), 'the colour of the theme is applied');
  assert.equal(await read<number>(`doc.querySelectorAll('.pl-log-body .pl-line-text *:not(span):not(mark)').length`), 0, 'a line is text in spans, and nothing else');
  // The steps of the runner fold, and say how long each took.
  assert.ok((await count('.pl-step-row')) >= 5);
  assert.match(await text('.pl-step-row.failed'), /The script.*383 lines.*3 min 34 s/);
  const folded = await count('.pl-log-body .pl-line');
  await click('.pl-step-row.failed .pl-step-fold');
  await until('the step to fold', async () => (await count('.pl-log-body .pl-line')) < folded);
  await click('.pl-step-row.failed .pl-step-fold');
  await until('the step to open again', async () => (await count('.pl-log-body .pl-line')) === folded);
  await shot('workbench-log-dark', WIDE);
  await theme('Default Light Modern');
  await shot('workbench-log-light', WIDE);
  await theme('Default Dark Modern');
  // Looking for something goes through the whole log, in the program.
  const finds = (): number => standin.calls.filter((call) => call.method === 'gitlab/log' && call.params['find'] === 'fail').length;
  await typeInto('.pl-find', 'fail');
  await read(`doc.querySelector('.pl-find').dispatchEvent(new win.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))`);
  await until('what was found', async () => /3 lines have/.test(await text('.pl-found')));
  assert.equal(finds(), 1);
  assert.equal(await count('.pl-log-body mark.log-hit'), 3);
  await press('Back to the log', '.pl-found');
  await until('the log again', async () => (await count('.pl-step-row')) >= 5);
  await click('.pl-side-close');
  await until('the job to close', () => read<boolean>(`doc.querySelector('.pl-side').hidden`));
  await theme('Default Light Modern');
  await read(`(() => { doc.querySelector('.pl-head').scrollIntoView({ block: 'center' }); return true; })()`);
  await shot('workbench-pipeline-light', WIDE);
  await theme('Default Dark Modern');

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
  for (const [name, look] of OTHER_LOOKS) {
    await theme(look);
    await tab('Branches');
    await shot(`workbench-branches-${name}`, SIZE);
    await tab('Map');
    await until('the map again', async () => (await graph()) && (await count('.map-svg .node')) >= 10);
    await shot(`workbench-map-${name}`, SIZE);
  }
  await theme('Default Dark Modern');

  // ----- here and on the server: what differs is said first, and put right by a click -----

  const SYNC_SIZE = { width: 1280, height: 800, scale: 1, sideBar: 300 };
  /** Brings `anchor` to the top of the panel. Only the panel scrolls: the head and the tabs stay. */
  const toTop = (anchor: string): Promise<boolean> =>
    read<boolean>(`(() => { const panel = doc.querySelector('.wb-panel'); panel.scrollTop += doc.querySelector(${quoted(anchor)}).getBoundingClientRect().top - panel.getBoundingClientRect().top - 12; return true; })()`);
  const syncShot = async (name: string, anchor = '.sync-place'): Promise<void> => {
    await toTop(anchor);
    await pause(200);
    await shot(`${name}-dark`, SYNC_SIZE);
    await theme('Default Light Modern');
    await shot(`${name}-light`, SYNC_SIZE);
    await theme('Default Dark Modern');
    // The window goes back to its own size after a picture. What follows waits for that.
    await pause(1_500);
  };
  const badge = (): Promise<string> => text('#wb-tab-branches .wb-badge');
  await tab('Branches');
  await until('what differs from the server', async () => (await text('.sync-row.of-tag.onlyHere .sync-state')) === 'Only here');
  assert.equal(await badge(), '6 differ', 'the head hints at it, and no more');
  assert.equal(await read<string>(`doc.querySelector('#wb-tab-branches').getAttribute('aria-label')`), 'Branches, 6 differ from the server', 'and whoever does not see the page hears it');

  // The head is built as in the other parts: the name, one line, the state in a sentence, and
  // one thing to do next with the only button that stands out. The picture follows.
  assert.equal(await text('.branches-part .tab-name h2'), 'Branches');
  assert.equal(await text('.branches-part .tab-said strong'), 'You are on feature/SHOP-412-retry-payments.');
  assert.match(await text('.branches-part .tab-said-more'), /2 changed files and 1 new file not committed yet\./);
  assert.equal(await read<string>(`doc.querySelector('.branches-part .tab-said').getAttribute('role')`), 'status');
  assert.match(await text('.branches-part .tab-main'), /Bring 2 new commits of dev into this branch/);
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.branches-part button.primary')].map((el) => el.textContent)`), ['Update from dev'], 'one main step, and no second one beside it');
  assert.deepEqual(await read<string[]>(`[...doc.querySelector('.branches-part').children].slice(0, 2).map((el) => el.className)`), ['tab-head', 'branch-way'], 'the way to the main branch comes right after the head');
  assert.equal(await read<boolean>(`(() => { const way = doc.querySelector('.branches-part .path').getBoundingClientRect(); const panel = doc.querySelector('.wb-panel').getBoundingClientRect(); return way.bottom <= panel.bottom; })()`), true, 'all of it is in sight without scrolling');
  // No word of Git where a plain one does: what a branch has of its own, and what the other one got.
  assert.match(await text('.path-you'), /5 commits of your own \u00b7 2 new in dev/);
  assert.equal(await read<boolean>(`/\\d+ ahead|\\d+ behind|upstream|rebase/i.test(doc.querySelector('.branches-part').textContent)`), false);
  // Every branch is a picture against the branch new work starts from, and the picture is read out.
  assert.equal(await count('.branch-row svg.lane'), 6);
  assert.equal(await read<string>(`doc.querySelector('.branch-row.current svg.lane').getAttribute('aria-label')`), '5 commits of its own, and dev got 2 since. The server does not have all of it yet.');
  assert.deepEqual(await read<number[]>(`['.lane-here', '.lane-server'].map((sign) => doc.querySelectorAll('.branch-row.current svg.lane ' + sign).length)`), [1, 1], 'here and on the server, each with a sign of its own');
  assert.match(await text('.lane-legend'), /on this machine.*on the server/);
  assert.equal(await read<boolean>(`doc.querySelector('.glossary').open`), false, 'what the words mean is there for whoever asks');
  assert.equal(await count('.branches-part [style]'), 0, 'nothing is drawn by a style of its own, which the page is not allowed');
  await read(`doc.querySelector('.wb-panel').scrollTo(0, 0)`);
  await shot('branches-top-dark', SYNC_SIZE);
  await theme('Default Light Modern');
  await shot('branches-top-light', SYNC_SIZE);
  await theme('Default Dark Modern');
  await pause(1_500);
  await syncShot('branches-all', '.lanes');

  // What differs is one list for branches and one for tags, the most pressing first, each row a line.
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.sync-list > .sync-rows > .sync-row')].map((el) => el.querySelector('.sync-state').textContent + ': ' + el.querySelector('.row-name').textContent)`), [
    'Not pushed yet: feature/SHOP-412-retry-payments',
    'Server is newer: main',
    'Deleted on server: fix/SHOP-398-rounding',
    'Another commit: 2.7.2',
    'Only here: 2.9.0',
    'Only on the server: 2.8.1',
  ]);
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.sync-title')].map((el) => el.textContent)`), ['Branches3 differ', 'Tags3 differ']);
  assert.equal(await read<string>(`doc.querySelector('.sync-row.of-tag.onlyHere .sync-state').title`), '1 tag is only here', 'the whole sentence is a pointer away');
  assert.equal(await read<boolean>(`[...doc.querySelectorAll('.sync-fold')].some((fold) => fold.open)`), false, 'what is the same is folded away');
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.sync-row.of-tag.onlyHere .sync-side')].map((el) => el.classList.contains('has') ? 'has' : 'none')`), ['has', 'none'], 'here it is, on the server it is not');
  assert.equal(await text('.sync-row.of-tag.onlyHere .sync-side.none'), 'Server: none', 'said in words, not by the dashes alone');
  assert.equal(await count('.sync-place [style]'), 0, 'nothing is drawn by a style of its own, which the page is not allowed');
  assert.equal(await read<string>(`doc.querySelector('.sync-row.of-tag.onlyHere .sync-steps button').getAttribute('aria-label')`), 'Push the tag 2.9.0 to the server', 'a button says what it is about without its row');
  assert.equal(await read<boolean>(`doc.querySelector('.wb-panel').scrollWidth <= doc.querySelector('.wb-panel').clientWidth`), true, 'the rows fit beside the side bar');
  // Six differences are a block one sees whole: no taller than the panel of a window of 1280 by 800.
  assert.equal(await read<number>(`getComputedStyle(doc.querySelector('.sync-row')).gridTemplateColumns.split(' ').length`), 5, 'at this width a row is one line');
  const tall = await read<number>(`Math.round([...doc.querySelectorAll('.sync-list')].at(-1).getBoundingClientRect().bottom - doc.querySelector('.sync-place').getBoundingClientRect().top)`);
  assert.ok(tall <= 520, `the block is ${tall} px tall`);
  // What a row knows beyond its line opens below it, with the keyboard, and is said to be open.
  await read(`doc.querySelector('.sync-row.of-branch.behind .sync-toggle').focus()`);
  await tools.key('Enter');
  await until('what main is on each side', async () => /Release 2\.8\.0/.test(await text('.sync-row.of-branch.behind .sync-detail')));
  assert.equal(await read<string>(`doc.querySelector('.sync-row.of-branch.behind .sync-toggle').getAttribute('aria-expanded')`), 'true');
  assert.match(await text('.sync-row.of-branch.behind .sync-detail'), /4 commits that are not here/);
  assert.match(await text('.sync-row.of-branch.behind .sync-detail'), /Who may push: No one/);
  await tools.key('Enter');
  await until('the row to close again', () => read<boolean>(`doc.querySelector('.sync-row.of-branch.behind .sync-detail').hidden`));
  await syncShot('sync');

  // What is the same opens with the keyboard, and stays open when the page looks again.
  await read(`doc.querySelector('.sync-fold.of-tag.same summary').focus()`);
  await tools.key('Enter');
  await until('the tags that are the same', async () => (await count('.sync-fold.of-tag.same[open] .sync-row')) === 2);
  await click('.wb-side .icon-btn');
  await pause(1_200);
  assert.equal(await count('.sync-fold.of-tag.same[open] .sync-row'), 2, 'what was opened stays open');
  await read(`(() => { doc.querySelector('.sync-fold.of-tag.same').open = false; return true; })()`);

  // A tag that is only here is pushed: shown first, with what it sets off.
  await toTop('.sync-row.of-tag.differs');
  await press('Push', '.sync-row.of-tag.onlyHere');
  await until('the preview of the push', async () => /Push tag/.test(await text('.sync-row.of-tag.onlyHere .change')));
  assert.match(await text('.sync-row.of-tag.onlyHere .change'), /The pipeline for tags starts by itself/);
  assert.match(await text('.sync-row.of-tag.onlyHere .change'), /Who may create it: Maintainers/);
  // The server was asked a moment ago and is asked again when it runs: nothing here goes by the last fetch.
  assert.match(await text('.sync-row.of-tag.onlyHere .change'), /The server is asked first/);
  assert.equal(await count('.sync-row.of-tag.onlyHere .change .change-age'), 0);
  assert.equal(await read<boolean>(`doc.querySelector('.sync-row.of-tag.onlyHere .change').contains(doc.activeElement)`), true, 'the preview takes the focus');
  await syncShot('sync-preview', '.sync-row.of-tag.differs');
  const pushes = (): number => standin.calls.filter((call) => call.method === 'actions/run').length;
  const pushed = pushes();
  await click('.sync-row.of-tag.onlyHere .change button.primary');
  await until('the tag to be on the server', async () => (await count('.sync-row.of-tag.onlyHere')) === 0 && (await badge()) === '5 differ', 15_000);
  assert.equal(pushes(), pushed + 1);
  assert.match(await text('.sync-place .change-done'), /2\.9\.0 is on the server/, 'what was done stays in sight');

  // The same name with another commit: both are shown, and nothing is replaced without a choice.
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.sync-row.of-tag.differs .sync-steps button')].map((el) => el.textContent)`), ["Use the Server's", 'Replace on the Server\u2026']);
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.sync-row.of-tag.differs .sync-side code')].map((el) => el.textContent)`), ['0d1ffe20', '31ab0c20']);
  await toTop('.sync-row.of-branch.gone');
  await press("Use the Server's", '.sync-row.of-tag.differs');
  await until('both commits in the preview', async () => /On the server it names/.test(await text('.sync-row.of-tag.differs .change')));
  assert.match(await text('.sync-row.of-tag.differs .change'), /Keep the tag as it is here/);
  assert.match(await text('.sync-row.of-tag.differs .change'), /git tag --force 2\.7\.2 0d1ffe2000/, 'the way back works with the tag in place');
  assert.equal(await count('.sync-row.of-tag.differs .change .change-age'), 0);
  await syncShot('sync-differs', '.sync-row.of-branch.gone');
  await press('Cancel', '.sync-row.of-tag.differs .change');
  await press('Replace on the Server\u2026', '.sync-row.of-tag.differs');
  await until('the strictest look', async () => (await count('.sync-row.of-tag.differs .change .change-typed')) === 1);
  await press('Cancel', '.sync-row.of-tag.differs .change');
  assert.equal(pushes(), pushed + 1, 'looking replaced nothing');

  // Signed out, nothing is called the same and nothing is offered: it says how old its knowledge is.
  standin.set({ signedIn: false });
  await click('.wb-side .icon-btn');
  await until('the server not asked', async () => /not signed in/.test(await text('.sync-unseen')));
  assert.match(await text('.sync-unseen'), /when it last fetched/);
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.sync-col')].map((el) => el.textContent)`), ['Here', 'Last fetch'], 'the column is not called the server');
  assert.match(await text('.lane-legend'), /on the server when last fetched/);
  assert.equal(await count('.sync-steps button'), 0, 'nothing is put right on old knowledge');
  assert.equal(await count('.sync-list.of-tag'), 0, 'tags are not compared with a guess');
  assert.equal(await read<boolean>(`[...doc.querySelectorAll('.sync-fold summary')].every((el) => /when last fetched/.test(el.textContent))`), true, 'what was the same is not said to be the same now');
  assert.equal(await badge(), '', 'and the head hints at nothing it does not know');
  await syncShot('sync-signed-out');
  standin.set({ signedIn: true });
  await click('.wb-side .icon-btn');
  await until('the server asked again', async () => (await badge()) === '5 differ');
  await read(`doc.querySelector('.wb-panel').scrollTo(0, 0)`);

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

  // ----- the template: the distance, a difference that is meant, and a task to bring in line -----

  await vscode.commands.executeCommand('codevello.openWorkbench', 'template');
  await until('the distance to the template', async () => (await text('.wb-tab[aria-selected="true"]')).startsWith('Template') && (await count('.differences > li')) >= 8);
  // One of the eleven is gone: the component was brought to its newest version above.
  assert.match(await text('.template-part .tab-said'), /10 things differ from its template platform\/service-template\./);
  // The way from the template to here: one lane for each way a part can stand, and each leads to its rows.
  const lanes = await read<string[]>(`[...doc.querySelectorAll('.route-lane')].map((el) => el.dataset.lane + ' ' + el.querySelector('strong').textContent)`);
  assert.deepEqual(lanes.slice(0, 3), ['new 7', 'differs 3', 'purpose 2']);
  assert.match(lanes[3] ?? '', /^same 1\d$/);
  assert.equal(await read<boolean>(`doc.querySelector('#lane-same').open`), false, 'what is the same is folded away');
  await click('.route-lane.lane-same');
  await until('what is the same to unfold', () => read<boolean>(`doc.querySelector('#lane-same').open && doc.activeElement === doc.querySelector('#lane-same > summary')`));
  await click('#lane-same > summary');
  await read<number>(`doc.querySelector('.wb-panel').scrollTop = 0`);
  // What stands on both sides is behind a fold of the row, not in the way.
  assert.equal(await read<boolean>(`doc.querySelector('.difference .both-sides').open`), false);
  await shot('workbench-template-dark', SIZE);
  await inEveryLook('workbench-template');
  await besideTheChat('workbench-template');
  const starts = (): number => standin.calls.filter((call) => call.method === 'actions/run').length;
  const ran = starts();
  // The part was first looked at where no template was named. One that is there now starts with its
  // ticks set: everything but what the template calls optional.
  assert.match(await text('.template-align .primary'), /^Hand 9 to an Agent\u2026$/);
  await click('.template-align .primary');
  await until('the task in full', async () => (await count('.change .task-prompt')) >= 1);
  assert.match(await text('.change .task-prompt'), /Limits/, 'every word the agent is told is shown');
  // A task is longer than the window. It opens at its start, with the keys on the change and
  // not on the button below everything that is to be read first.
  assert.equal(await read<boolean>(`doc.activeElement === doc.querySelector('.change')`), true, 'the keys are on the change, not on its button');
  assert.equal(
    await read<boolean>(`(() => { const top = doc.querySelector('.change').getBoundingClientRect().top; const panel = doc.querySelector('.wb-panel').getBoundingClientRect(); return top >= panel.top - 1 && top < panel.top + panel.height / 2; })()`),
    true,
    'the start of the task is in sight',
  );
  assert.equal(starts(), ran, 'reading the task starts nothing');
  await shot('workbench-task-dark', SIZE);
  await click('.change button.primary');
  // The task is for the folder that is open: it gets a chat of its own and is sent there.
  await until('a chat for the task', async () => (await count('.change-done')) === 1 && (await count('.task-chat')) === 1, 60_000);
  assert.match(await text('.change-done-text'), /A chat is working on it\./);
  assert.equal(api.controller.list().some((chat) => /Bring|line/i.test(chat.title)), true, 'the chat has the name of the task');
  assert.equal(api.controller.list().every((chat) => chat.folder === vscode.workspace.workspaceFolders?.[0]?.uri.toString()), true, 'no chat works in another folder');
  await shot('workbench-task-started-dark', SIZE);
  await click('.change .change-close');

  // ----- a task that has its chat is not started a second time by the same button -----

  const handedTo = api.controller.list().find((chat) => /Bring|line/i.test(chat.title))?.key;
  assert.ok(handedTo !== undefined);
  const handedRuns = starts();
  await click('.template-align .primary');
  await until('the way to the chat of the task', async () => (await text('.change .form-actions .primary')) === 'Show the Chat');
  assert.match(await text('.change .tasks-ahead'), /This task has a chat that is open\./, 'said above the task, which is longer than the window');
  assert.match(await text('li > .task-handed.already'), /A chat is open on this task already\./);
  assert.equal(await text('.change .form-actions .change-again'), 'Start a Second Chat', 'starting it once more is a second choice, and is named as that');
  await shot('workbench-task-has-chat-dark', SIZE);
  await click('.change .form-actions .primary');
  await until('the chat of the task in front', () => api.controller.current === api.controller.byKey(handedTo));
  assert.equal(starts(), handedRuns, 'leading to the chat starts nothing');
  assert.equal(api.controller.list().filter((chat) => /Bring|line/i.test(chat.title)).length, 1, 'and no second chat is opened');
  // Once its chat is closed, the task can be handed over again: the page asks when it is come back to.
  await until('the chat of the task to be done', () => api.controller.list().some((chat) => chat.key === handedTo && chat.state !== 'running' && chat.state !== 'waiting' && chat.commands === 0), 60_000);
  await vscode.commands.executeCommand('codevello.closeChat', handedTo);
  assert.equal(api.controller.byKey(handedTo), undefined);
  await read(`win.dispatchEvent(new Event('focus'))`);
  await until('the button to start it again', async () => (await text('.change .form-actions .primary')) === 'Start Chat');
  assert.equal(await count('.change .change-again') + (await count('.change .task-handed')), 0);
  assert.equal(starts(), handedRuns);
  await click('.change .form-actions .quiet');
  await until('the look to be put away', async () => (await count('.change')) === 0);

  // ----- something of the map in other repositories: a task for each, and no chat in a folder that is not open -----

  await tab('Map');
  await click(await mark('Whole folder'));
  await until('the map of the folder', async () => (await graph()) && (await count('.map-svg .node')) >= 30);
  await read(`doc.querySelector('.map-search').focus()`);
  await typeInto('.map-search', 'ci-modules/lint');
  await tools.key('Enter');
  await until('the component to be picked', async () => /lint/.test(await text('.map-caption .caption-name')));
  await press('Use It in a Repository\u2026');
  await until('what it takes to use it', async () => (await count('.install .tick-row')) >= 2);
  await typeInto('.install input[type="text"]', 'src');
  await read(`[...doc.querySelectorAll('.install .tick-row')].filter((row) => /basket-service/.test(row.textContent)).forEach((row) => row.click())`);
  // The input is a field of the form and has its value: it is not named as something in the way.
  assert.equal(await count('.install-missing'), 0);
  assert.doesNotMatch(await text('.install-how'), /`|needs/);
  await shot('workbench-install-dark', SIZE);
  await press('Look at What Would Happen', '.install');
  await until('a task for each repository', async () => (await count('.change .task')) === 2);
  // One decision in sight: what would happen stands where the form stood.
  assert.equal(await read<string>(`win.getComputedStyle(doc.querySelector('.install-form')).display`), 'none');
  assert.equal(await count('.install-body > .change-slot > .change'), 1);
  // Before the press: the button counts the chat that would start. The task that gets none
  // says why, with what to do about it beside it.
  assert.equal(await text('.change .form-actions .primary'), 'Start 1 of 2 Chats');
  assert.match(await text('.change .tasks-ahead'), /1 of 2 tasks starts with the button\. 1 task gets no chat from here\./);
  assert.equal(await count('li > .task-handed.started'), 1);
  assert.match(await text('li > .task-handed.waiting'), /No chat opens for it from here: its folder is not open in this window/);
  assert.equal(await read<number>(`[...doc.querySelectorAll('li > .task-ways button')].filter((el) => /Open the Folder|Copy the Task/.test(el.textContent)).length`), 2);
  assert.equal(api.controller.list().some((chat) => /lint/i.test(chat.title)), false, 'looking opens no chat');
  await shot('workbench-install-ahead-dark', SIZE);
  await inEveryLook('workbench-install-ahead');
  await click('.change button.primary');
  await until('the tasks to be handed on', async () => (await count('.change-done')) === 1, 60_000);
  // The other repository is not open in this window: no chat may work on it from here.
  assert.equal(await count('.task.waiting'), 1);
  // Said beside the task and not inside it: its text is folded once it was handed on.
  assert.equal(await count('.task[open]'), 0);
  assert.match(await text('li > .task-handed.waiting'), /not open in this window/);
  assert.equal(await read<number>(`[...doc.querySelectorAll('li > .task-ways button')].filter((el) => /Open the Folder|Copy the Task/.test(el.textContent) && el.getClientRects().length > 0).length`), 2, 'what to do with it is in sight');
  assert.equal(api.controller.list().every((chat) => chat.folder === vscode.workspace.workspaceFolders?.[0]?.uri.toString()), true, 'still no chat in another folder');
  assert.match(await text('.change-done-text'), /A chat is working on 1 task\. 1 task got no chat\./, 'what became of the tasks is said as it is');
  await shot('workbench-install-handed-dark', SIZE);
  await inEveryLook('workbench-install-handed');
  await click('.change .change-close');
  await click('.install-close');
  // Two waits, so that one that fails names itself. The picture draws only the boxes its frame
  // touches, and it is back where the component was picked: how many boxes that is depends on
  // the size of the window. What is asked for is what one sees, at any size.
  await until('the form for using it to be put away', async () => (await count('.install')) === 0);
  await until('the picture again, with the component still picked in it', async () => (await count('.map-svg .node.sel')) === 1 && /lint/.test(await text('.map-caption .caption-name')));

  // The same form again, and something changes while it is read: the same answer comes to the
  // second question, and the form is there all the same.
  standin.set({ delay: 1500 });
  const askedWhat = calls('repo/module');
  await press('Use It in a Repository\u2026');
  await until('the page to ask what it takes', () => calls('repo/module') > askedWhat);
  api.workbench.stale();
  await until('the page to ask what it takes once more', () => calls('repo/module') > askedWhat + 1);
  standin.set({ delay: 0 });
  await until('what it takes to use it across a refresh', async () => (await count('.install .tick-row')) >= 2, 10_000);
  await click('.install-close');
  await until('the form to be put away again', async () => (await count('.install')) === 0);

  // ----- the window goes to a chat of another folder: nothing of the repository before stays in sight -----

  await typeInto('.map-search', 'checkout');
  await until('the search to be taken up', async () => (await read<string>("doc.querySelector('.map-search').value")).includes('checkout') && /found/i.test(await text('.map-found')));
  const goTo = (path: string, usable = true): Promise<boolean> =>
    read<boolean>(`(() => { win.postMessage(${JSON.stringify({ type: 'state', state: { usable, folder: basename(path), path, ...(usable ? {} : { why: 'Starting' }) } })}, '*'); return true; })()`);
  // The program may be started again in between, with nothing usable to show for a moment.
  await goTo(tools.project, false);
  await until('the page without a program', async () => (await count('.wb-unusable')) === 1);
  await goTo(join(tools.project, '..', 'storefront'));
  await until('the map of the other repository', async () => (await count('.map-search')) === 1);
  assert.equal(await read<string>("doc.querySelector('.map-search').value"), '', 'the map is another one, not the one that was searched');
  await goTo(tools.project);
  await until('the map again', async () => (await graph()) && (await count('.map-svg .node')) >= 1);

  // An older program: every part says so calmly, and nothing breaks.
  api.workbench.useProgram(new StandIn({ missing: ['repo', 'git', 'gitlab', 'actions'] }));
  await vscode.commands.executeCommand('codevello.openWorkbench', 'pipeline');
  await until('the notice about the older program', async () => /older than this page/.test(await text('.notice')));
  await shot('workbench-older-program-dark', SIZE);
  console.log('  ok  workbench');
}
