// Reading a file of a repository beside the project: what the card says, a refusal, an answer
// for the chat, and the list of the settings where a folder may always be read.

import assert from 'node:assert/strict';
import { dirname, join } from 'node:path';
import type { TestApi } from '../../src/extension';
import type { Item } from '../../src/shared/model';
import { inView, page, until } from './asking';
import { OTHER, PROMPTS } from './model';

type Tool = Extract<Item, { kind: 'tool' }>;

/** What this scenario uses of the suite. */
export interface Tools {
  readonly shot: (name: string, size?: { width: number; height: number; scale: number; withoutTitle?: boolean }) => Promise<void>;
  /** Sends a prompt and waits until it was taken up. */
  readonly asked: (api: TestApi, text: string) => Promise<void>;
  readonly idle: (api: TestApi) => Promise<unknown>;
  readonly lastText: (api: TestApi) => string;
  /** Opens the settings at the part Behavior. */
  readonly behavior: () => Promise<void>;
  readonly project: string;
}

const CARD = '.item.approval';
const TEXT = 'keep the client';
const NARROW = { width: 520, height: 760, scale: 2, withoutTitle: true };
const SETTINGS = { width: 1180, height: 1000, scale: 1, withoutTitle: true };

const reads = (api: TestApi): Tool[] => api.controller.items().filter((item): item is Tool => item.kind === 'tool');

/** Asks about the other repository and waits for the card, whose buttons act by then. */
async function card(api: TestApi, tools: Tools): Promise<void> {
  await tools.asked(api, PROMPTS.elsewhere);
  await until('the card, ready to be answered', () => inView<boolean>(`doc.querySelector('${CARD} [data-choice="deny"]')?.disabled === false`));
}

async function theCardNamesTheRepositoryAndARefusalReadsNothing(api: TestApi, tools: Tools, place: string): Promise<void> {
  await card(api, tools);
  const shown = await inView<string>(`doc.querySelector('${CARD}').innerText`);
  assert.ok(shown.includes(`repository ${OTHER.folder}`), shown);
  assert.ok(shown.includes(place), shown);
  const choices = await inView<string[]>(`[...doc.querySelectorAll('${CARD} [data-choice]')].map((entry) => entry.dataset.choice)`);
  assert.deepEqual(choices, ['allow-once', 'deny', 'allow-session', 'allow-always']);
  await tools.shot('elsewhere-card', NARROW);
  await page('click', `${CARD} [data-choice="deny"]`);
  await tools.idle(api);
  assert.equal(reads(api).at(-1)?.approval?.outcome, 'denied');
  assert.match(tools.lastText(api), /did not allow reading/);
  assert.equal(tools.lastText(api).includes(TEXT), false);
}

async function anAnswerForTheChatIsAskedForOnce(api: TestApi, tools: Tools): Promise<void> {
  await card(api, tools);
  const session = `${CARD} [data-choice="allow-session"]`;
  await page('click', session);
  await until('the second press to be asked for', () => inView<boolean>(`doc.querySelector('${session}')?.classList.contains('armed') === true`));
  await page('click', session);
  await tools.idle(api);
  assert.equal(reads(api).at(-1)?.approval?.outcome, 'allowed-session');
  assert.ok(tools.lastText(api).includes(TEXT), tools.lastText(api));

  await tools.asked(api, PROMPTS.elsewhere);
  await tools.idle(api);
  assert.equal(reads(api).at(-1)?.approval, undefined, 'asked again in the same chat');
  assert.ok(tools.lastText(api).includes(TEXT), tools.lastText(api));
}

async function aFolderThatMayAlwaysBeReadIsListedAndTakenBack(api: TestApi, tools: Tools, place: string): Promise<void> {
  const kept = async (): Promise<unknown> => {
    const { settings } = (await api.controller.call('settings/get', {})) as { settings: { key: string; value: unknown }[] };
    return settings.find((setting) => setting.key === 'readableFolders')?.value;
  };
  assert.deepEqual(await kept(), [], 'an answer for the chat is not kept');
  await api.controller.call('settings/set', { key: 'readableFolders', value: [place] });
  await tools.behavior();
  const listed = (): Promise<string[]> => page<string[]>('readSettings', "[...doc.querySelectorAll('.folder-row code')].map((entry) => entry.textContent)");
  await until('the folder to be listed', async () => (await listed()).includes(place));
  await page('readSettings', "doc.querySelector('.folder-list').scrollIntoView({ block: 'center' }) ?? null");
  await tools.shot('elsewhere-settings', SETTINGS);
  await page('clickSettings', '.folder-row button');
  await until('the folder to be gone', async () => (await listed()).length === 0);
  assert.deepEqual(await kept(), []);
}

export async function elsewhere(api: TestApi, tools: Tools): Promise<void> {
  const place = join(dirname(tools.project), OTHER.folder);
  const steps = { theCardNamesTheRepositoryAndARefusalReadsNothing, anAnswerForTheChatIsAskedForOnce, aFolderThatMayAlwaysBeReadIsListedAndTakenBack };
  for (const [name, step] of Object.entries(steps)) {
    await step(api, tools, place);
    console.log(`  ok  ${name}`);
  }
}
