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

function ask(message: (id: number) => FromWorkbench, open?: Set<number>): Promise<unknown> {
  serial += 1;
  const id = serial;
  open?.add(id);
  return new Promise((done, failed) => {
    waiting.set(id, {
      done: (result) => (open?.delete(id), done(result)),
      failed: (failure) => (open?.delete(id), failed(new Refused(failure))),
    });
    post(message(id));
  });
}

/** Looks something up. Nothing changes by it. */
export function read(method: ReadMethod, params: Record<string, unknown> = {}, folder?: string): Promise<unknown> {
  return ask((id) => ({ type: 'read', id, method, params, ...(folder === undefined ? {} : { in: folder }) }));
}

export function preview(request: ActionRequest): Promise<unknown> {
  return ask((id) => ({ type: 'preview', id, request }));
}

/** Whether nobody waited any more when this ended: then there is nothing to say about it. */
export function calledOff(error: unknown): boolean {
  return failureOf(error).reason === 'cancelled';
}

/**
 * The questions of one place on the page. When the place is left, what is still open is
 * called off: the program stops working on it, and whoever asked hears `cancelled` and says
 * nothing. A change that runs is never asked through this, and never called off.
 */
export class Asks {
  private readonly open = new Set<number>();

  /** `folder` is another repository to read about; the host takes only one the program named on the map. */
  read(method: ReadMethod, params: Record<string, unknown> = {}, folder?: string): Promise<unknown> {
    return ask((id) => ({ type: 'read', id, method, params, ...(folder === undefined ? {} : { in: folder }) }), this.open);
  }

  /** `folder` is another repository a step of a plan is for; the host takes only one the program named. */
  preview(request: ActionRequest, folder?: string): Promise<unknown> {
    return ask((id) => ({ type: 'preview', id, request, ...(folder === undefined ? {} : { in: folder }) }), this.open);
  }

  /** How many are still open. */
  get size(): number {
    return this.open.size;
  }

  drop(): void {
    for (const id of [...this.open]) {
      const asked = waiting.get(id);
      waiting.delete(id);
      post({ type: 'cancel', id });
      asked?.failed({ reason: 'cancelled', message: '' });
    }
    this.open.clear();
  }
}

/** `again` opens a chat also for a task that has one open already. */
export function run(previewId: string, typed?: string, again = false): Promise<unknown> {
  return ask((id) => ({ type: 'run', id, preview: previewId, ...(typed === undefined ? {} : { typed }), ...(again ? { again: true } : {}) }));
}

/** What would become of the tasks of a change that is shown, as things are now. Nothing changes by it. */
export function ahead(previewId: string): Promise<unknown> {
  return ask((id) => ({ type: 'ahead', id, preview: previewId }));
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
