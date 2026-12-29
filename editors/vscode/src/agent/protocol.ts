// The parts of the Agent Client Protocol this extension uses, read defensively: the
// program and the extension are released together but need not be the same version, so a
// field that is missing or of another type is treated as absent, never trusted.

import { type Limits, USUAL_IMAGES } from '../shared/attachments';
import { count, defined, isRecord, list, record, text } from '../shared/read';

export { count, list, record, text };

/** The protocol version this extension speaks. */
export const PROTOCOL_VERSION = 1;
/** Methods outside the protocol that only the codevello program offers. */
export const EXTENSION_PREFIX = '_codevello/';
const META = 'codevello/';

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
  /** Images and files a prompt may carry. A program that names none takes text alone. */
  readonly attach?: Limits;
  /** How many chats the program holds open and answers at the same time, where it says so. */
  readonly chats?: ChatLimits;
}

export interface ChatLimits {
  readonly maxOpen: number;
  readonly maxRunning: number;
}

/** The limits of a program that runs several chats, or nothing for one that names none. */
function chatLimits(capabilities: Record<string, unknown>): ChatLimits | undefined {
  const said = record(meta(capabilities, 'chats'));
  const [maxOpen, maxRunning] = [count(said['maxOpen']), count(said['maxRunning'])];
  return maxOpen === undefined || maxRunning === undefined || maxOpen < 1 || maxRunning < 1 ? undefined : { maxOpen, maxRunning };
}

/** What the program says a prompt may carry besides its text. */
function attachLimits(prompt: Record<string, unknown>): Limits | undefined {
  if (prompt['image'] !== true) {
    return undefined;
  }
  const said = record(meta(prompt, 'images'));
  const types = list(said['mimeTypes']).map(text).filter(defined);
  const files = meta(prompt, 'files');
  return {
    images: {
      mimeTypes: types.length > 0 ? types : USUAL_IMAGES.mimeTypes,
      maxCount: count(said['maxCount']) ?? USUAL_IMAGES.maxCount,
      maxBytes: count(said['maxBytes']) ?? USUAL_IMAGES.maxBytes,
      maxTotalBytes: count(said['maxTotalBytes']) ?? USUAL_IMAGES.maxTotalBytes,
      suggestedSide: count(said['suggestedSide']) ?? USUAL_IMAGES.suggestedSide,
    },
    ...(isRecord(files) ? { files: { maxBytes: count(files['maxBytes']) ?? 8 * 1024 * 1024 } } : {}),
  };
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
  const attach = attachLimits(record(capabilities['promptCapabilities']));
  const chats = extensions['chats'] === undefined ? undefined : chatLimits(capabilities);
  return {
    protocolVersion: count(answer['protocolVersion']),
    name: text(info['title']) ?? text(info['name']) ?? 'Codevello',
    version: text(info['version']) ?? '',
    extensions,
    canCloseSessions: isRecord(sessions['close']),
    canOpenSessions: capabilities['loadSession'] === true && isRecord(sessions['list']),
    canDeleteSessions: isRecord(sessions['delete']),
    ...(attach === undefined ? {} : { attach }),
    ...(chats === undefined ? {} : { chats }),
  };
}

/** The reason the program gave for an error, for the editor to act on. The message is for the user. */
export function reason(error: unknown): string | undefined {
  return text(record(record(error)['data'])['reason']);
}

/** Another chat that has to do with the file an approval is about. */
export interface OtherChat {
  readonly sessionId: string;
  /** As saved by the program: text of a conversation, shown and never acted on. */
  readonly title: string | undefined;
  /** It changed the file since it was opened, or waits for the approval to change it right now. */
  readonly state: 'changed' | 'waiting';
}

/** The other chats the program names for the file of an approval. */
export function sameFile(call: Record<string, unknown>): OtherChat[] {
  return list(record(meta(call, 'sameFile'))['chats']).flatMap((entry) => {
    const chat = record(entry);
    const sessionId = text(chat['sessionId']);
    const state = chat['state'];
    return sessionId === undefined || (state !== 'changed' && state !== 'waiting') ? [] : [{ sessionId, title: text(chat['title']), state }];
  });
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
/** `too_many_chats`: as many are open in the program as may be. */
export type Refusal = 'unknown' | 'in_use' | 'damaged' | 'other_project' | 'storage' | 'too_many_chats' | 'other';

const NOT_FOUND = -32002;
const REASONS: readonly Refusal[] = ['in_use', 'damaged', 'other_project', 'storage', 'too_many_chats'];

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
  /** Tokens the model takes, where the connection or the program knows. */
  readonly contextWindow?: number;
  /** The endpoint lists the model since the list was last looked at. */
  readonly isNew?: boolean;
  /** What the user has to agree to before this is chosen, as for the mode `auto`. */
  readonly warning?: string;
  /** Whether the model sees images, where the program knows. */
  readonly images?: 'yes' | 'no';
}

export interface ChoiceGroup {
  /** Empty for options that are not grouped. */
  readonly name: string;
  readonly options: readonly Choice[];
  /** Why the list of a connection's models is as it is, said by the program for the user. */
  readonly note?: string;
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
  const model = record(meta(option, 'model'));
  const window = count(model['contextWindow']);
  const warning = text(meta(option, 'warning'))?.trim();
  return {
    value: id,
    name: text(option['name']) ?? id,
    ...(description === undefined || description === '' ? {} : { description }),
    ...(window === undefined || window === 0 ? {} : { contextWindow: window }),
    ...(model['isNew'] === true ? { isNew: true } : {}),
    ...(model['images'] === 'yes' || model['images'] === 'no' ? { images: model['images'] } : {}),
    ...(warning === undefined || warning === '' ? {} : { warning }),
  };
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
        ? entries.map((group) => {
            const note = text(record(meta(group, 'modelList'))['message'])?.trim();
            return {
              name: text(record(group)['name']) ?? '',
              options: list(record(group)['options']).map(choice).filter(defined),
              ...(note === undefined || note === '' ? {} : { note }),
            };
          })
        : [{ name: '', options: entries.map(choice).filter(defined) }];
      return {
        id,
        name: text(option['name']) ?? id,
        category: text(option['category']) ?? '',
        current: text(option['currentValue']) ?? '',
        // A group without models stays if it says why it has none, as Azure does.
        groups: groups.filter((group) => group.options.length > 0 || group.note !== undefined),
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
  /** The answer the model would give itself. The program asks it to name that one first. */
  readonly recommended?: boolean;
}

/** A question of the model, taken from a form request. */
export interface QuestionForm {
  readonly question: string;
  readonly options: readonly QuestionOption[];
  /** The names of the form's fields for a chosen option and for free text. */
  readonly choiceField: string | undefined;
  readonly textField: string | undefined;
  /** The tool call the question belongs to, where the model asked it by calling a tool. */
  readonly call?: string;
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
      return { label, ...(description === undefined || description.trim() === '' ? {} : { description }) };
    })
    .filter(defined);
  if (choiceField === undefined && textField === undefined) {
    return undefined;
  }
  // Only the program's own question has an order that means something: a form of anybody
  // else lists its answers as it likes.
  const ordered = described.length === options.length && described.length > 1;
  const call = text(request['toolCallId']);
  return {
    question: text(request['message']) ?? '',
    options: described.length === options.length ? described.map((option, index) => (ordered && index === 0 ? { ...option, recommended: true } : option)) : options,
    choiceField,
    textField,
    ...(call === undefined ? {} : { call }),
  };
}

export function filePaths(result: unknown): string[] {
  return list(record(result)['files'])
    .map((entry) => text(record(entry)['path']))
    .filter(defined);
}

/** How much of the context window a chat takes, and how well that is known. */
export interface UsageReport {
  readonly used: number;
  /** 0 where nobody knows the length of the window. */
  readonly size: number;
  /** The provider did not count; the number is the program's estimate. */
  readonly estimated: boolean;
  /** Tokens of the last request the provider read from its cache. */
  readonly cached?: number;
}

/** A size of 0 says that the length of the window is not known; what is used is shown all the same. */
export function usageReport(update: unknown): UsageReport | undefined {
  const used = count(record(update)['used']);
  const size = count(record(update)['size']);
  if (used === undefined || size === undefined) {
    return undefined;
  }
  const said = record(meta(update, 'usage'));
  const cached = count(said['cachedTokens']);
  return {
    used,
    size,
    estimated: said['used'] === 'estimated',
    ...(cached === undefined || cached === 0 ? {} : { cached }),
  };
}

export interface ContextPart {
  readonly kind: string;
  /** `fixed` goes out with every request, `conversation` grows. */
  readonly group: 'fixed' | 'conversation';
  readonly label: string;
  readonly count: number;
  /** An estimate: four characters each. */
  readonly tokens: number;
}

/** What the next request carries besides the new message. */
export interface ContextReport {
  /** The connection in use, by its name. */
  readonly connection?: string;
  readonly model: string;
  /** `undefined` when nobody knows it. */
  readonly window: number | undefined;
  /** Where the length of the window comes from: `server`, `configured`, `known_model`, `unknown`. */
  readonly windowSource: string;
  readonly maxOutput: number | undefined;
  /** What the provider counted for the last request; `undefined` where it did not. */
  readonly reported: number | undefined;
  readonly estimated: number;
  readonly parts: readonly ContextPart[];
}

export function contextReport(result: unknown): ContextReport {
  const answer = record(result);
  const parts = list(answer['parts'])
    .map((entry): ContextPart | undefined => {
      const part = record(entry);
      const label = text(part['label']);
      const size = count(part['tokens']);
      if (label === undefined || size === undefined) {
        return undefined;
      }
      return {
        kind: text(part['kind']) ?? '',
        group: part['group'] === 'fixed' ? 'fixed' : 'conversation',
        label,
        count: count(part['count']) ?? 1,
        tokens: size,
      };
    })
    .filter(defined);
  const window = count(answer['contextWindow']);
  const connection = text(answer['connection']);
  return {
    ...(connection === undefined || connection === '' ? {} : { connection }),
    model: text(answer['model']) ?? '',
    window: window === undefined || window === 0 ? undefined : window,
    windowSource: text(answer['contextWindowSource']) ?? 'unknown',
    maxOutput: count(answer['maxOutputTokens']),
    reported: count(answer['reportedTokens']),
    estimated: count(answer['estimatedTokens']) ?? parts.reduce((sum, part) => sum + part.tokens, 0),
    parts,
  };
}

/** The names of the commands a session offers, such as `compact`. */
export function commandNames(update: unknown): string[] {
  return list(record(update)['availableCommands'])
    .map((entry) => text(record(entry)['name']))
    .filter(defined);
}

/** What an error of the program says: its words for the user, and its reason for the editor. */
export interface Failure {
  readonly message: string;
  readonly reason?: string;
  readonly data?: Record<string, unknown>;
}

/** What taking changes back does, or did, to the files of an answer. */
export interface UndoReport {
  readonly files: readonly { readonly path: string; readonly action: 'restore' | 'delete' | 'keep'; readonly reason: string }[];
  /** The same answer also ran commands or tools, whose effects stay. */
  readonly commands: boolean;
}

export function undoReport(value: unknown): UndoReport {
  const report = record(value);
  const files = list(report['files']).flatMap((entry): UndoReport['files'][number][] => {
    const file = record(entry);
    const path = text(file['path']);
    const action = file['action'];
    // What this version does not know is nothing it could promise.
    return path === undefined ? [] : [{ path, action: action === 'restore' || action === 'delete' ? action : 'keep', reason: text(file['reason']) ?? '' }];
  });
  return { files, commands: report['commands'] === true };
}

/** A command the model started and left running, as the program lists it. */
export interface BackgroundCommand {
  readonly id: string;
  /** As it was typed. It can have several lines. */
  readonly command: string;
  readonly state: 'running' | 'exited' | 'timedOut' | 'stoppedByUser' | 'stoppedByModel';
  /** Only of one that ended by itself, and not if a signal ended it. */
  readonly exitCode?: number;
  /** In milliseconds since 1970, by the clock of the machine the program runs on. */
  readonly startedAt?: number;
  readonly endedAt?: number;
  /** The last line it printed that is not blank. */
  readonly lastLine?: string;
}

const COMMAND_STATES: readonly BackgroundCommand['state'][] = ['running', 'exited', 'timedOut', 'stoppedByUser', 'stoppedByModel'];

function moment(value: unknown): number | undefined {
  const at = typeof value === 'string' ? Date.parse(value) : Number.NaN;
  return Number.isFinite(at) ? at : undefined;
}

/** The complete list of the commands in the background. One with a state nobody knows is left out. */
export function backgroundCommands(value: unknown): BackgroundCommand[] {
  return list(value)
    .map((entry): BackgroundCommand | undefined => {
      const command = record(entry);
      const id = text(command['id']);
      const state = COMMAND_STATES.find((known) => known === command['state']);
      if (id === undefined || id === '' || state === undefined) {
        return undefined;
      }
      const startedAt = moment(command['startedAt']);
      const endedAt = moment(command['endedAt']);
      const lastLine = text(command['lastLine']);
      return {
        id,
        command: text(command['command']) ?? '',
        state,
        ...(typeof command['exitCode'] === 'number' ? { exitCode: command['exitCode'] } : {}),
        ...(startedAt === undefined ? {} : { startedAt }),
        ...(endedAt === undefined ? {} : { endedAt }),
        ...(lastLine === undefined || lastLine === '' ? {} : { lastLine }),
      };
    })
    .filter(defined);
}
