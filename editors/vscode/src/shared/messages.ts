// The messages between the webview and the extension host. Those from the webview are
// checked field by field before anything acts on them: a webview is a web page.

import type { InlineDiff } from './inlineDiff';
import type { Change, ContextAnswer, Frame, Item, SettingsSection } from './model';
import { SETTINGS_SECTIONS } from './model';
import { isPart, type Strip, type WorkbenchPart } from './workbenchMessages';

export type ToView =
  /**
   * `now` is the clock of the extension host when this was sent. Times in items and in the
   * frame are of that clock, which need not be the one of the machine the view is drawn on.
   */
  /**
   * `draft` is what waits in the prompt of this chat, and `heard` is the `at` of the last
   * `draft` that went into it. A page that wrote later than that keeps what it has, with
   * what came back into the prompt meanwhile, `returned`, below it.
   */
  | { readonly type: 'reset'; readonly frame: Frame; readonly items: readonly Item[]; readonly now?: number; readonly draft?: string; readonly heard?: number; readonly returned?: readonly string[] }
  | { readonly type: 'frame'; readonly frame: Frame; readonly now?: number }
  | { readonly type: 'changes'; readonly changes: readonly Change[] }
  | { readonly type: 'files'; readonly seq: number; readonly paths: readonly string[] }
  | { readonly type: 'context'; readonly seq: number; readonly answer: ContextAnswer }
  /** All a command in the background printed, or with `error` why that cannot be shown. */
  | { readonly type: 'commandOutput'; readonly id: string; readonly output?: string; readonly error?: string }
  /** A command could not be stopped. That it was stopped, the list in the frame says. */
  | { readonly type: 'commandKept'; readonly id: string; readonly error: string }
  /** The length of the context window was saved, or with `error` why it was not. */
  | { readonly type: 'windowSet'; readonly seq: number; readonly error?: string }
  /** The list of models was asked for again; `error` says why there is no new one. */
  | { readonly type: 'models'; readonly error?: string }
  /**
   * Puts the cursor into the prompt. With `ask` the user went to this chat last, and the page
   * takes the focus and says so with `arrived`. Without it the cursor waits for the focus.
   */
  | { readonly type: 'focus'; readonly ask?: number | undefined }
  /** Puts a request or mentions of files into the prompt, below what is written there. */
  | { readonly type: 'compose'; readonly request?: string; readonly mentions?: readonly string[]; readonly ask?: number | undefined }
  /** The repository in a few facts above the chat, or `null` while that is not shown. */
  | { readonly type: 'strip'; readonly strip: Strip | null }
  /**
   * Images the host read from files the user chose. The view scales them down, which only
   * a page can, and attaches each like one that was pasted.
   */
  | { readonly type: 'scale'; readonly images: readonly { readonly name: string; readonly data: string }[] }
  /** The content of a picture that was asked for, or without `data` that it is not there. */
  | { readonly type: 'picture'; readonly id: string; readonly mimeType?: string; readonly data?: string }
  /**
   * The lines a step changed, as the page asked for them with `seq`. Without `diff` the texts
   * are not there any more.
   */
  | { readonly type: 'diff'; readonly seq: number; readonly id: string; readonly diff?: InlineDiff };

export type FromView =
  | { readonly type: 'ready' }
  /** The page took the focus, as `ask` wanted it. It has none after that if its window is not in front. */
  | { readonly type: 'arrived'; readonly ask: number; readonly focused: boolean }
  /**
   * What is written in the prompt and not sent, kept with its chat so it is there after a
   * switch or a reload. `at` grows with every one, also from one page to the next.
   */
  | { readonly type: 'draft'; readonly text: string; readonly at: number }
  | {
      readonly type: 'send';
      readonly text: string;
      readonly withFile: boolean;
      readonly withSelection: boolean;
      /** The model gets a note in the place of every image; the chat keeps showing them. */
      readonly withoutImages?: boolean;
    }
  /** An image the user pasted, dropped or chose, scaled down already. `data` is Base64. */
  | {
      readonly type: 'attach';
      readonly id: string;
      readonly name: string;
      readonly mimeType: string;
      readonly data: string;
      readonly width: number;
      readonly height: number;
    }
  /** A file that has no path here: its text, or its bytes as Base64 where it is no text. */
  | { readonly type: 'attachFile'; readonly name: string; readonly text?: string; readonly data?: string }
  /** Files the user dropped by their address. The host looks at each before it is attached. */
  | { readonly type: 'attachPaths'; readonly uris: readonly string[] }
  | { readonly type: 'detach'; readonly id: string }
  | { readonly type: 'getPicture'; readonly id: string }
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
  /** Asks for the lines a step changed, to show them in the chat; `id` names the step. */
  | { readonly type: 'getDiff'; readonly seq: number; readonly id: string }
  /** Shows what a suggestion of the model would do; `id` names the step that made it. */
  | { readonly type: 'proposal'; readonly id: string }
  /** Opens all changes of an answer at once; `id` names the item that lists them. */
  | { readonly type: 'viewChanges'; readonly id: string }
  /** Takes the changes of an answer back, after the user was shown what that means. */
  | { readonly type: 'undoChanges'; readonly id: string }
  | { readonly type: 'retry'; readonly withoutImages?: boolean }
  | { readonly type: 'setMode'; readonly value: string }
  | { readonly type: 'setModel'; readonly value: string }
  | { readonly type: 'setThought'; readonly value: string }
  | { readonly type: 'refreshModels' }
  /** The list of models was closed, so those it marked as new are known now. */
  | { readonly type: 'modelsSeen'; readonly values: readonly string[] }
  | { readonly type: 'searchFiles'; readonly seq: number; readonly query: string }
  | { readonly type: 'getContext'; readonly seq: number }
  | { readonly type: 'compact' }
  /** Puts the recommendation to compact away for this chat. */
  | { readonly type: 'compactLater' }
  /** Sets how long the context window of the connection in use is; `null` is what the connection says itself. */
  | { readonly type: 'setWindow'; readonly seq: number; readonly tokens: number | null }
  | { readonly type: 'dropProblems' }
  | { readonly type: 'unqueue' }
  /** Takes a message back that was sent while a turn ran, if the program has not read it yet. */
  | { readonly type: 'withdraw'; readonly id: string }
  /** Asks for all a command in the background printed. */
  | { readonly type: 'commandOutput'; readonly id: string }
  /** Stops a command in the background, with everything it started. */
  | { readonly type: 'stopCommand'; readonly id: string }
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
  'attach',
  'openChats',
  'toTab',
  'toSide',
] as const;
export type HostCommand = (typeof HOST_COMMANDS)[number];

/** Longest prompt the view may send; the wire limit is far above it. */
export const MAX_PROMPT_CHARS = 200_000;
const MAX_FIELD_CHARS = 4_096;
/** One message of the protocol has 8 MiB; what is attached is below that as Base64 already. */
export const MAX_ATTACHED_CHARS = 7_500_000;
const IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif'];
const BASE64 = /^[A-Za-z0-9+/]*={0,2}$/;

function base64(value: unknown): value is string {
  return typeof value === 'string' && value !== '' && value.length <= MAX_ATTACHED_CHARS && value.length % 4 === 0 && BASE64.test(value);
}

function side(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value > 0 && value <= 100_000;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function short(value: unknown): value is string {
  return typeof value === 'string' && value.length <= MAX_FIELD_CHARS;
}

/**
 * The chat a message of a page is about, as the page was told in the frame. A page that
 * shows no chat names none.
 */
export function chatOf(value: unknown): string | undefined {
  return isRecord(value) && short(value['chat']) && value['chat'] !== '' ? value['chat'] : undefined;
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
    case 'compactLater':
    case 'dropProblems':
    case 'unqueue':
      return { type: value['type'] };
    case 'arrived':
      return typeof value['ask'] === 'number' ? { type: 'arrived', ask: value['ask'], focused: value['focused'] === true } : undefined;
    case 'draft':
      return typeof value['text'] === 'string' && value['text'].length <= MAX_PROMPT_CHARS && Number.isSafeInteger(value['at']) ? { type: 'draft', text: value['text'], at: value['at'] as number } : undefined;
    case 'retry':
      return { type: 'retry', ...(value['withoutImages'] === true ? { withoutImages: true } : {}) };
    case 'send': {
      // Without text it is a message only if something is attached, which the host knows.
      const { text, withFile, withSelection, withoutImages } = value;
      if (typeof text !== 'string' || text.length > MAX_PROMPT_CHARS) {
        return undefined;
      }
      return { type: 'send', text, withFile: withFile === true, withSelection: withSelection === true, ...(withoutImages === true ? { withoutImages: true } : {}) };
    }
    case 'attach': {
      const { id, name, mimeType, data, width, height } = value;
      if (!short(id) || id === '' || !short(name) || typeof mimeType !== 'string' || !IMAGE_TYPES.includes(mimeType) || !base64(data) || !side(width) || !side(height)) {
        return undefined;
      }
      return { type: 'attach', id, name, mimeType, data, width, height };
    }
    case 'attachFile': {
      const { name, text, data } = value;
      if (!short(name) || name === '') {
        return undefined;
      }
      if (typeof text === 'string' && text.length <= MAX_ATTACHED_CHARS) {
        return { type: 'attachFile', name, text };
      }
      return base64(data) ? { type: 'attachFile', name, data } : undefined;
    }
    case 'attachPaths': {
      const uris = Array.isArray(value['uris']) ? value['uris'].filter(short) : [];
      return uris.length > 0 && uris.length <= 50 ? { type: 'attachPaths', uris } : undefined;
    }
    case 'detach':
    case 'getPicture':
      return short(value['id']) && value['id'] !== '' ? { type: value['type'], id: value['id'] } : undefined;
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
    case 'withdraw':
    case 'commandOutput':
    case 'stopCommand':
    case 'proposal':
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
    case 'setWindow': {
      const { seq, tokens } = value;
      const length = tokens === null || (typeof tokens === 'number' && Number.isSafeInteger(tokens) && tokens >= 1000 && tokens <= 100_000_000);
      return typeof seq === 'number' && Number.isSafeInteger(seq) && length ? { type: 'setWindow', seq, tokens } : undefined;
    }
    case 'getDiff': {
      const { seq, id } = value;
      return typeof seq === 'number' && Number.isSafeInteger(seq) && short(id) && id !== '' ? { type: 'getDiff', seq, id } : undefined;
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
