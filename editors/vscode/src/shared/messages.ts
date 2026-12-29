// The messages between the webview and the extension host. Those from the webview are
// checked field by field before anything acts on them: a webview is a web page.

import type { Change, ContextAnswer, Frame, Item, SettingsSection } from './model';
import { SETTINGS_SECTIONS } from './model';
import { isPart, type Strip, type WorkbenchPart } from './workbenchMessages';

export type ToView =
  /**
   * `now` is the clock of the extension host when this was sent. Times in items and in the
   * frame are of that clock, which need not be the one of the machine the view is drawn on.
   */
  | { readonly type: 'reset'; readonly frame: Frame; readonly items: readonly Item[]; readonly now?: number }
  | { readonly type: 'frame'; readonly frame: Frame; readonly now?: number }
  | { readonly type: 'changes'; readonly changes: readonly Change[] }
  | { readonly type: 'files'; readonly seq: number; readonly paths: readonly string[] }
  | { readonly type: 'context'; readonly seq: number; readonly answer: ContextAnswer }
  /** The list of models was asked for again; `error` says why there is no new one. */
  | { readonly type: 'models'; readonly error?: string }
  | { readonly type: 'focus' }
  /** Puts a request or mentions of files into the prompt, below what is written there. */
  | { readonly type: 'compose'; readonly request?: string; readonly mentions?: readonly string[] }
  /** The repository in a few facts above the chat, or `null` while that is not shown. */
  | { readonly type: 'strip'; readonly strip: Strip | null };

export type FromView =
  | { readonly type: 'ready' }
  | {
      readonly type: 'send';
      readonly text: string;
      readonly withFile: boolean;
      readonly withSelection: boolean;
    }
  | { readonly type: 'stop' }
  | { readonly type: 'newChat' }
  | { readonly type: 'openChat'; readonly id: string }
  | { readonly type: 'approve'; readonly requestId: string; readonly choice: string }
  | {
      readonly type: 'answer';
      readonly requestId: string;
      readonly option?: string;
      readonly text?: string;
    }
  | { readonly type: 'decline'; readonly requestId: string }
  | { readonly type: 'openDiff'; readonly id: string }
  /** Opens all changes of an answer at once; `id` names the item that lists them. */
  | { readonly type: 'viewChanges'; readonly id: string }
  /** Takes the changes of an answer back, after the user was shown what that means. */
  | { readonly type: 'undoChanges'; readonly id: string }
  | { readonly type: 'retry' }
  | { readonly type: 'setMode'; readonly value: string }
  | { readonly type: 'setModel'; readonly value: string }
  | { readonly type: 'setThought'; readonly value: string }
  | { readonly type: 'refreshModels' }
  /** The list of models was closed, so those it marked as new are known now. */
  | { readonly type: 'modelsSeen'; readonly values: readonly string[] }
  | { readonly type: 'searchFiles'; readonly seq: number; readonly query: string }
  | { readonly type: 'getContext'; readonly seq: number }
  | { readonly type: 'compact' }
  | { readonly type: 'dropProblems' }
  | { readonly type: 'unqueue' }
  /** Code of an answer, to be put where the cursor is, or at the prompt of a terminal. */
  | { readonly type: 'insertCode'; readonly text: string; readonly where: 'editor' | 'terminal' }
  | { readonly type: 'settings'; readonly section?: SettingsSection }
  /** Opens the workbench, at a part of it or for the step the strip offers; or puts the strip away. */
  | { readonly type: 'workbench'; readonly part?: WorkbenchPart; readonly act?: 'next' | 'close' }
  | { readonly type: 'command'; readonly name: HostCommand };

export const HOST_COMMANDS = [
  'restart',
  'addFileProblems',
  'showLog',
  'manageTrust',
  'openFolder',
  'pickFolder',
  'openSettings',
  'previousChats',
  'addProjectProblems',
] as const;
export type HostCommand = (typeof HOST_COMMANDS)[number];

/** Longest prompt the view may send; the wire limit is far above it. */
export const MAX_PROMPT_CHARS = 200_000;
const MAX_FIELD_CHARS = 4_096;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function short(value: unknown): value is string {
  return typeof value === 'string' && value.length <= MAX_FIELD_CHARS;
}

/** The message, or `undefined` for anything that is not exactly one of the known shapes. */
export function fromView(value: unknown): FromView | undefined {
  if (!isRecord(value) || typeof value['type'] !== 'string') {
    return undefined;
  }
  switch (value['type']) {
    case 'ready':
    case 'stop':
    case 'newChat':
    case 'refreshModels':
    case 'compact':
    case 'dropProblems':
    case 'unqueue':
    case 'retry':
      return { type: value['type'] };
    case 'send': {
      const { text, withFile, withSelection } = value;
      if (typeof text !== 'string' || text.length > MAX_PROMPT_CHARS || text.trim() === '') {
        return undefined;
      }
      return { type: 'send', text, withFile: withFile === true, withSelection: withSelection === true };
    }
    case 'approve': {
      const { requestId, choice } = value;
      return short(requestId) && short(choice) ? { type: 'approve', requestId, choice } : undefined;
    }
    case 'answer': {
      const { requestId, option, text } = value;
      if (!short(requestId)) {
        return undefined;
      }
      const typed = typeof text === 'string' && text.length <= MAX_PROMPT_CHARS ? text : undefined;
      return {
        type: 'answer',
        requestId,
        ...(short(option) ? { option } : {}),
        ...(typed === undefined ? {} : { text: typed }),
      };
    }
    case 'decline':
      return short(value['requestId']) ? { type: 'decline', requestId: value['requestId'] } : undefined;
    case 'openDiff':
    case 'viewChanges':
    case 'undoChanges':
    case 'openChat':
      return short(value['id']) && value['id'] !== '' ? { type: value['type'], id: value['id'] } : undefined;
    case 'setMode':
    case 'setModel':
    case 'setThought':
      return short(value['value']) ? { type: value['type'], value: value['value'] } : undefined;
    case 'searchFiles': {
      const { seq, query } = value;
      return typeof seq === 'number' && Number.isSafeInteger(seq) && short(query)
        ? { type: 'searchFiles', seq, query }
        : undefined;
    }
    case 'modelsSeen': {
      const values = Array.isArray(value['values']) ? value['values'].filter(short) : [];
      return values.length > 0 && values.length <= 500 ? { type: 'modelsSeen', values } : undefined;
    }
    case 'getContext': {
      const { seq } = value;
      return typeof seq === 'number' && Number.isSafeInteger(seq) ? { type: 'getContext', seq } : undefined;
    }
    case 'insertCode': {
      const { text, where } = value;
      if (typeof text !== 'string' || text.length > MAX_PROMPT_CHARS || text.trim() === '') {
        return undefined;
      }
      return where === 'editor' || where === 'terminal' ? { type: 'insertCode', text, where } : undefined;
    }
    case 'settings': {
      const section = SETTINGS_SECTIONS.find((known) => known === value['section']);
      return section === undefined ? { type: 'settings' } : { type: 'settings', section };
    }
    case 'workbench': {
      const { part, act } = value;
      return { type: 'workbench', ...(isPart(part) ? { part } : {}), ...(act === 'next' || act === 'close' ? { act } : {}) };
    }
    case 'command': {
      const name = HOST_COMMANDS.find((known) => known === value['name']);
      return name === undefined ? undefined : { type: 'command', name };
    }
    default:
      return undefined;
  }
}
