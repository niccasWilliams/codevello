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
} as const;

export const ANSWERS = {
  plain: 'Hello. I am the **scripted** model:\n\n```toml\ntimeout = 30\n```',
  edited: 'The guide now says 60 seconds.',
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
function call(name: string, args: unknown): string[] {
  const made = { index: 0, id: 'call_1', type: 'function', function: { name, arguments: JSON.stringify(args) } };
  return [chunk({ role: 'assistant', tool_calls: [made] }), chunk({}, 'tool_calls'), usage()];
}

/** The reply to a conversation, or `undefined` to leave the request open. */
function reply(messages: readonly Message[]): string[] | undefined {
  const last = messages.at(-1);
  const asked = JSON.stringify(messages.findLast((message) => message.role === 'user')?.content ?? '');
  if (last?.role === 'tool') {
    return text(ANSWERS.edited);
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

async function answer(request: IncomingMessage, response: ServerResponse): Promise<void> {
  if (request.method === 'GET' && request.url?.endsWith('/models') === true) {
    response.writeHead(200, { 'content-type': 'application/json' });
    response.end(JSON.stringify({ object: 'list', data: [{ id: MODEL, object: 'model' }] }));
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

export function startModel(): Promise<Model> {
  const server: Server = createServer((request, response) => {
    answer(request, response).catch(() => response.destroy());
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
