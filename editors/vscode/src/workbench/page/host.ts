// The one channel out of the workbench page: requests to the extension host, each answered
// once. The page never talks to the program itself, and never sees a token again.

import type { ActionRequest } from '../../shared/workbench';
import type { Failure, FromWorkbench, ReadMethod, ToWorkbench } from '../../shared/workbenchMessages';

interface VsCodeApi {
  postMessage(message: unknown): void;
  getState(): unknown;
  setState(state: unknown): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

const api = acquireVsCodeApi();
const waiting = new Map<number, { done(result: unknown): void; failed(failure: Failure): void }>();
let serial = 0;

export function post(message: FromWorkbench): void {
  api.postMessage(message);
}

/** Something the host or the program refused, with the reason the page can act on. */
export class Refused extends Error {
  readonly failure: Failure;

  constructor(failure: Failure) {
    super(failure.message);
    this.failure = failure;
  }
}

/** Why something failed, whatever was thrown. */
export function failureOf(error: unknown): Failure {
  return error instanceof Refused ? error.failure : { reason: 'other', message: error instanceof Error ? error.message : String(error) };
}

function ask(message: (id: number) => FromWorkbench): Promise<unknown> {
  serial += 1;
  const id = serial;
  return new Promise((done, failed) => {
    waiting.set(id, { done, failed: (failure) => failed(new Refused(failure)) });
    post(message(id));
  });
}

/** Looks something up. Nothing changes by it. */
export function read(method: ReadMethod, params: Record<string, unknown> = {}): Promise<unknown> {
  return ask((id) => ({ type: 'read', id, method, params }));
}

export function preview(request: ActionRequest): Promise<unknown> {
  return ask((id) => ({ type: 'preview', id, request }));
}

export function run(previewId: string, typed?: string): Promise<unknown> {
  return ask((id) => ({ type: 'run', id, preview: previewId, ...(typed === undefined ? {} : { typed }) }));
}

export function signIn(host: string, token: string): Promise<unknown> {
  return ask((id) => ({ type: 'signIn', id, host, token }));
}

export function signOut(host: string): Promise<unknown> {
  return ask((id) => ({ type: 'signOut', id, host }));
}

/** Takes an answer of the host; says whether the message was one. */
export function settle(message: ToWorkbench): boolean {
  if (message.type !== 'answer') {
    return false;
  }
  const asked = waiting.get(message.id);
  waiting.delete(message.id);
  if (message.failure !== undefined) {
    asked?.failed(message.failure);
  } else {
    asked?.done(message.result);
  }
  return true;
}

/** What the page keeps while its tab is closed and opened again: where it was, nothing else. */
export function kept(): Record<string, unknown> {
  const state = api.getState();
  return typeof state === 'object' && state !== null ? (state as Record<string, unknown>) : {};
}

export function keep(more: Record<string, unknown>): void {
  api.setState({ ...kept(), ...more });
}
