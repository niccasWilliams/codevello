// The messages between the webview and the extension host. Those from the webview are
// checked field by field before anything acts on them: a webview is a web page.

import type { ConnectionInfo, TestResult } from '../agent/protocol';
import type { Change, ConnectionDraft, Frame, Item } from './model';

export type ToView =
  | { readonly type: 'reset'; readonly frame: Frame; readonly items: readonly Item[] }
  | { readonly type: 'frame'; readonly frame: Frame }
  | { readonly type: 'changes'; readonly changes: readonly Change[] }
  | { readonly type: 'files'; readonly seq: number; readonly paths: readonly string[] }
  | {
      readonly type: 'setup';
      readonly open: boolean;
      readonly active?: string;
      readonly connections?: readonly ConnectionInfo[];
      readonly error?: string;
    }
  | { readonly type: 'tested'; readonly result: TestResult }
  | { readonly type: 'saved'; readonly error?: string }
  | { readonly type: 'focus' }
  /** Puts a request or mentions of files into the prompt, below what is written there. */
  | { readonly type: 'compose'; readonly request?: string; readonly mentions?: readonly string[] };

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
  | { readonly type: 'setMode'; readonly value: string }
  | { readonly type: 'setModel'; readonly value: string }
  | { readonly type: 'searchFiles'; readonly seq: number; readonly query: string }
  | { readonly type: 'openSetup' }
  | { readonly type: 'closeSetup' }
  | { readonly type: 'dropProblems' }
  | { readonly type: 'unqueue' }
  | {
      readonly type: 'testConnection';
      readonly draft: ConnectionDraft;
      readonly apiKey: string;
    }
  | {
      readonly type: 'saveConnection';
      readonly draft: ConnectionDraft;
      readonly apiKey: string;
      readonly models: readonly string[];
    }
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
] as const;
export type HostCommand = (typeof HOST_COMMANDS)[number];

/** Longest prompt the view may send; the wire limit is far above it. */
export const MAX_PROMPT_CHARS = 200_000;
const MAX_FIELD_CHARS = 4_096;
const MAX_MODELS = 500;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function short(value: unknown): value is string {
  return typeof value === 'string' && value.length <= MAX_FIELD_CHARS;
}

function draft(value: unknown): ConnectionDraft | undefined {
  if (!isRecord(value)) {
    return undefined;
  }
  const { name, provider, baseUrl, model, apiVersion } = value;
  if (!short(name) || !short(provider) || !short(baseUrl) || !short(model)) {
    return undefined;
  }
  return {
    name,
    provider,
    baseUrl,
    model,
    ...(short(apiVersion) && apiVersion !== '' ? { apiVersion } : {}),
  };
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
    case 'openSetup':
    case 'closeSetup':
    case 'dropProblems':
    case 'unqueue':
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
    case 'openChat':
      return short(value['id']) && value['id'] !== '' ? { type: value['type'], id: value['id'] } : undefined;
    case 'setMode':
    case 'setModel':
      return short(value['value']) ? { type: value['type'], value: value['value'] } : undefined;
    case 'searchFiles': {
      const { seq, query } = value;
      return typeof seq === 'number' && Number.isSafeInteger(seq) && short(query)
        ? { type: 'searchFiles', seq, query }
        : undefined;
    }
    case 'testConnection':
    case 'saveConnection': {
      const connection = draft(value['draft']);
      const apiKey = value['apiKey'];
      if (connection === undefined || !short(apiKey)) {
        return undefined;
      }
      if (value['type'] === 'testConnection') {
        return { type: 'testConnection', draft: connection, apiKey };
      }
      const models = Array.isArray(value['models']) ? value['models'].filter(short) : [];
      return { type: 'saveConnection', draft: connection, apiKey, models: models.slice(0, MAX_MODELS) };
    }
    case 'command': {
      const name = HOST_COMMANDS.find((known) => known === value['name']);
      return name === undefined ? undefined : { type: 'command', name };
    }
    default:
      return undefined;
  }
}
