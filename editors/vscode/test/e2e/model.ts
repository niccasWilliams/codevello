// A model that follows a script, spoken to like any OpenAI-compatible endpoint. It stands
// in for a real one so a run needs no key and no network, and the answers are known.

import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';

export const MODEL = 'scripted';
export const GUIDE = 'guide.md';
export const BEFORE = 'timeout = 30';
export const AFTER = 'timeout = 60';

/** What a prompt has to contain for the model to act; anything else gets a plain answer. */
export const PROMPTS = {
  edit: 'Raise the timeout in the guide to 60 seconds.',
  hang: 'Think about this and never finish (hang).',
  plain: 'Say hello.',
  stream: 'Count for me, one word at a time (stream).',
  slow: 'Take a moment before you answer (slow).',
  restore: 'Put the guide back to what it said (restore).',
  repeat: 'Say back what I sent you (repeat).',
  count: 'How many messages have I sent you in this chat (count)?',
  command: 'Print three lines, slowly (command).',
} as const;

/**
 * Three lines, two seconds apart. `sh` and PowerShell read this the same way: in the
 * latter `echo` and `sleep` are other names for `Write-Output` and `Start-Sleep`.
 */
export const COMMAND = 'echo one; sleep 2; echo two; sleep 2; echo three';

/** The first paragraph of a streamed answer, which is complete while the rest still grows. */
export const STREAM_OPENING = 'A first paragraph that is complete.';
/** A streamed answer gets a piece this often, for this long, unless it is stopped. */
const STREAM_EVERY_MS = 20;
const STREAM_PIECES = 500;

export const ANSWERS = {
  plain: 'Hello. I am the **scripted** model:\n\n```toml\ntimeout = 30\n```',
  edited: 'The guide now says 60 seconds.',
  slow: 'That took a moment.',
  /** To `PROMPTS.count`, which a chat that was opened again answers from all that was said in it. */
  count: (messages: number): string => `You have sent me ${messages} messages.`,
} as const;
/** How long the answer to `PROMPTS.slow` takes to begin. */
const SLOW_MS = 1_200;

/**
 * A small project for the picture in the README, and the change asked for in it. Run with
 * `npm run test:e2e -- readme` and a folder for pictures.
 */
export const SAMPLE = {
  folder: 'shop',
  file: 'src/shipping.ts',
  files: {
    'src/shipping.ts': [
      'export const FREE_SHIPPING_FROM = 100;',
      'export const STANDARD_RATE = 4.9;',
      '',
      '/** What shipping an order costs, in euros. */',
      'export function shippingCost(total: number): number {',
      '  if (total >= FREE_SHIPPING_FROM) {',
      '    return 0;',
      '  }',
      '  return STANDARD_RATE;',
      '}',
      '',
    ].join('\n'),
    'src/shipping.test.ts': [
      "import assert from 'node:assert/strict';",
      "import { test } from 'node:test';",
      "import { shippingCost } from './shipping';",
      '',
      "test('orders ship free from the limit on', () => {",
      '  assert.equal(shippingCost(100), 0);',
      '  assert.equal(shippingCost(99.99), 4.9);',
      '});',
      '',
    ].join('\n'),
    'package.json': '{\n  "name": "shop",\n  "private": true,\n  "scripts": { "test": "node --test" }\n}\n',
  },
  connection: 'team',
  model: 'coder-32b',
  prompt: 'Orders should ship free from 50 euros, not 100.',
  found: 'The limit is the constant `FREE_SHIPPING_FROM` in `src/shipping.ts`. I will lower it to 50.',
  before: 'FREE_SHIPPING_FROM = 100',
  after: 'FREE_SHIPPING_FROM = 50',
  done: 'Orders from 50 euros now ship free. The test in `src/shipping.test.ts` still checks the old limit.',
} as const;

interface Message {
  readonly role?: unknown;
  readonly content?: unknown;
}

function chunk(delta: unknown, finish: string | null = null): string {
  return `data: ${JSON.stringify({ choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`;
}

function usage(): string {
  const counted = { prompt_tokens: 1200, completion_tokens: 40, total_tokens: 1240 };
  return `data: ${JSON.stringify({ choices: [], usage: counted })}\n\ndata: [DONE]\n\n`;
}

function text(content: string): string[] {
  const middle = Math.ceil(content.length / 2);
  return [
    chunk({ role: 'assistant', content: content.slice(0, middle) }),
    chunk({ content: content.slice(middle) }),
    chunk({}, 'stop'),
    usage(),
  ];
}

/** Every call carries the same id, as some endpoints number theirs from one in each answer. */
function call(name: string, args: unknown, said = ''): string[] {
  const made = { index: 0, id: 'call_1', type: 'function', function: { name, arguments: JSON.stringify(args) } };
  const before = said === '' ? [] : [chunk({ role: 'assistant', content: said })];
  return [...before, chunk({ role: 'assistant', tool_calls: [made] }), chunk({}, 'tool_calls'), usage()];
}

/** The steps of the change in the sample project: read, propose, sum up. */
function sample(steps: number): string[] {
  if (steps === 0) {
    return call('read_file', { path: SAMPLE.file });
  }
  if (steps === 1) {
    return call('edit_file', { path: SAMPLE.file, old_text: SAMPLE.before, new_text: SAMPLE.after }, SAMPLE.found);
  }
  return text(SAMPLE.done);
}

/** The reply to a conversation, or `undefined` to leave the request open. */
function reply(messages: readonly Message[]): string[] | undefined {
  const last = messages.at(-1);
  const prompt = messages.findLast((message) => message.role === 'user');
  const asked = JSON.stringify(prompt?.content ?? '');
  if (asked.includes(SAMPLE.prompt)) {
    const since = messages.slice(messages.lastIndexOf(prompt as Message));
    return sample(since.filter((message) => message.role === 'tool').length);
  }
  if (last?.role === 'tool') {
    return text(ANSWERS.edited);
  }
  if (asked.includes('(count)')) {
    return text(ANSWERS.count(messages.filter((message) => message.role === 'user').length));
  }
  if (asked.includes('(command)')) {
    return call('run_shell', { command: COMMAND });
  }
  if (asked.includes('(restore)')) {
    return call('edit_file', { path: GUIDE, old_text: AFTER, new_text: BEFORE });
  }
  if (asked.includes('(slow)')) {
    return text(ANSWERS.slow);
  }
  if (asked.includes('(repeat)')) {
    return text(typeof prompt?.content === 'string' ? prompt.content : asked);
  }
  if (asked.includes('(hang)')) {
    return undefined;
  }
  if (asked.includes('timeout')) {
    return call('edit_file', { path: GUIDE, old_text: BEFORE, new_text: AFTER });
  }
  return text(ANSWERS.plain);
}

function body(request: IncomingMessage): Promise<string> {
  return new Promise((resolve, reject) => {
    const parts: Buffer[] = [];
    request.on('data', (part: Buffer) => parts.push(part));
    request.on('end', () => resolve(Buffer.concat(parts).toString('utf8')));
    request.on('error', reject);
  });
}

/** An answer that grows piece by piece, the way a model writes, until it is cut off. */
function stream(response: ServerResponse): void {
  response.write(chunk({ role: 'assistant', content: `${STREAM_OPENING}\n\n` }));
  let pieces = 0;
  const timer = setInterval(() => {
    pieces += 1;
    if (pieces > STREAM_PIECES) {
      clearInterval(timer);
      response.write(chunk({}, 'stop'));
      response.end(usage());
      return;
    }
    response.write(chunk({ content: `word${pieces} ` }));
  }, STREAM_EVERY_MS);
  response.on('close', () => clearInterval(timer));
}

async function answer(request: IncomingMessage, response: ServerResponse, models: readonly string[]): Promise<void> {
  if (request.method === 'GET' && request.url?.endsWith('/models') === true) {
    response.writeHead(200, { 'content-type': 'application/json' });
    response.end(JSON.stringify({ object: 'list', data: models.map((id) => ({ id, object: 'model', max_model_len: 128_000 })) }));
    return;
  }
  if (request.method !== 'POST' || request.url?.endsWith('/chat/completions') !== true) {
    response.writeHead(404, { 'content-type': 'application/json' });
    response.end(JSON.stringify({ error: { message: 'not found' } }));
    return;
  }
  const sent = JSON.parse(await body(request)) as { messages?: Message[] };
  const chunks = reply(sent.messages ?? []);
  response.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' });
  const newest = JSON.stringify(sent.messages?.at(-1)?.content ?? '');
  if (newest.includes('(stream)')) {
    return stream(response);
  }
  if (newest.includes('(slow)')) {
    await new Promise((later) => setTimeout(later, SLOW_MS));
  }
  if (chunks === undefined) {
    // Open until the program gives up on it, which is what stopping a turn has to do.
    response.write(chunk({ role: 'assistant', content: '' }));
    return;
  }
  for (const part of chunks) {
    response.write(part);
  }
  response.end();
}

export interface Model {
  readonly baseUrl: string;
  close(): void;
}

/** `models` are the ones the endpoint lists, each with the length of its context window. */
export function startModel(models: readonly string[] = [MODEL]): Promise<Model> {
  const server: Server = createServer((request, response) => {
    answer(request, response, models).catch(() => response.destroy());
  });
  return new Promise((resolve) => {
    // Loopback only, on a port the system picks.
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address() as AddressInfo;
      resolve({
        baseUrl: `http://127.0.0.1:${port}/v1`,
        close: () => {
          server.closeAllConnections();
          server.close();
        },
      });
    });
  });
}
