// The messages between the settings page and the extension host. The page asks the host to
// call one of the program's own methods; the host decides which it may, asks the user
// itself where a yes is needed, and sends the answer back. Those from the page are checked
// field by field before anything acts on them: a webview is a web page.

import { isRecord } from './read';
import { SETTINGS_SECTIONS, type SettingsSection } from './model';

/** The methods of the program the page may ask for. Anything else is refused. */
export const SETTINGS_METHODS = [
  'connections/list',
  'connections/test',
  'connections/save',
  'connections/rename',
  'connections/delete',
  'connections/activate',
  'mcp/list',
  'mcp/save',
  'mcp/test',
  'mcp/set_enabled',
  'mcp/delete',
  'mcp/reconnect',
  'mcp/login',
  'mcp/cancel_login',
  'mcp/logout',
  'mcp/preview_import',
  'mcp/save_import',
  'settings/get',
  'settings/set',
] as const;
export type SettingsMethod = (typeof SETTINGS_METHODS)[number];

/** Files of the program the editor can open, by what they are, never by a path of the page. */
export const SETTINGS_FILES = ['instructions', 'configuration', 'projectRules', 'personalNotes'] as const;
export type SettingsFile = (typeof SETTINGS_FILES)[number];

export const SETTINGS_COMMANDS = ['showLog', 'restart', 'editorSettings', 'openFolder', 'manageTrust'] as const;
export type SettingsCommand = (typeof SETTINGS_COMMANDS)[number];

export type FromSettings =
  | { readonly type: 'ready' }
  | { readonly type: 'call'; readonly id: number; readonly method: SettingsMethod; readonly params: Record<string, unknown> }
  /** Asks for a file or folder of this machine, chosen in the editor's own dialog. */
  | { readonly type: 'browse'; readonly id: number; readonly what: 'file' | 'folder' }
  | { readonly type: 'openFile'; readonly file: SettingsFile; readonly line?: number }
  | { readonly type: 'command'; readonly name: SettingsCommand };

/** What the page is told about where it runs. */
export interface SettingsState {
  /** The program runs and a chat is open, so its methods can be called. */
  readonly usable: boolean;
  /** Why not, in words for the user. */
  readonly why?: string;
  readonly whyAction?: SettingsCommand;
  readonly folder: string;
  readonly extensionVersion: string;
  readonly program?: { readonly name: string; readonly version: string; readonly extensions: readonly string[] };
  /** The editor runs on another machine than the window, so a sign-in returns through a forwarded address. */
  readonly remote: boolean;
}

export interface CallError {
  readonly message: string;
  readonly reason?: string;
  readonly data?: Record<string, unknown>;
}

export type ToSettings =
  | { readonly type: 'state'; readonly state: SettingsState }
  | { readonly type: 'show'; readonly section: SettingsSection }
  | { readonly type: 'result'; readonly id: number; readonly result?: unknown; readonly error?: CallError }
  /** Something the program said of its own accord: a server that changed, a sign-in that ended. */
  | { readonly type: 'told'; readonly method: string; readonly params: unknown };

const MAX_PARAMS_CHARS = 1_000_000;

function known<T extends string>(all: readonly T[], value: unknown): T | undefined {
  return all.find((entry) => entry === value);
}

/** The message, or `undefined` for anything that is not one. */
export function fromSettings(value: unknown): FromSettings | undefined {
  if (!isRecord(value) || typeof value['type'] !== 'string') {
    return undefined;
  }
  const id = value['id'];
  const hasId = typeof id === 'number' && Number.isSafeInteger(id) && id >= 0;
  switch (value['type']) {
    case 'ready':
      return { type: 'ready' };
    case 'call': {
      const method = known(SETTINGS_METHODS, value['method']);
      const params = value['params'];
      if (!hasId || method === undefined || !isRecord(params)) {
        return undefined;
      }
      let size = 0;
      try {
        size = JSON.stringify(params).length;
      } catch {
        return undefined;
      }
      return size <= MAX_PARAMS_CHARS ? { type: 'call', id, method, params } : undefined;
    }
    case 'browse': {
      const what = value['what'];
      return hasId && (what === 'file' || what === 'folder') ? { type: 'browse', id, what } : undefined;
    }
    case 'openFile': {
      const file = known(SETTINGS_FILES, value['file']);
      const line = value['line'];
      const at = typeof line === 'number' && Number.isSafeInteger(line) && line > 0 ? { line } : {};
      return file === undefined ? undefined : { type: 'openFile', file, ...at };
    }
    case 'command': {
      const name = known(SETTINGS_COMMANDS, value['name']);
      return name === undefined ? undefined : { type: 'command', name };
    }
    default:
      return undefined;
  }
}

export function isSection(value: unknown): value is SettingsSection {
  return SETTINGS_SECTIONS.some((section) => section === value);
}
