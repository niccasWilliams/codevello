// The list of MCP servers of the settings page, on just enough of a document to be drawn.

import assert from 'node:assert/strict';
import { test } from 'node:test';

class Fake extends EventTarget {
  children: Fake[] = [];
  text = '';
  dataset = {};
  classList = { add: () => undefined, remove: () => undefined, toggle: () => undefined };
  setAttribute(): void {}
  removeAttribute(): void {}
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

const made = (text = ''): Fake => Object.assign(new Fake(), { text });
const asked: { id: number; method: string }[] = [];
Object.assign(globalThis, {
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

async function page(): Promise<{ load: () => Promise<void>; told: (state: string) => void; answer: (at: number, result: unknown) => Promise<void>; seen: () => string }> {
  const { McpServers } = await import('../../src/settings/page/mcp');
  const { settle } = await import('../../src/settings/page/host');
  asked.length = 0;
  const servers = new McpServers(() => true, () => false);
  return {
    load: () => servers.load(),
    told: (state) => servers.told('mcp/changed', { name: 'docs', server: docs(state) }),
    answer: async (at, result) => {
      const call = asked[at];
      assert.equal(call?.method, 'mcp/list', `the list is asked for ${at + 1} times`);
      settle({ type: 'result', id: call.id, result });
      await turn();
    },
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
