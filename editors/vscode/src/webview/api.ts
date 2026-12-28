// The one channel out of the page: messages to the extension host.

import type { FromView } from '../shared/messages';

interface VsCodeApi {
  postMessage(message: unknown): void;
  getState(): unknown;
  setState(state: unknown): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

const api = acquireVsCodeApi();

export function send(message: FromView): void {
  api.postMessage(message);
}

/** The unsent prompt, kept while the view is hidden. Nothing else is stored in the page. */
export function draft(): string {
  const state = api.getState();
  const text = typeof state === 'object' && state !== null ? (state as { draft?: unknown }).draft : undefined;
  return typeof text === 'string' ? text : '';
}

export function keepDraft(text: string): void {
  api.setState({ draft: text });
}
