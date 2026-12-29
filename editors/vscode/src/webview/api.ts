// The one channel out of the page: messages to the extension host.

import { withRequest } from '../shared/draft';
import { type FromView, MAX_PROMPT_CHARS } from '../shared/messages';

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
  /** When the prompt was written, in the count of `keepDraft`. */
  readonly at?: number;
}

function kept(): Kept {
  const state = api.getState();
  const { chat, draft, at } = typeof state === 'object' && state !== null ? (state as { chat?: unknown; draft?: unknown; at?: unknown }) : {};
  return { ...(typeof chat === 'string' ? { chat } : {}), ...(typeof draft === 'string' ? { draft } : {}), ...(typeof at === 'number' ? { at } : {}) };
}

/** The chat this page shows, as the host named it. */
let chat = kept().chat;

/** The last prompt written here, by chat: the host may not have it yet when it draws that chat. */
const written = new Map<string, { readonly text: string; readonly at: number }>();
let last = kept().at ?? 0;
if (chat !== undefined && last > 0) {
  written.set(chat, { text: kept().draft ?? '', at: last });
}

/** A prompt this page kept before the host kept prompts: one that belongs to no chat yet. */
let unclaimed = chat === undefined ? (kept().draft ?? '') : '';

/**
 * Sends what the user did, with the chat it was done in. The host shows one chat after
 * another in the same page, and an answer must never reach a chat it was not given in.
 */
export function send(message: FromView): void {
  api.postMessage(chat === undefined ? message : { ...message, chat });
}

/** Whether the page shows this chat. */
export function shows(key: string | undefined): boolean {
  return key === chat;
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
 * The prompt that belongs to no chat yet, for the first one whose prompt the host names. The
 * page may have been told which chat it shows before that. It is given out once.
 */
export function claimDraft(): string {
  const text = unclaimed;
  unclaimed = '';
  return text;
}

/** Keeps the prompt here for the first moment of a page that comes back, and in the host for good. */
export function keepDraft(text: string): void {
  unclaimed = chat === undefined ? text : '';
  // The clock lets the count go on in the next page, which knows nothing of this one.
  last = Math.max(Date.now(), last + 1);
  if (chat !== undefined) {
    written.set(chat, { text, at: last });
  }
  api.setState({ ...(chat === undefined ? {} : { chat }), draft: text, at: last });
  // One the host would not take stays here alone, which the line above the prompt says.
  if (text.length <= MAX_PROMPT_CHARS) {
    send({ type: 'draft', text, at: last });
  }
}

/**
 * What belongs into the prompt of the chat that is shown, when the host says it is `draft`.
 * What was written here since the host last `heard` of it is newer, and stays, with what was
 * `returned` to the prompt below it. `tell` says that the host does not have it like this.
 */
export function promptOf(draft: string, heard: number, returned: readonly string[] = []): { readonly text: string; readonly tell: boolean } {
  last = Math.max(last, heard);
  const own = chat === undefined ? undefined : written.get(chat);
  if (own !== undefined && own.at > heard) {
    return { text: returned.reduce(withRequest, own.text), tell: true };
  }
  const before = chat === undefined ? '' : claimDraft();
  return { text: withRequest(draft, before), tell: before !== '' };
}
