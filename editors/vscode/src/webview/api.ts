// The one channel out of the page: messages to the extension host.

import type { FromView } from '../shared/messages';

interface VsCodeApi {
  postMessage(message: unknown): void;
  getState(): unknown;
  setState(state: unknown): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

const api = acquireVsCodeApi();

interface Kept {
  readonly chat?: string;
  readonly draft?: string;
}

function kept(): Kept {
  const state = api.getState();
  const { chat, draft } = typeof state === 'object' && state !== null ? (state as { chat?: unknown; draft?: unknown }) : {};
  return { ...(typeof chat === 'string' ? { chat } : {}), ...(typeof draft === 'string' ? { draft } : {}) };
}

/** The chat this page shows, as the host named it. */
let chat = kept().chat;

/**
 * Sends what the user did, with the chat it was done in. The host shows one chat after
 * another in the same page, and an answer must never reach a chat it was not given in.
 */
export function send(message: FromView): void {
  api.postMessage(chat === undefined ? message : { ...message, chat });
}

/** The page shows this chat from here on. A tab the editor restores says by it which chat it was. */
export function showing(key: string | undefined): void {
  if (key !== chat) {
    chat = key;
    api.setState({ ...(key === undefined ? {} : { chat: key }), draft: '' });
  }
}

/** The unsent prompt, kept while the view is hidden. Nothing else is stored in the page. */
export function draft(): string {
  return kept().draft ?? '';
}

/**
 * A prompt this page kept before the host kept prompts: one that belongs to no chat yet.
 * It is handed to the chat the page shows first, and is not lost to an update.
 */
export function unclaimedDraft(): string {
  const state = kept();
  return state.chat === undefined ? (state.draft ?? '') : '';
}

/** Keeps the prompt here for the first moment of a page that comes back, and in the host for good. */
export function keepDraft(text: string): void {
  api.setState({ ...(chat === undefined ? {} : { chat }), draft: text });
  send({ type: 'draft', text });
}
