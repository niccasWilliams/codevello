// The parts of the Agent Client Protocol this extension uses, read defensively: the
// program and the extension are released together but need not be the same version, so a
// field that is missing or of another type is treated as absent, never trusted.

import { isRecord } from './rpc';

/** The protocol version this extension speaks. */
export const PROTOCOL_VERSION = 1;
/** Methods outside the protocol that only the codevello program offers. */
export const EXTENSION_PREFIX = '_codevello/';
const META = 'codevello/';

export function text(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined;
}

export function count(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : undefined;
}

export function record(value: unknown): Record<string, unknown> {
  return isRecord(value) ? value : {};
}

export function list(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

export function meta(value: unknown, key: string): unknown {
  return record(record(value)['_meta'])[META + key];
}

/** What the program said about itself at `initialize`. */
export interface AgentInfo {
  readonly protocolVersion: number | undefined;
  readonly name: string;
  readonly version: string;
  /** Extension methods the program offers, by name with their version. */
  readonly extensions: Readonly<Record<string, number>>;
  readonly canCloseSessions: boolean;
  /** Saved chats can be listed and opened again. A program without this has one chat per start. */
  readonly canOpenSessions: boolean;
  readonly canDeleteSessions: boolean;
}

export function agentInfo(result: unknown): AgentInfo {
  const answer = record(result);
  const info = record(answer['agentInfo']);
  const capabilities = record(answer['agentCapabilities']);
  const offered = record(meta(capabilities, 'extensions'));
  const extensions: Record<string, number> = {};
  for (const [name, version] of Object.entries(offered)) {
    if (typeof version === 'number') {
      extensions[name] = version;
    }
  }
  const sessions = record(capabilities['sessionCapabilities']);
  return {
    protocolVersion: count(answer['protocolVersion']),
    name: text(info['title']) ?? text(info['name']) ?? 'Codevello',
    version: text(info['version']) ?? '',
    extensions,
    canCloseSessions: isRecord(sessions['close']),
    canOpenSessions: capabilities['loadSession'] === true && isRecord(sessions['list']),
    canDeleteSessions: isRecord(sessions['delete']),
  };
}

/** A saved chat as the program lists it. Its title is text of a file, not of this program. */
export interface SavedSession {
  readonly id: string;
  readonly title: string | undefined;
  /** When it was last written, in milliseconds since 1970. */
  readonly updatedAt: number | undefined;
}

export interface SessionPage {
  readonly sessions: readonly SavedSession[];
  /** Names the next page, if there is one. */
  readonly next: string | undefined;
}

export function sessionPage(result: unknown): SessionPage {
  const answer = record(result);
  const sessions = list(answer['sessions'])
    .map((entry): SavedSession | undefined => {
      const session = record(entry);
      const id = text(session['sessionId']);
      if (id === undefined || id === '') {
        return undefined;
      }
      const written = Date.parse(text(session['updatedAt']) ?? '');
      const title = text(session['title'])?.trim();
      return {
        id,
        title: title === undefined || title === '' ? undefined : title,
        updatedAt: Number.isFinite(written) ? written : undefined,
      };
    })
    .filter(defined);
  const next = text(answer['nextCursor']);
  return { sessions, next: next === '' ? undefined : next };
}

/** Why the program does not open or delete a saved chat. */
export type Refusal = 'unknown' | 'in_use' | 'damaged' | 'other_project' | 'storage' | 'other';

const NOT_FOUND = -32002;
const REASONS: readonly Refusal[] = ['in_use', 'damaged', 'other_project', 'storage'];

/** Reads the reason from the error the program answered with; the message is not parsed. */
export function refusal(error: unknown): Refusal {
  const failed = record(error);
  const reason = text(record(failed['data'])['reason']);
  return REASONS.find((known) => known === reason) ?? (failed['code'] === NOT_FOUND ? 'unknown' : 'other');
}

export interface Choice {
  readonly value: string;
  readonly name: string;
  readonly description?: string;
}

export interface ChoiceGroup {
  /** Empty for options that are not grouped. */
  readonly name: string;
  readonly options: readonly Choice[];
}

/** A session option with a list to choose from, such as the mode or the model. */
export interface SelectOption {
  readonly id: string;
  readonly name: string;
  readonly category: string;
  readonly current: string;
  readonly groups: readonly ChoiceGroup[];
}

function choice(value: unknown): Choice | undefined {
  const option = record(value);
  const id = text(option['value']);
  if (id === undefined) {
    return undefined;
  }
  const description = text(option['description']);
  return {
    value: id,
    name: text(option['name']) ?? id,
    ...(description === undefined ? {} : { description }),
  };
}

function defined<T>(value: T | undefined): value is T {
  return value !== undefined;
}

export function selectOptions(value: unknown): SelectOption[] {
  return list(value)
    .map((entry): SelectOption | undefined => {
      const option = record(entry);
      const id = text(option['id']);
      if (id === undefined || option['type'] !== 'select') {
        return undefined;
      }
      const entries = list(option['options']);
      const grouped = entries.some((item) => Array.isArray(record(item)['options']));
      const groups: ChoiceGroup[] = grouped
        ? entries.map((group) => ({
            name: text(record(group)['name']) ?? '',
            options: list(record(group)['options']).map(choice).filter(defined),
          }))
        : [{ name: '', options: entries.map(choice).filter(defined) }];
      return {
        id,
        name: text(option['name']) ?? id,
        category: text(option['category']) ?? '',
        current: text(option['currentValue']) ?? '',
        groups: groups.filter((group) => group.options.length > 0),
      };
    })
    .filter(defined);
}

export interface PermissionOption {
  readonly id: string;
  readonly name: string;
  /** `allow_once`, `allow_always`, `reject_once` or `reject_always`. */
  readonly kind: string;
}

export function permissionOptions(value: unknown): PermissionOption[] {
  return list(value)
    .map((entry): PermissionOption | undefined => {
      const option = record(entry);
      const id = text(option['optionId']);
      const kind = text(option['kind']);
      if (id === undefined || kind === undefined) {
        return undefined;
      }
      return { id, kind, name: text(option['name']) ?? id };
    })
    .filter(defined);
}

/** Both texts of a file change, as the program sends them for comparison. */
export interface FileDiff {
  readonly path: string;
  /** `undefined` for a file that does not exist yet. */
  readonly before: string | undefined;
  readonly after: string;
}

export interface ToolContent {
  readonly texts: readonly string[];
  readonly diff: FileDiff | undefined;
}

export function toolContent(value: unknown): ToolContent {
  const texts: string[] = [];
  let diff: FileDiff | undefined;
  for (const entry of list(value)) {
    const block = record(entry);
    if (block['type'] === 'diff') {
      const path = text(block['path']);
      const after = text(block['newText']);
      if (path !== undefined && after !== undefined) {
        diff = { path, before: text(block['oldText']), after };
      }
    } else if (block['type'] === 'content') {
      const inner = record(block['content']);
      const body = inner['type'] === 'text' ? text(inner['text']) : undefined;
      if (body !== undefined) {
        texts.push(body);
      }
    }
  }
  return { texts, diff };
}

export interface QuestionOption {
  readonly label: string;
  readonly description?: string;
}

/** A question of the model, taken from a form request. */
export interface QuestionForm {
  readonly question: string;
  readonly options: readonly QuestionOption[];
  /** The names of the form's fields for a chosen option and for free text. */
  readonly choiceField: string | undefined;
  readonly textField: string | undefined;
}

/**
 * Reads a form the program asks the user to fill in. Its own questions name their options
 * in `_meta`; any other form is reduced to what this view can show: one choice, one text.
 */
export function questionForm(params: unknown): QuestionForm | undefined {
  const request = record(params);
  if (request['mode'] !== 'form') {
    return undefined;
  }
  const properties = record(record(request['requestedSchema'])['properties']);
  let choiceField: string | undefined;
  let textField: string | undefined;
  let options: QuestionOption[] = [];
  for (const [name, schema] of Object.entries(properties)) {
    const field = record(schema);
    if (field['type'] !== 'string') {
      continue;
    }
    const choices = list(field['oneOf'])
      .map((entry) => text(record(entry)['const']))
      .filter(defined);
    if (choices.length > 0 && choiceField === undefined) {
      choiceField = name;
      options = choices.map((label) => ({ label }));
    } else if (choices.length === 0 && textField === undefined) {
      textField = name;
    }
  }
  const own = record(meta(request, 'question'));
  const described = list(own['options'])
    .map((entry): QuestionOption | undefined => {
      const option = record(entry);
      const label = text(option['label']);
      const description = text(option['description']);
      if (label === undefined) {
        return undefined;
      }
      return { label, ...(description === undefined ? {} : { description }) };
    })
    .filter(defined);
  if (choiceField === undefined && textField === undefined) {
    return undefined;
  }
  return {
    question: text(request['message']) ?? '',
    options: described.length === options.length ? described : options,
    choiceField,
    textField,
  };
}

/** A model connection as the program lists it. */
export interface ConnectionInfo {
  readonly name: string;
  readonly label: string;
  readonly provider: string;
  readonly baseUrl: string;
  readonly model: string;
  readonly models: readonly string[];
  readonly apiVersion: string | undefined;
  readonly dataBoundary: string;
  readonly needsKey: boolean;
  readonly hasKey: boolean;
  readonly builtIn: boolean;
}

export interface ConnectionList {
  readonly active: string;
  readonly connections: readonly ConnectionInfo[];
}

export function connectionList(result: unknown): ConnectionList {
  const answer = record(result);
  const connections = list(answer['connections'])
    .map((entry): ConnectionInfo | undefined => {
      const connection = record(entry);
      const name = text(connection['name']);
      if (name === undefined) {
        return undefined;
      }
      return {
        name,
        label: text(connection['label']) ?? name,
        provider: text(connection['provider']) ?? 'openai_compatible',
        baseUrl: text(connection['baseUrl']) ?? '',
        model: text(connection['model']) ?? '',
        models: list(connection['models']).map(text).filter(defined),
        apiVersion: text(connection['apiVersion']),
        dataBoundary: text(connection['dataBoundaryLabel']) ?? '',
        needsKey: connection['needsKey'] === true,
        hasKey: connection['hasKey'] === true,
        builtIn: connection['builtIn'] === true,
      };
    })
    .filter(defined);
  return { active: text(answer['active']) ?? '', connections };
}

export interface TestResult {
  readonly ok: boolean;
  readonly error: string | undefined;
  readonly warning: string | undefined;
  readonly models: readonly string[];
}

export function testResult(result: unknown): TestResult {
  const answer = record(result);
  return {
    ok: answer['ok'] === true,
    error: text(answer['error']),
    warning: text(answer['warning']),
    models: list(answer['models']).map(text).filter(defined),
  };
}

export function filePaths(result: unknown): string[] {
  return list(record(result)['files'])
    .map((entry) => text(record(entry)['path']))
    .filter(defined);
}
