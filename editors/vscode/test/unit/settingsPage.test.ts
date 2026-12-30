// The lists of the settings page, on just enough of a document to be drawn: an answer that is
// older than what is shown must not replace it.

import assert from 'node:assert/strict';
import { test } from 'node:test';

class Fake extends EventTarget {
  children: Fake[] = [];
  text = '';
  dataset = {};
  classList = { add: () => undefined, remove: () => undefined, toggle: () => undefined };
  attributes = new Map<string, string>();
  setAttribute(name: string, value: string): void {
    this.attributes.set(name, value);
  }
  removeAttribute(name: string): void {
    this.attributes.delete(name);
  }
  querySelector(): null {
    return null;
  }
  appendChild(child: Fake): Fake {
    this.children.push(child);
    return child;
  }
  append(...children: Fake[]): void {
    this.children.push(...children);
  }
  replaceChildren(...children: Fake[]): void {
    this.children = children;
  }
  get textContent(): string {
    return this.text + this.children.map((child) => child.textContent).join('');
  }
  set textContent(text: string) {
    this.children = [];
    this.text = text;
  }
}

function find(within: unknown, name: string): Fake | undefined {
  for (const child of (within as Fake).children) {
    const is = child.attributes.get('aria-label') === name || (child.attributes.get('type') === 'button' && child.textContent === name);
    const found = is ? child : find(child, name);
    if (found !== undefined) {
      return found;
    }
  }
  return undefined;
}

/** Presses what a screen reader calls `name`, or what says so. */
function press(within: unknown, name: string): void {
  const found = find(within, name);
  assert.ok(found, `there is no ${name}`);
  found.dispatchEvent(new Event('click'));
}

const made = (text = ''): Fake => Object.assign(new Fake(), { text });
const asked: { id: number; method: string }[] = [];
Object.assign(globalThis, {
  HTMLButtonElement: Fake,
  window: new EventTarget(),
  document: Object.assign(new EventTarget(), {
    activeElement: null,
    createElement: () => made(),
    createElementNS: () => made(),
    createDocumentFragment: () => made(),
    createTextNode: made,
  }),
  acquireVsCodeApi: () => ({ postMessage: (message: { id: number; method: string }) => asked.push(message) }),
});

const turn = (): Promise<void> => new Promise((done) => setTimeout(done, 1));
const docs = (state: string): Record<string, unknown> => ({ name: 'docs', state, enabled: true, tools: state === 'connected' ? [{ name: 'read' }, { name: 'find' }] : [] });
const listed = (state: string): unknown => ({ servers: [docs(state)] });

/** Answers the request at `at` of those the page has made. */
async function answered(at: number, method: string, result: unknown): Promise<void> {
  const { settle } = await import('../../src/settings/page/host');
  const call = asked[at];
  assert.equal(call?.method, method);
  settle({ type: 'result', id: call.id, result });
  await turn();
}

async function page(): Promise<{ load: () => Promise<void>; told: (state: string) => void; answer: (at: number, result: unknown) => Promise<void>; seen: () => string }> {
  const { McpServers } = await import('../../src/settings/page/mcp');
  asked.length = 0;
  const servers = new McpServers(() => true, () => false);
  return {
    load: () => servers.load(),
    told: (state) => servers.told('mcp/changed', { name: 'docs', server: docs(state) }),
    answer: (at, result) => answered(at, 'mcp/list', result),
    seen: () => servers.element.textContent ?? '',
  };
}

test('a list from before a server connected does not take its tools away again', async () => {
  const { load, told, answer, seen } = await page();
  const loaded = load();
  told('connected');
  assert.match(seen(), /2 tools/);
  await answer(0, listed('starting'));
  assert.match(seen(), /2 tools/);
  await answer(1, listed('connected'));
  await loaded;
  assert.match(seen(), /2 tools/);
  assert.equal(asked.length, 2, 'asked again once, not for ever');
});

test('of two readings the later one is shown, in whichever order they are answered', async () => {
  const { load, answer, seen } = await page();
  const both = Promise.all([load(), load()]);
  await answer(1, listed('connected'));
  await answer(0, listed('starting'));
  await both;
  assert.match(seen(), /2 tools/);
});

test('a sign-in that is over before the browser was opened is not waited for', async () => {
  const { McpServers } = await import('../../src/settings/page/mcp');
  asked.length = 0;
  const servers = new McpServers(() => true, () => false);
  const loaded = servers.load();
  await answered(0, 'mcp/list', { servers: [{ ...docs('signInRequired'), problem: { action: 'signIn', message: 'Sign in first.' } }] });
  await loaded;
  press(servers.element, 'Sign In');
  servers.told('mcp/login_finished', { name: 'docs', outcome: 'signedIn' });
  await answered(1, 'mcp/login', { opened: true });
  assert.doesNotMatch(servers.element.textContent ?? '', /Waiting for the browser/);
});

const connections = (active: string): unknown => ({ active, connections: ['north', 'south'].map((name) => ({ name, label: name, model: 'm', hasKey: true })) });

test('a list of connections from before a change does not undo it on the page', async () => {
  const { Connections } = await import('../../src/settings/page/connections');
  asked.length = 0;
  const page = new Connections(() => true);
  const first = page.load();
  await answered(0, 'connections/list', connections('north'));
  await first;
  // The models of a connection were read, so the list is asked for; then another one is chosen.
  page.changedElsewhere();
  press(page.element, 'Use south');
  await answered(2, 'connections/activate', connections('south'));
  await answered(1, 'connections/list', connections('north'));
  assert.ok(find(page.element, 'Use north'), 'south is in use');
  await answered(3, 'connections/list', connections('south'));
  assert.ok(find(page.element, 'Use north'), 'south is in use');
});

test('a list that arrives late does not close the form that was opened meanwhile', async () => {
  const { Connections } = await import('../../src/settings/page/connections');
  asked.length = 0;
  const page = new Connections(() => true);
  const first = page.load();
  await answered(0, 'connections/list', connections('north'));
  await first;
  page.changedElsewhere();
  press(page.element, 'Edit north');
  assert.match(page.element.textContent ?? '', /Test Connection/);
  const form = page.element.textContent;
  await answered(1, 'connections/list', connections('north'));
  assert.equal(page.element.textContent, form);
});

test('a folder that may always be read is taken back with one press', async () => {
  const { Behavior } = await import('../../src/settings/page/behavior');
  asked.length = 0;
  const page = new Behavior('behavior');
  const setting = (value: string[], editable = true): unknown => ({ settings: [{ key: 'readableFolders', value, editable, source: 'user' }], files: [] });
  const load = page.load();
  await answered(0, 'settings/get', setting(['/srv/sdk', '/srv/ci']));
  await load;
  press(page.element, 'Remove /srv/sdk');
  assert.deepEqual((asked[1] as { params?: unknown }).params, { key: 'readableFolders', value: ['/srv/ci'] });
  const again = page.load();
  await answered(2, 'settings/get', setting(['/srv/ci']));
  await again;
  press(page.element, 'Remove /srv/ci');
  // The last one leaves nothing set.
  assert.deepEqual((asked[3] as { params?: unknown }).params, { key: 'readableFolders', value: null });
  press(page.element, 'Add a readable folder');
  assert.equal((asked[4] as { type?: string }).type, 'browse');
});

test('of two readings of the settings the later one is shown', async () => {
  const { Behavior } = await import('../../src/settings/page/behavior');
  asked.length = 0;
  const page = new Behavior('behavior');
  const setting = (value: boolean): unknown => ({ settings: [{ key: 'discoverModels', value, editable: true, source: value ? 'user' : 'default' }], files: [] });
  const both = Promise.all([page.load(), page.load()]);
  await answered(1, 'settings/get', setting(true));
  const now = page.element.textContent;
  await answered(0, 'settings/get', setting(false));
  await both;
  assert.equal(page.element.textContent, now);
});
