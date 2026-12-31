// The world of the map in the editor: the works of a repository once more, as a harbour in
// three dimensions. It is chosen and never opened by itself, shows what the works show, keeps
// what is picked, searched for and narrowed to, draws only while something moves, and gives
// way to a few calm words where the window cannot draw it. A stand-in answers as the program
// would: nothing leaves the machine.

import assert from 'node:assert/strict';
import * as vscode from 'vscode';
import type { TestApi } from '../../src/extension';
import { StandIn, type StandInOptions } from '../standin/workbench';
import type { Tools as Base } from './workbench';

/** As for the workbench, with a picture that may say something about what it shows. */
export interface Tools extends Omit<Base, 'shot' | 'sized'> {
  readonly shot: (name: string, size?: { width: number; height: number; scale: number; withoutTitle?: boolean; sideBar?: number; say?: string }) => Promise<void>;
}

const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));
const quoted = (text: string): string => JSON.stringify(text);

/** The signs that are in sight, with where they are: none may cover another or leave the picture. */
const SIGNS = `(() => {
  const frame = doc.querySelector('.world').getBoundingClientRect();
  const signs = [...doc.querySelectorAll('.wd-sign:not(.out)')].filter((el) => el.getClientRects().length > 0).map((el) => ({ name: el.textContent.trim(), box: el.getBoundingClientRect(), pin: el.classList.contains('pin'), size: parseFloat(win.getComputedStyle(el).fontSize) }));
  const wrong = [];
  signs.forEach((a, index) => {
    if (a.box.left < frame.left - 0.5 || a.box.right > frame.right + 0.5 || a.box.top < frame.top - 0.5 || a.box.bottom > frame.bottom + 0.5) { wrong.push(a.name + ' leaves the picture'); }
    for (const b of signs.slice(index + 1)) {
      if (a.box.left < b.box.right && a.box.right > b.box.left && a.box.top < b.box.bottom && a.box.bottom > b.box.top) { wrong.push(a.name + ' covers ' + b.name); }
    }
  });
  const tools = doc.querySelector('.world-tools').getBoundingClientRect();
  if (tools.top < frame.bottom && tools.bottom > frame.top) { wrong.push('the buttons lie over the picture'); }
  const things = [...doc.querySelectorAll('.wd-sign[data-id]')];
  return { wrong, shown: signs.filter((sign) => !sign.pin).length, pins: signs.filter((sign) => sign.pin).length, things: things.length, named: things.filter((el) => !el.classList.contains('pin') && !el.classList.contains('out')).length, small: Math.min(...signs.filter((sign) => !sign.pin).map((sign) => sign.size)) };
})()`;

const SAID = (within: string): string => `Object.fromEntries([...doc.querySelectorAll(${quoted(`${within} [data-id]`)})].filter((el) => el.getAttribute('aria-label')).map((el) => [el.dataset.id, el.getAttribute('aria-label')]))`;

interface Signs {
  readonly wrong: string[];
  readonly shown: number;
  readonly pins: number;
  readonly things: number;
  readonly named: number;
  readonly small: number;
}

/**
 * `drawn` says what the editor was started for: with a graphics system that draws, the world
 * itself is looked at; without one, the words that stand in its place.
 */
export async function world(api: TestApi, tools: Tools, drawn: boolean, shots: boolean): Promise<void> {
  const { until, shot, click, read } = tools;
  const text = (selector: string): Promise<string> => read<string>(`doc.querySelector(${quoted(selector)})?.textContent ?? ''`);
  const count = (selector: string): Promise<number> => read<number>(`doc.querySelectorAll(${quoted(selector)}).length`);
  const state = (): Promise<string> => read<string>(`doc.querySelector('.world')?.dataset.state ?? doc.querySelector('.world-frame')?.dataset.state ?? ''`);
  const frames = (): Promise<number> => read<number>(`Number(doc.querySelector('.world')?.dataset.frames ?? -1)`);
  const showAs = (name: string): Promise<boolean> => read<boolean>(`(() => { const hit = [...doc.querySelectorAll('.map-tools [role="radio"]')].find((el) => el.textContent.trim() === ${quoted(name)}); if (hit && hit.getAttribute('aria-checked') !== 'true') { hit.click(); } return hit != null; })()`);
  const shownAs = (): Promise<string> => read<string>(`[...doc.querySelectorAll('.map-tools [role="radio"][aria-checked="true"]')].map((el) => el.textContent.trim()).join()`);
  const press = (words: string, within: string): Promise<boolean> => read<boolean>(`(() => { const hit = [...doc.querySelectorAll(${quoted(`${within} button`)})].find((el) => el.textContent.trim() === ${quoted(words)}); hit?.click(); return hit != null; })()`);
  const look = (name: string): Thenable<void> => vscode.workspace.getConfiguration('workbench').update('colorTheme', name, vscode.ConfigurationTarget.Global);
  /** Nothing moves any more: the count of pictures drawn stands still, for longer than a slow machine takes for one. */
  const atRest = async (): Promise<number> => {
    let before = -2;
    return until('the world at rest', async () => {
      const now = await frames();
      const still = now === before;
      before = now;
      await pause(900);
      return still ? now : undefined;
    });
  };

  await vscode.commands.executeCommand('workbench.action.closeAllEditors');
  await vscode.commands.executeCommand('codevello.openWorkbench');
  await until('the workbench page', () => api.workbench.isLoaded);
  api.workbench.useProgram(new StandIn({ now: Date.now() }));
  await until('the invented works', async () => (await text('.wb-title h1')) === 'shop/checkout-service' && (await count('.works .wk-job')) >= 8, 60_000);

  // The map opens as the works. The world is one of the ways to show it, the last, and its
  // script is not part of the page until somebody chooses it.
  assert.equal(await shownAs(), 'Works,This repository');
  assert.equal(await read<string>(`[...doc.querySelectorAll('.map-tools [role="radiogroup"]')][0]?.lastElementChild?.textContent.trim() ?? ''`), 'World');
  assert.equal(await count('script[src$="world.js"]'), 0, 'the script of the world is fetched only when it is chosen');
  const policy = await read<string>(`doc.querySelector('meta[http-equiv="Content-Security-Policy"]')?.content ?? ''`);
  // The policy of the page lets a script in by its number alone, and nothing from anywhere else.
  assert.match(policy, /default-src 'none'/);
  assert.match(policy, /script-src 'nonce-[^' ]+'\s*(;|$)/);
  assert.doesNotMatch(policy, /unsafe/);

  // What is picked, searched for and narrowed to in the works stays when the world is chosen.
  const worksSaid = await read<Record<string, string>>(SAID('.works'));
  await press('How is our image made?', '.map-story');
  await until('the way of the image in the works', async () => (await count('.wk-box.sel')) === 1 && (await count('.wk-box.on')) >= 3);
  const picked = await read<string>(`doc.querySelector('.wk-box.sel').dataset.id`);
  const sentence = await text('.map-story .story-said');
  const lit = await read<string[]>(`[...doc.querySelectorAll('.wk-box.on, .wk-box.sel')].map((el) => el.dataset.id).sort()`);

  if (!drawn) {
    // Windows draws in three dimensions by itself, whatever the editor is started with. There
    // the page is answered the way a window answers that cannot.
    await read(`(() => { const canvas = win.HTMLCanvasElement.prototype; const real = canvas.getContext; canvas.getContext = function (kind, ...more) { return kind.startsWith('webgl') ? null : real.call(this, kind, ...more); }; return true; })()`);
  }
  const asked = Date.now();
  await showAs('World');

  if (!drawn) {
    // No picture in three dimensions in this window: a few words say so, and lead to the works.
    await until('the words in place of the world', async () => (await state()) === 'none');
    assert.equal(await read<string>(`doc.querySelector('.world-frame').dataset.why`), 'webgl');
    assert.match(await text('.world-hint p'), /cannot draw in three dimensions.*The works show the same/);
    assert.equal(await count('.wd-canvas'), 0);
    assert.equal(await count('script[src$="world.js"]'), 0, 'nothing is fetched for a picture that cannot be drawn');
    assert.equal(await text('.map-story .story-said'), sentence, 'what is picked is still explained');
    if (shots) {
      for (const [short, colours] of [['dark', 'Default Dark Modern'], ['light', 'Default Light Modern']] as const) {
        await look(colours);
        await shot(`world-without-webgl-1280x800-${short}`, { width: 1280, height: 800, scale: 1, withoutTitle: true, sideBar: 300 });
      }
      await look('Default Dark Modern');
    }
    await press('Show the Works', '.world-hint');
    await until('the works again', async () => (await count('.works .wk-job')) >= 8 && (await shownAs()).startsWith('Works'));
    assert.equal(await read<string>(`doc.querySelector('.wk-box.sel')?.dataset.id ?? ''`), picked, 'and what was picked is picked there');
    console.log('  ok  world, in a window that cannot draw it');
    return;
  }

  await until('the world', async () => (await state()) === 'drawn', 60_000);
  const first = Date.now() - asked;
  assert.equal(await count('script[src$="world.js"]'), 1);
  assert.equal(await read<string>(`doc.querySelector('meta[http-equiv="Content-Security-Policy"]')?.content ?? ''`), policy);
  assert.equal(await count('.wd-canvas'), 1);
  assert.equal(await read<string>(`doc.querySelector('.wd-sign.sel')?.dataset.id ?? ''`), picked, 'what was picked in the works is picked in the world');
  assert.equal(await text('.map-story .story-said'), sentence, 'and explained in the same sentence');
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.wd-sign.on, .wd-sign.sel')].map((el) => el.dataset.id).sort()`), lit, 'the same way is lit');
  assert.equal(await read<string>(`doc.getElementById(doc.querySelector('.world').getAttribute('aria-activedescendant'))?.dataset.id ?? ''`), picked, 'a screen reader is told what is picked');
  await press('Show Everything', '.map-story');
  await until('nothing picked in the world', async () => (await count('.wd-sign.sel')) === 0);

  // Every thing of the works is a thing of the world, and says the same to who listens.
  const worldSaid = await read<Record<string, string>>(SAID('.wd-signs'));
  assert.deepEqual(Object.keys(worksSaid).filter((id) => worldSaid[id] === undefined), [], 'nothing of the works is missing in the world');
  assert.deepEqual(Object.keys(worksSaid).filter((id) => worldSaid[id] !== worksSaid[id]), [], 'every thing says what it says in the works');
  assert.match(await read<string>(`doc.querySelector('.world').getAttribute('aria-label')`), /The world of this repository: 11 jobs/);

  // Every thing has its name, no sign covers another, and nothing that is pressed lies over the picture.
  await atRest();
  const signs = await read<Signs>(SIGNS);
  assert.deepEqual(signs.wrong, []);
  assert.ok(signs.small >= 11, `the words of a sign are ${signs.small} pixels`);
  // In a small frame a thing may be a pin until the camera is nearer; most have their name at once.
  assert.ok(signs.named >= signs.things * ((await read<number>('win.innerHeight')) < 700 ? 0.5 : 0.6), `${signs.named} of ${signs.things} things have their name in sight`);

  // At rest nothing is drawn: the count of pictures stands still.
  const resting = await frames();
  await pause(2000);
  assert.equal(await frames(), resting, 'a world at rest draws nothing');
  const cost = await read<{ calls: string; triangles: string }>(`({ calls: doc.querySelector('.world').dataset.calls, triangles: doc.querySelector('.world').dataset.triangles })`);

  // Turned by the button below the picture: it moves, and comes to rest with its things elsewhere.
  const places = (): Promise<string> => read<string>(`[...doc.querySelectorAll('.wd-sign:not(.out)')].map((el) => { const box = el.getBoundingClientRect(); return el.dataset.id + Math.round(box.x) + ',' + Math.round(box.y); }).join(' ')`);
  const placed = await places();
  const rate = await read<number>(`(async () => { const world = doc.querySelector('.world'); const before = Number(world.dataset.frames); const start = win.performance.now(); doc.querySelector('.world-tools button[aria-label="Turn right"]').click(); await new Promise((done) => setTimeout(done, 450)); return (Number(world.dataset.frames) - before) / ((win.performance.now() - start) / 1000); })()`);
  // How fast is said below and not judged: a machine without a graphics card, shared with others,
  // may take half a second for a picture, and a system set to move nothing turns it in one.
  await until('the world to turn', async () => (await frames()) > resting && (await places()) !== placed);
  await atRest();
  await click('.world-tools button[aria-label="Zoom in"]');
  await click('.world-tools button[aria-label="Zoom in"]');
  await atRest();
  await click('.world-tools button[aria-label="Show everything"]');
  await atRest();
  assert.deepEqual((await read<Signs>(SIGNS)).wrong, [], 'shown whole again, the signs are in order as before');

  // By keyboard: an arrow picks a thing, N goes through all of them, Escape lets go.
  await read(`doc.querySelector('.world').focus()`);
  await tools.key('ArrowRight');
  await until('something picked in the world', async () => (await count('.wd-sign.sel')) === 1);
  assert.equal(await count('.map-story .story-said'), 1, 'what is picked is explained above the picture');
  const walked = new Set<string>();
  let last = await read<string>(`doc.querySelector('.wd-sign.sel').dataset.id`);
  for (let step = 0; step < Object.keys(worldSaid).length; step += 1) {
    // A letter is not among the keys the pointer of this test can press: the page is told of it.
    await read(`doc.querySelector('.world').dispatchEvent(new win.KeyboardEvent('keydown', { key: 'n', bubbles: true, cancelable: true }))`);
    const from = last;
    last = await until('the next thing', async () => {
      const id = await read<string>(`doc.querySelector('.wd-sign.sel')?.dataset.id ?? ''`);
      return id !== '' && id !== from ? id : undefined;
    });
    walked.add(last);
  }
  assert.equal(walked.size, Object.keys(worldSaid).length, 'the keys reach every thing');
  await tools.key('Escape');
  await until('nothing picked again', async () => (await count('.wd-sign.sel')) === 0);

  // What is searched for is marked, and stays marked in the works.
  await read(`(() => { const input = doc.querySelector('.map-tools input'); input.value = 'node'; input.dispatchEvent(new win.Event('input', { bubbles: true })); return true; })()`);
  await until('what is found in the world', async () => (await count('.wd-sign.hit')) >= 1 && (await count('.wd-sign.back')) >= 5);
  const found = await read<string[]>(`[...doc.querySelectorAll('.wd-sign.hit')].map((el) => el.dataset.id).sort()`);
  await showAs('Works');
  await until('the works, with what was found', async () => (await count('.works .wk-box.hit')) >= 1);
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.works .wk-box.hit')].map((el) => el.dataset.id).sort()`), found);
  assert.equal(await count('.wd-canvas'), 0, 'the world gives everything back when another way is chosen');
  await read(`(() => { const input = doc.querySelector('.map-tools input'); input.value = ''; input.dispatchEvent(new win.Event('input', { bubbles: true })); return true; })()`);

  // Narrowed to one environment in the works, the world shows the others stepped back.
  await click('.map-tools .map-env');
  await until('the environments to choose from', async () => (await count('[role="option"]')) >= 3);
  await read(`([...doc.querySelectorAll('[role="option"]')].find((el) => el.textContent.trim().startsWith('prod')).click(), true)`);
  await until('the works narrowed to prod', async () => (await count('.works .wk-box.off-env')) >= 1);
  const away = await read<string[]>(`[...doc.querySelectorAll('.works .wk-box.off-env')].map((el) => el.dataset.id).sort()`);
  await showAs('World');
  await until('the world again', async () => (await state()) === 'drawn');
  await until('the world narrowed to prod', async () => (await count('.wd-sign.back')) >= away.length);
  assert.deepEqual(await read<string[]>(`[...doc.querySelectorAll('.wd-sign.back')].map((el) => el.dataset.id).sort()`), away);
  await click('.map-tools .map-env');
  await until('the environments once more', async () => (await count('[role="option"]')) >= 3);
  await read(`([...doc.querySelectorAll('[role="option"]')].find((el) => el.textContent.trim().startsWith('All environments')).click(), true)`);
  await until('every environment again', async () => (await count('.wd-sign.back')) === 0);

  // The graphics system takes the picture away: the world says so, and draws again when it may.
  await atRest();
  await read(`(() => { win.lostWorld = doc.querySelector('.wd-canvas').getContext('webgl2').getExtension('WEBGL_lose_context'); win.lostWorld.loseContext(); return true; })()`);
  await until('the picture taken away', async () => (await state()) === 'lost');
  assert.match(await text('.wd-note'), /took the picture away/);
  await read(`(win.lostWorld.restoreContext(), true)`);
  await until('the picture back', async () => (await state()) === 'drawn');
  assert.equal(await read<boolean>(`doc.querySelector('.wd-note').hidden`), true);

  // Another part of the workbench: nothing of the world stays behind. Back on the map, it is there again.
  await click('#wb-tab-pipeline');
  await until('the pipeline', async () => (await text('.wb-tab[aria-selected="true"]')).startsWith('Pipeline'));
  assert.equal(await count('.wd-canvas'), 0, 'a part that is not looked at holds no picture');
  await click('#wb-tab-map');
  await until('the world, back on the map', async () => (await state()) === 'drawn' && (await shownAs()).startsWith('World'), 60_000);

  // Sixty jobs are folded as in the works. A fold is a button of its own: it takes the focus, opens
  // on Enter, and the focus is with the picture again when it is gone.
  api.workbench.useProgram(new StandIn({ now: Date.now(), jobs: 60 }));
  const label = (): Promise<string> => read<string>(`doc.querySelector('.world')?.getAttribute('aria-label') ?? ''`);
  await until('the world of sixty jobs', async () => (await state()) === 'drawn' && /: 60 jobs,/.test(await label()), 60_000);
  await atRest();
  const folded = await read<{ things: number; folds: number; buttons: number }>(`({ things: Number(doc.querySelector('.world').dataset.things), folds: doc.querySelectorAll('.wd-sign[data-fold]').length, buttons: doc.querySelectorAll('button.wd-sign[data-fold]').length })`);
  assert.ok(folded.things <= 90 && folded.folds >= 3, `${folded.things} things and ${folded.folds} folds for sixty jobs`);
  assert.equal(folded.buttons, folded.folds);
  assert.deepEqual((await read<Signs>(SIGNS)).wrong, [], 'the signs of a large world are in order too');
  const large = await read<number>(`(async () => { const world = doc.querySelector('.world'); const before = Number(world.dataset.frames); const start = win.performance.now(); doc.querySelector('.world-tools button[aria-label="Turn left"]').click(); await new Promise((done) => setTimeout(done, 450)); return (Number(world.dataset.frames) - before) / ((win.performance.now() - start) / 1000); })()`);
  await atRest();
  await read(`(doc.querySelector('button.wd-sign[data-fold="stage:test"], button.wd-sign[data-fold]').focus(), true)`);
  await tools.key('Enter');
  await until('the fold opened', async () => (await read<number>(`Number(doc.querySelector('.world')?.dataset.things ?? 0)`)) > folded.things);
  assert.equal(await read<boolean>(`doc.activeElement === doc.querySelector('.world')`), true, 'the focus is with the picture when the fold is gone');
  // Opened, the fold is a button that folds again.
  await read(`(doc.querySelector('button.wd-sign[data-fold][aria-expanded="true"]').click(), true)`);
  await until('the fold closed', async () => (await read<number>(`Number(doc.querySelector('.world')?.dataset.things ?? 0)`)) === folded.things);
  api.workbench.useProgram(new StandIn({ now: Date.now() }));
  await until('the usual world again', async () => (await state()) === 'drawn' && /: 11 jobs,/.test(await label()), 60_000);

  if (shots) {
    await pictures(api, tools, { state, atRest, press, look });
  }

  // A theme of high contrast: its colours are the theme's own, so the world is not drawn in it.
  await look('Default High Contrast');
  await until('the words in a theme of high contrast', async () => (await state()) === 'none');
  assert.equal(await read<string>(`doc.querySelector('.world-frame').dataset.why`), 'contrast');
  assert.equal(await count('.wd-canvas'), 0);
  await shot('world-high-contrast-1280x800', { width: 1280, height: 800, scale: 1, withoutTitle: true, sideBar: 300 });
  await look('Default Dark Modern');
  await until('the world, out of high contrast', async () => (await state()) === 'drawn', 60_000);
  await look('Default High Contrast');
  await until('the words once more', async () => (await state()) === 'none');
  await press('Show the Works', '.world-hint');
  await until('the works, from the words', async () => (await count('.works .wk-job')) >= 8 && (await shownAs()).startsWith('Works'));
  await look('Default Dark Modern');

  console.log(`  world: first picture ${first} ms after it was chosen, ${cost.calls} draw calls and ${cost.triangles} triangles for it, ${rate.toFixed(1)} pictures a second while it turned and ${large.toFixed(1)} with sixty jobs, none in 2 s at rest`);
  console.log('  ok  world');
}

interface Helpers {
  readonly state: () => Promise<string>;
  readonly atRest: () => Promise<number>;
  readonly press: (words: string, within: string) => Promise<boolean>;
  readonly look: (name: string) => Thenable<void>;
}

/**
 * Pictures of the world for a person to look at, with the side bar open as one works: a small
 * repository, the usual one and one with sixty jobs, by day and by night, in a small and a
 * large window, and the usual one with a part picked. Says for each how many things had their
 * name in sight. The large window wants a screen of at least 1920 by 1080 pixels.
 */
async function pictures(api: TestApi, tools: Tools, helpers: Helpers): Promise<void> {
  const { until, shot, read } = tools;
  const repositories: [string, StandInOptions, number][] = [
    ['small', { small: true }, 4],
    ['usual', {}, 11],
    ['large', { jobs: 60 }, 60],
  ];
  const said = `(() => { const signs = ${SIGNS}; const world = doc.querySelector('.world'); return JSON.stringify({ ...signs, frame: [world.clientWidth, world.clientHeight], frames: Number(world.dataset.frames), calls: Number(world.dataset.calls), triangles: Number(world.dataset.triangles) }); })()`;
  for (const [name, options, jobs] of repositories) {
    api.workbench.useProgram(new StandIn({ now: Date.now(), ...options }));
    await until(`the world of the ${name} repository`, async () => (await helpers.state()) === 'drawn' && new RegExp(`: ${jobs} jobs?,`).test(await read<string>(`doc.querySelector('.world')?.getAttribute('aria-label') ?? ''`)), 60_000);
    await tools.click('.world-tools button[aria-label="Show everything"]');
    for (const [short, colours] of [['dark', 'Default Dark Modern'], ['light', 'Default Light Modern']] as const) {
      await helpers.look(colours);
      for (const [width, height] of [[1280, 800], [1920, 1080]] as const) {
        // The pointer rests where nothing answers to it.
        await tools.click('.wb-title h1');
        await shot(`world-${name}-${width}x${height}-${short}`, { width, height, scale: 1, withoutTitle: true, sideBar: 300, say: said });
      }
      if (name === 'usual') {
        await helpers.press('How is our image made?', '.map-story');
        await until('the way of the image', async () => (await read<number>(`doc.querySelectorAll('.wd-sign.sel').length`)) === 1);
        await pause(1200);
        await helpers.atRest();
        await shot(`world-usual-picked-1280x800-${short}`, { width: 1280, height: 800, scale: 1, withoutTitle: true, sideBar: 300, say: said });
        await helpers.press('Show Everything', '.map-story');
        await until('everything again', async () => (await read<number>(`doc.querySelectorAll('.wd-sign.sel').length`)) === 0);
        await tools.click('.world-tools button[aria-label="Show everything"]');
        await pause(1200);
      }
    }
    await helpers.look('Default Dark Modern');
  }
  api.workbench.useProgram(new StandIn({ now: Date.now() }));
  await until('the usual repository again', async () => (await helpers.state()) === 'drawn' && /: 11 jobs,/.test(await read<string>(`doc.querySelector('.world')?.getAttribute('aria-label') ?? ''`)), 60_000);
}
