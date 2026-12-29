// The codevello program as the chats of a window meet it, in a few lines of Node: it opens
// chats, answers prompts or leaves them running, and does what a test asks for. Node runs the
// file `acp` in its folder, which is how the extension starts the program: `<program> acp`.

import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

/** What a test can ask of it besides the protocol, as methods of its own. */
export type Order =
  /** Leaves requests of this kind unanswered until `test/release`. */
  | { readonly method: 'test/hold'; readonly params: { readonly what: string } }
  | { readonly method: 'test/release'; readonly params: { readonly what: string } }
  /** Refuses requests of this kind for `reason`; without one it takes them again. */
  | { readonly method: 'test/refuse'; readonly params: { readonly what: string; readonly reason?: string } }
  /** Says something about a chat. */
  | { readonly method: 'test/tell'; readonly params: Record<string, unknown> }
  /** Ends the answers that run. */
  | { readonly method: 'test/end'; readonly params: Record<string, never> }
  /** Answers with every request and notification it was sent so far. */
  | { readonly method: 'test/calls'; readonly params: Record<string, never> };

export interface Call {
  readonly method: string;
  readonly params: Record<string, unknown>;
}

const SOURCE = `
const lines = require('node:readline').createInterface({ input: process.stdin });
const say = (message) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\\n');
const calls = [];
const held = new Map();
const refused = new Map(REFUSED);
const running = [];
let next = 1;
const greeting = {
  protocolVersion: 1,
  agentInfo: { name: 'codevello', title: 'Codevello', version: '0.0.0' },
  agentCapabilities: {
    loadSession: true,
    promptCapabilities: { image: true, embeddedContext: true, _meta: { 'codevello/files': { maxBytes: 8388608 } } },
    sessionCapabilities: { close: {}, list: {}, delete: {} },
    _meta: { 'codevello/extensions': { chats: 1, ...OFFERED }, 'codevello/chats': { maxOpen: 12, maxRunning: 4 } },
  },
};
const answers = {
  initialize: () => greeting,
  'session/new': () => ({ sessionId: 's' + next++, configOptions: [] }),
  'session/load': () => ({ configOptions: [] }),
  'session/list': () => ({ sessions: [] }),
  // A chat that is closed while it is loaded is not opened any more, and its request says so.
  'session/close': ({ sessionId }) => {
    const loads = held.get('session/load') ?? [];
    for (const load of loads.filter((one) => one.sessionId === sessionId)) {
      loads.splice(loads.indexOf(load), 1);
      say({ id: load.id, error: { code: -32800, message: 'The chat was closed while it was loaded.' } });
    }
    return {};
  },
  '_codevello/context/get': () => ({ connection: 'local' }),
  // An answer runs until it is stopped: what a test is about happens meanwhile.
  'session/prompt': (_, id) => void running.push(id),
};
const own = {
  'test/hold': ({ what }) => void held.set(what, []),
  'test/release': ({ what }) => { const waiting = held.get(what) ?? []; held.delete(what); waiting.forEach((one) => one.answer()); },
  'test/refuse': ({ what, reason }) => void (reason === undefined ? refused.delete(what) : refused.set(what, reason)),
  'test/tell': (update) => say({ method: 'session/update', params: update }),
  'test/end': () => running.splice(0).forEach((id) => say({ id, result: { stopReason: 'end_turn' } })),
  'test/calls': () => ({ calls }),
};
lines.on('line', (line) => {
  const { id, method, params } = JSON.parse(line);
  if (method === undefined) { return; }
  if (method.startsWith('_codevello/test/')) {
    const name = method.slice('_codevello/'.length);
    return say({ id, result: own[name](params) ?? {} });
  }
  calls.push({ method, params });
  if (id === undefined) { return; }
  const answer = () => {
    const why = refused.get(method);
    if (why !== undefined) { return say({ id, error: { code: -32600, message: 'Refused: ' + why, data: { reason: why } } }); }
    if (method in answers) { const result = answers[method](params, id); if (result !== undefined) { say({ id, result }); } }
    else { say({ id, error: { code: -32601, message: 'Method not found: ' + method } }); }
  };
  if (held.has(method)) { held.get(method).push({ id, sessionId: params.sessionId, answer }); } else { answer(); }
});
lines.on('close', () => process.exit(0));
`;

/**
 * Puts the program where the extension starts it from, and says which program to name for
 * that. `refused` is what it refuses from its start on, with the reason, and `offered` what
 * it says it can do besides holding several chats.
 */
export function programIn(folder: string, refused: Readonly<Record<string, string>> = {}, offered: readonly string[] = ['messages']): string {
  const extensions = Object.fromEntries(offered.map((name) => [name, 1]));
  writeFileSync(join(folder, 'acp'), SOURCE.replace('REFUSED', JSON.stringify(Object.entries(refused))).replace('OFFERED', JSON.stringify(extensions)));
  return process.execPath;
}
