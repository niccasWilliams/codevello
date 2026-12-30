// A model that follows a script, spoken to like any OpenAI-compatible endpoint. It stands
// in for a real one so a run needs no key and no network, and the answers are known.

import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';

/** A name as a team would give its model, since it is what the pictures of a run show. */
export const MODEL = 'coder-32b';
/** What the endpoint lists: enough for the list of models to be one that is searched. */
export const MODELS = [MODEL, 'coder-7b', 'chat-large', 'chat-small', 'reason-xl', 'vision-m', 'draft-s', 'embed-v2', 'guard-1'] as const;
export const GUIDE = 'guide.md';
export const BEFORE = 'timeout = 30';
export const AFTER = 'timeout = 60';

/**
 * What is asked in a run. Each reads as somebody would write it, since the pictures of a
 * run show it; the model knows them by the words in `KNOWN`, and anything else gets the
 * plain answer.
 */
export const PROMPTS = {
  edit: 'Raise the timeout in the guide to 60 seconds.',
  hang: 'Go through the whole project and list what is never used.',
  plain: 'What does the guide say about waiting?',
  stream: 'Explain step by step how a request is retried.',
  slow: 'Which tests cover the guide?',
  restore: 'Put the timeout in the guide back to 30 seconds.',
  repeat: 'Repeat word for word what I sent you.',
  count: 'How many messages have I sent you in this chat?',
  command: 'Run the three steps of the release check.',
  status: 'What has changed since the last commit?',
  review: 'Raise the timeout to 60 seconds, as agreed in the review.',
  both: 'Raise the timeout, note the reason in the docs and check them.',
  read: 'Read me the guide as it is now.',
  taken: 'Which of your changes did I undo?',
  background: 'Start the watcher and leave it running.',
  picture: 'What is in this picture?',
  elsewhere: 'How does the payment SDK connect?',
  question: 'Set up a database for the tests, and ask me which one first.',
  long: 'Try the health route five times.',
} as const;

/** A file of one line, wider than any view, and the one value far inside it that `PROMPTS.long` changes. */
export const ROUTES = {
  file: 'routes.json',
  before: '"path":"/health","tries":2',
  after: '"path":"/health","tries":5',
  text: `[${Array.from({ length: 40 }, (_, index) => `{"path":"/${index === 30 ? 'health' : `service-${index + 1}`}","tries":2}`).join(',')}]\n`,
} as const;

/** What the model asks for `PROMPTS.question`, and the answers it offers. */
export const QUESTION = {
  question: 'Which database should the tests run against?',
  options: [
    { label: 'Postgres', description: 'What production runs. Slower to start.' },
    { label: 'SQLite', description: 'In memory and fast, but not what production runs.' },
  ],
} as const;

/** The words a prompt is known by. A prompt may be longer than these, as a pasted text is. */
const KNOWN = {
  hang: 'never used',
  stream: 'step by step',
  slow: 'Which tests cover',
  restore: 'back to 30 seconds',
  repeat: 'word for word',
  count: 'How many messages',
  command: 'release check',
  status: 'since the last commit',
  review: 'agreed in the review',
  both: 'note the reason',
  read: 'Read me',
  taken: 'did I undo',
  background: 'leave it running',
  picture: 'in this picture',
  elsewhere: 'payment SDK',
  question: 'ask me which one',
  long: 'health route',
  edit: 'timeout',
} as const;

/**
 * Three lines, two seconds apart. `sh` and PowerShell read this the same way: in the
 * latter `echo` and `sleep` are other names for `Write-Output` and `Start-Sleep`.
 */
export const COMMAND = 'echo one; sleep 2; echo two; sleep 2; echo three';
/** A command that prints a line and then stays, as a watcher or a server does. */
export const WATCH = 'echo watching; sleep 120';
/** A file one answer creates, and a command that goes into the folder of that file. */
export const NOTES = 'docs/notes.md';
export const CHECK = 'cd docs; echo checked; sleep 1';
/** A single everyday command, for which the program offers to allow others that begin like it. */
export const STATUS = 'git status --short';
/** The folder of the project, which is what the view calls it. */
export const FOLDER = 'checkout-service';

/** A repository beside the project, and the file of it that `PROMPTS.elsewhere` is about. */
export const OTHER = { folder: 'payment-sdk', file: 'README.md', text: '# Payment SDK\n\nCall `connect()` once and keep the client.\n' } as const;

/** The first paragraph of a streamed answer, which is complete while the rest still grows. */
export const STREAM_OPENING = 'A first paragraph that is complete.';
/** A streamed answer gets a piece this often, for this long, unless it is stopped. */
const STREAM_EVERY_MS = 20;
const STREAM_PIECES = 500;

export const ANSWERS = {
  plain: 'The guide sets one value, the **timeout** of a request in seconds:\n\n```toml\ntimeout = 30\n```',
  edited: 'Done. The guide has the new timeout.',
  rejected: 'Understood. I left the guide as it is.',
  ran: 'All three steps of the release check ran.',
  watching: 'The watcher runs in the background now.',
  /** To `PROMPTS.picture`: how many images came with the message. */
  pictures: (images: number): string => `I was sent ${images} image with this.`,
  status: 'Nothing I can tell: this folder is not under version control yet.',
  /** To `PROMPTS.question`, once the user answered: `told` is what the program said of the answer. */
  chosen: (told: string): string => `Then the tests run against ${told.replace(/^The user answered: /, '')}.`,
  slow: 'None so far: no test in this project reads `guide.md`.',
  /** To `PROMPTS.review`, whose request fails once: how often the model was told of each thing. */
  repeated: (messages: number, steps: number): string => `The timeout is 60 seconds now. I needed ${messages} message and ${steps} step for it.`,
  both: 'The timeout is raised, and `docs/notes.md` says why.',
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
  model: MODEL,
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

/** The steps of `PROMPTS.both`: change a file, create one, run a command in its folder. */
function both(steps: number): string[] {
  const calls = [
    call('edit_file', { path: GUIDE, old_text: BEFORE, new_text: AFTER }),
    call('write_file', { path: NOTES, content: 'The timeout follows the slowest of our services.\n' }),
    call('run_shell', { command: CHECK }),
  ];
  return calls[steps] ?? text(ANSWERS.both);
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
  const steps = messages.slice(messages.lastIndexOf(prompt as Message)).filter((message) => message.role === 'tool').length;
  if (asked.includes(KNOWN.both)) {
    return both(steps);
  }
  if (asked.includes(KNOWN.review) && steps > 0) {
    return text(ANSWERS.repeated(messages.filter((message) => message.role === 'user').length, steps));
  }
  if (asked.includes(KNOWN.read)) {
    return steps === 0 ? call('read_file', { path: GUIDE }) : text(String(last?.content));
  }
  if (asked.includes(KNOWN.elsewhere)) {
    return steps === 0 ? call('read_file', { path: `../${OTHER.folder}/${OTHER.file}` }) : text(String(last?.content));
  }
  if (asked.includes(KNOWN.question)) {
    return steps === 0 ? call('ask_user', QUESTION) : text(ANSWERS.chosen(typeof last?.content === 'string' ? last.content : ''));
  }
  if (asked.includes(KNOWN.taken)) {
    const told = messages.map((message) => (typeof message.content === 'string' ? message.content : '')).filter((said) => said.includes('took back'));
    return text(told.join('\n\n'));
  }
  if (last?.role === 'tool') {
    // The program says in the result of a tool that the user rejected it.
    const rejected = JSON.stringify(last.content ?? '').includes('The user rejected');
    const ran = asked.includes(KNOWN.background) ? ANSWERS.watching : asked.includes(KNOWN.command) ? ANSWERS.ran : undefined;
    return text(asked.includes(KNOWN.status) ? ANSWERS.status : (ran ?? (rejected ? ANSWERS.rejected : ANSWERS.edited)));
  }
  if (asked.includes(KNOWN.status)) {
    return call('run_shell', { command: STATUS });
  }
  if (asked.includes(KNOWN.count)) {
    return text(ANSWERS.count(messages.filter((message) => message.role === 'user').length));
  }
  if (asked.includes(KNOWN.command)) {
    return call('run_shell', { command: COMMAND });
  }
  if (asked.includes(KNOWN.picture)) {
    const parts: unknown[] = Array.isArray(prompt?.content) ? prompt.content : [];
    return text(ANSWERS.pictures(parts.filter((part) => JSON.stringify(part).includes('"image_url"')).length));
  }
  if (asked.includes(KNOWN.background)) {
    return call('run_shell', { command: WATCH, background: true });
  }
  if (asked.includes(KNOWN.long)) {
    return call('edit_file', { path: ROUTES.file, old_text: ROUTES.before, new_text: ROUTES.after });
  }
  if (asked.includes(KNOWN.restore)) {
    return call('edit_file', { path: GUIDE, old_text: AFTER, new_text: BEFORE });
  }
  if (asked.includes(KNOWN.slow)) {
    return text(ANSWERS.slow);
  }
  if (asked.includes(KNOWN.repeat)) {
    return text(typeof prompt?.content === 'string' ? prompt.content : asked);
  }
  if (asked.includes(KNOWN.hang)) {
    return undefined;
  }
  if (asked.includes(KNOWN.edit)) {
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

async function answer(request: IncomingMessage, response: ServerResponse, models: readonly string[], failing: { due: boolean }): Promise<void> {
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
  // Every other request after the step of this prompt fails, as with an endpoint that is full.
  if (sent.messages?.at(-1)?.role === 'tool' && JSON.stringify(sent.messages.findLast((message) => message.role === 'user')).includes(KNOWN.review)) {
    failing.due = !failing.due;
    if (failing.due) {
      response.writeHead(400, { 'content-type': 'application/json' });
      response.end(JSON.stringify({ error: { message: 'The model is being replaced. Try again in a moment.' } }));
      return;
    }
  }
  const chunks = reply(sent.messages ?? []);
  response.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' });
  const newest = JSON.stringify(sent.messages?.at(-1)?.content ?? '');
  if (newest.includes(KNOWN.stream)) {
    return stream(response);
  }
  if (newest.includes(KNOWN.slow)) {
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
export function startModel(models: readonly string[] = MODELS): Promise<Model> {
  const failing = { due: false };
  const server: Server = createServer((request, response) => {
    answer(request, response, models, failing).catch(() => response.destroy());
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
