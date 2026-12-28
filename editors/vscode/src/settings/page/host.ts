// The one channel out of the settings page: requests to the extension host, each answered once.

import type { CallError, FromSettings, SettingsMethod, ToSettings } from '../../shared/settingsMessages';

interface VsCodeApi {
  postMessage(message: unknown): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

const api = acquireVsCodeApi();
const waiting = new Map<number, { done(result: unknown): void; failed(error: CallError): void }>();
let serial = 0;

export function post(message: FromSettings): void {
  api.postMessage(message);
}

/** A request the program refused, with what it said and why. */
export class Refused extends Error {
  readonly reason: string | undefined;
  readonly data: Record<string, unknown>;

  constructor(error: CallError) {
    super(error.message);
    this.reason = error.reason;
    this.data = error.data ?? {};
  }
}

function ask(message: (id: number) => FromSettings): Promise<unknown> {
  serial += 1;
  const id = serial;
  return new Promise((done, failed) => {
    waiting.set(id, { done, failed: (error) => failed(new Refused(error)) });
    post(message(id));
  });
}

/** Calls one of the program's own methods. */
export function call(method: SettingsMethod, params: Record<string, unknown> = {}): Promise<unknown> {
  return ask((id) => ({ type: 'call', id, method, params }));
}

/** A file or folder of this machine, chosen in the editor's dialog; `undefined` if none was. */
export async function browse(what: 'file' | 'folder'): Promise<string | undefined> {
  const answer = await ask((id) => ({ type: 'browse', id, what }));
  const path = typeof answer === 'object' && answer !== null ? (answer as { path?: unknown }).path : undefined;
  return typeof path === 'string' ? path : undefined;
}

/** Takes an answer of the host; says whether the message was one. */
export function settle(message: ToSettings): boolean {
  if (message.type !== 'result') {
    return false;
  }
  const asked = waiting.get(message.id);
  waiting.delete(message.id);
  if (message.error !== undefined) {
    asked?.failed(message.error);
  } else {
    asked?.done(message.result);
  }
  return true;
}

export function said(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
