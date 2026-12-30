// The messages between the workbench page and the extension host. The page asks the host to
// look something up or to show a change; the host decides which it may, keeps what the
// program said about a change, and sends the answer back. Messages of the page are checked
// field by field before anything acts on them: a webview is a web page.

import { isRecord } from './read';
import { actionRequest } from './workbenchRead';
import type { ActionKind, ActionRequest, RunState } from './workbench';

export const WORKBENCH_PARTS = ['map', 'pipeline', 'branches', 'versions', 'template', 'environment'] as const;
export type WorkbenchPart = (typeof WORKBENCH_PARTS)[number];

/** The part a change belongs to, so that it is shown where its result will be seen. */
export function partOfAction(kind: ActionKind): WorkbenchPart {
  switch (kind) {
    case 'repo.changeVersion':
    case 'gitlab.replaceVersion':
      return 'versions';
    case 'repo.saveEnvironment':
    case 'repo.shareProfile':
      return 'environment';
    case 'repo.saveTemplate':
    case 'repo.keepDifference':
    case 'repo.align':
    case 'repo.startFromTemplate':
      return 'template';
    case 'repo.addInclude':
    case 'repo.install':
      return 'map';
    case 'gitlab.retryJob':
    case 'gitlab.runManualJob':
    case 'gitlab.cancelPipeline':
      return 'pipeline';
    default:
      return 'branches';
  }
}

/** What the page may look up. None of these changes anything. */
export const READ_METHODS = [
  'repo/overview',
  'repo/environment',
  'repo/map',
  'repo/pipeline',
  'repo/versions',
  'repo/template',
  'repo/distance',
  'repo/module',
  'repo/terraform',
  'git/status',
  'git/strategy',
  'git/strategy/plan',
  'git/branches',
  'git/sync',
  'gitlab/status',
  'gitlab/pipelines',
  'gitlab/pipeline',
  'gitlab/log',
  'gitlab/plan',
  'gitlab/refs',
  'gitlab/mergeRequests',
] as const;
export type ReadMethod = (typeof READ_METHODS)[number];

export const WORKBENCH_COMMANDS = ['showLog', 'restart', 'openFolder', 'manageTrust', 'openChat'] as const;
export type WorkbenchCommand = (typeof WORKBENCH_COMMANDS)[number];

/** What a token is asked for: to look only, or to act as well. */
export type TokenScope = 'read_api' | 'api';

export type FromWorkbench =
  | { readonly type: 'ready' }
  /**
   * `in` is another repository to read about: only its Terraform, and only if the program
   * named that folder as a repository on the map.
   */
  | { readonly type: 'read'; readonly id: number; readonly method: ReadMethod; readonly params: Record<string, unknown>; readonly in?: string }
  /**
   * Asks what a change would do. The answer is all the page ever learns of it. `in` is another
   * repository the change is for, and counts only if the program named that folder in a plan.
   */
  | { readonly type: 'preview'; readonly id: number; readonly request: ActionRequest; readonly in?: string }
  /** Calls off a `read` or a `preview` nobody waits for any more. A change that runs is not called off. */
  | { readonly type: 'cancel'; readonly id: number }
  /**
   * Makes the change that was shown. `typed` is the name the user typed, where one is asked for.
   * `again` opens a chat also for a task that has one open already: said only by the button
   * that names exactly that.
   */
  | { readonly type: 'run'; readonly id: number; readonly preview: string; readonly typed?: string; readonly again?: boolean }
  /** Asks once more what would become of the tasks of a change that was shown: chats close, folders open. */
  | { readonly type: 'ahead'; readonly id: number; readonly preview: string }
  | { readonly type: 'signIn'; readonly id: number; readonly host: string; readonly token: string }
  | { readonly type: 'signOut'; readonly id: number; readonly host: string }
  /** Opens the page of the server where a token is made. */
  | { readonly type: 'tokenPage'; readonly scope: TokenScope }
  /** Opens a place the program named. A path the program did not name is not opened. */
  | { readonly type: 'open'; readonly path: string; readonly line?: number }
  /** Opens an address the program named, in the browser. */
  | { readonly type: 'openUrl'; readonly url: string }
  /**
   * Opens a chat with a question and a piece of a log in its prompt. Nothing is sent.
   * `title` is what that chat is called until something was said in it.
   */
  | { readonly type: 'askChat'; readonly about: string; readonly log: string; readonly title?: string }
  /** Brings one of the chats the host named to the front. */
  | { readonly type: 'showChat'; readonly key: string }
  | { readonly type: 'command'; readonly name: WorkbenchCommand }
  /** The part in sight, so that the tab comes back to it. */
  | { readonly type: 'part'; readonly part: WorkbenchPart };

/** Why something could not be looked up or done, as the page tells them apart. */
export const FAILURE_REASONS = [
  /** The program is older than this part of the workbench. */
  'unsupported',
  /** The program does not run. */
  'stopped',
  'signed_out',
  'offline',
  'forbidden',
  /** The folder is no Git repository. */
  'no_repository',
  /** Git is not installed, or not found. */
  'no_git',
  /** The folder is not trusted, so nothing in it is run. */
  'untrusted',
  /** Git or the server took longer than is waited for. */
  'too_slow',
  /** Git said no; the message says what. */
  'failed',
  /** The repository has no remote on a server. */
  'no_remote',
  /** The server does not know the project, or does not show it to this user. */
  'not_found',
  /** The server asks to wait; `retryAfter` says how long. */
  'rate_limited',
  /** The address of the server is not one a token is sent to. */
  'address',
  /** Something is no longer as it was shown. */
  'changed',
  'expired',
  'blocked',
  'unconfirmed',
  /** A value that was sent is not one the program takes. */
  'invalid_value',
  /** A file could not be read or written. */
  'file',
  /** The server said no, and nothing was changed. */
  'refused',
  /** A change of several steps stopped halfway. `done`, `left` and `resume` say where. */
  'incomplete',
  /** The request was called off. Nobody waits for it, so nothing is said. */
  'cancelled',
  /** Somebody else is at the same thing right now, in another window. */
  'busy',
  'other',
] as const;
export type FailureReason = (typeof FAILURE_REASONS)[number];

export interface Failure {
  readonly reason: FailureReason;
  /** In the program's words. */
  readonly message: string;
  /** The right a token lacks, where that is the reason. */
  readonly scope?: string;
  /** Seconds to wait before asking the server again. */
  readonly retryAfter?: number;
  /** Of a change that stopped halfway: what was done, what is left, and the request that goes on. */
  readonly done?: readonly string[];
  readonly left?: readonly string[];
  readonly resume?: ActionRequest;
}

/** What the page is told about where it runs. */
export interface WorkbenchState {
  /** The program runs, so it can be asked. */
  readonly usable: boolean;
  readonly why?: string;
  readonly whyAction?: WorkbenchCommand;
  /** The name of the project folder. */
  readonly folder: string;
  /** Where it lies, so that a rule can be kept for it or for a folder around it. */
  readonly path?: string;
  /** The chats that are at work on this repository right now, or wait for the user in it. */
  readonly chats?: readonly WorkbenchChat[];
}

/** A chat that works on the repository the workbench shows. */
export interface WorkbenchChat {
  /** What the window calls the chat; the page hands it back to be led there. */
  readonly key: string;
  readonly title: string;
  readonly state: 'waiting' | 'running';
  /** What it does right now, in a line. */
  readonly doing: string;
  /** How many of its commands run in the background. */
  readonly commands: number;
}

/** The pipeline whose Terraform plans are meant: by its number, or as the newest of a merge request. */
export type PlanOf = { readonly pipeline: number } | { readonly mergeRequest: number } | { readonly job: number };

/** Something to open the workbench for: a form, or a change to show at once. */
export type Intent =
  | { readonly kind: 'newBranch'; readonly from?: string; readonly takeChanges?: boolean }
  | { readonly kind: 'mergeRequest' }
  | { readonly kind: 'newTag' }
  | { readonly kind: 'signIn' }
  | { readonly kind: 'changeVersion'; readonly use: string }
  | { readonly kind: 'change'; readonly request: ActionRequest; readonly label: string }
  /** What Terraform would change, read in the part of the pipeline. */
  | { readonly kind: 'plan'; readonly of: PlanOf }
  /** The same, laid over the map. */
  | { readonly kind: 'overlay'; readonly of: PlanOf }
  /** Something on the map to bring into sight and pick, by the id of its node. */
  | { readonly kind: 'node'; readonly id: string }
  /** The form for a new repository from the template. */
  | { readonly kind: 'startRepository' };

/**
 * How a task of an outcome reached a chat. Before the button is pressed, the same words say
 * what would become of it right now: see `aheadOf`.
 */
export interface Handed {
  /**
   * `started`: a chat of its own works on it. `composed`: it stands unsent in the prompt of a
   * chat, for the user to send. `waiting`: no chat was opened for it from here.
   */
  readonly state: 'started' | 'composed' | 'waiting';
  /** The chat that came of it, as the window calls it. The page hands it back to be led there. */
  readonly chat?: string;
  /**
   * Why it is not at work. `elsewhere`: its folder is not open in this window, and a chat
   * works in no other. `busy`: as many chats answer as may at once. `full`: no further chat
   * could be opened.
   */
  readonly why?: 'elsewhere' | 'busy' | 'full';
  /**
   * A chat that was opened for this very task is still open, and `chat` names it: no second
   * one is opened beside it, unless that is asked for in so many words.
   */
  readonly already?: true;
}

const HANDED_STATES = ['started', 'composed', 'waiting'] as const;
const HANDED_WHYS = ['elsewhere', 'busy', 'full'] as const;

function handedIn(value: unknown, field: 'handed' | 'ahead'): Handed[] {
  const given = isRecord(value) ? value[field] : undefined;
  return (Array.isArray(given) ? (given as unknown[]) : []).map((one): Handed => {
    const said = isRecord(one) ? one : {};
    const state = HANDED_STATES.find((known) => known === said['state']) ?? 'waiting';
    const why = HANDED_WHYS.find((known) => known === said['why']);
    const chat = said['chat'];
    const named = typeof chat === 'string' && chat !== '' && chat.length <= MAX_TITLE_CHARS && state !== 'waiting';
    // Only a chat that is named can be led to: without one, the task is not said to have a chat.
    return { state, ...(named ? { chat } : {}), ...(why === undefined ? {} : { why }), ...(named && said['already'] === true ? { already: true as const } : {}) };
  });
}

/** How the tasks of an outcome reached a chat, as the host says it beside the outcome. */
export function handedOf(value: unknown): Handed[] {
  return handedIn(value, 'handed');
}

/**
 * What would become of the tasks of a change if its button were pressed right now, as the host
 * says it beside the preview. Empty where the host said nothing: then nothing is promised.
 */
export function aheadOf(value: unknown): Handed[] {
  return handedIn(value, 'ahead');
}

export type ToWorkbench =
  | { readonly type: 'state'; readonly state: WorkbenchState }
  | { readonly type: 'answer'; readonly id: number; readonly result?: unknown; readonly failure?: Failure }
  | { readonly type: 'show'; readonly part?: WorkbenchPart; readonly intent?: Intent }
  /** Whether the tab is in sight. Out of sight, the page asks for nothing. */
  | { readonly type: 'visible'; readonly visible: boolean }
  /** Something may have changed outside the page: a file was saved, the window came back. */
  | { readonly type: 'stale' };

/** The repository in a few facts, for the strip above the chat. */
export interface Strip {
  readonly name: string;
  /** Why there is nothing to show, in place of everything below. */
  readonly empty?: { readonly text: string; readonly reason: 'starting' | 'no_repository' | 'unsupported' | 'other' };
  readonly branch?: string;
  /** Against the branch it goes to next. */
  readonly base?: { readonly name: string; readonly ahead: number; readonly behind: number };
  readonly stages: readonly { readonly branch: string; readonly state: 'arrived' | 'partly' | 'missing' | 'noBranch' }[];
  readonly pipeline?: { readonly state: RunState; readonly ref: string } | { readonly state: 'signedOut' | 'offline' | 'none' };
  readonly version?: string;
  readonly problems: number;
  readonly next?: { readonly label: string; readonly why: string };
}

const MAX_PARAMS_CHARS = 100_000;
const MAX_FIELD_CHARS = 4_096;
/** How long the name of a chat may be that the page hands over. */
const MAX_TITLE_CHARS = 120;
/** What of a log goes to the chat at most; the model reads the rest itself if it needs to. */
export const MAX_LOG_CHARS = 60_000;

function short(value: unknown, most = MAX_FIELD_CHARS): value is string {
  return typeof value === 'string' && value.length <= most;
}

function sized(value: Record<string, unknown>): boolean {
  try {
    return JSON.stringify(value).length <= MAX_PARAMS_CHARS;
  } catch {
    return false;
  }
}

export function isPart(value: unknown): value is WorkbenchPart {
  return WORKBENCH_PARTS.some((part) => part === value);
}

/** The message, or `undefined` for anything that is not exactly one of the known shapes. */
export function fromWorkbench(value: unknown): FromWorkbench | undefined {
  if (!isRecord(value) || typeof value['type'] !== 'string') {
    return undefined;
  }
  const id = value['id'];
  const hasId = typeof id === 'number' && Number.isSafeInteger(id) && id >= 0;
  switch (value['type']) {
    case 'ready':
      return { type: 'ready' };
    case 'read': {
      const method = READ_METHODS.find((known) => known === value['method']);
      const params = value['params'];
      const folder = value['in'];
      return hasId && method !== undefined && isRecord(params) && sized(params) ? { type: 'read', id, method, params, ...(short(folder) && folder !== '' ? { in: folder } : {}) } : undefined;
    }
    case 'preview': {
      const request = actionRequest(value['request']);
      const folder = value['in'];
      return hasId && request !== undefined && sized(request) ? { type: 'preview', id, request, ...(short(folder) && folder !== '' ? { in: folder } : {}) } : undefined;
    }
    case 'cancel':
      return hasId ? { type: 'cancel', id } : undefined;
    case 'run': {
      const { preview, typed } = value;
      return hasId && short(preview) && preview !== '' ? { type: 'run', id, preview, ...(short(typed) ? { typed } : {}), ...(value['again'] === true ? { again: true } : {}) } : undefined;
    }
    case 'ahead':
      return hasId && short(value['preview']) && value['preview'] !== '' ? { type: 'ahead', id, preview: value['preview'] } : undefined;
    case 'signIn': {
      const { host, token } = value;
      return hasId && short(host) && host !== '' && short(token) && token.trim() !== '' ? { type: 'signIn', id, host, token } : undefined;
    }
    case 'signOut':
      return hasId && short(value['host']) && value['host'] !== '' ? { type: 'signOut', id, host: value['host'] } : undefined;
    case 'tokenPage':
      return value['scope'] === 'api' || value['scope'] === 'read_api' ? { type: 'tokenPage', scope: value['scope'] } : undefined;
    case 'open': {
      const { path, line } = value;
      const at = typeof line === 'number' && Number.isSafeInteger(line) && line > 0 ? { line } : {};
      return short(path) && path !== '' ? { type: 'open', path, ...at } : undefined;
    }
    case 'openUrl':
      return short(value['url']) && value['url'] !== '' ? { type: 'openUrl', url: value['url'] } : undefined;
    case 'askChat': {
      const { about, log, title } = value;
      const named = short(title, MAX_TITLE_CHARS) && title.trim() !== '' ? { title } : {};
      return short(about) && short(log, MAX_LOG_CHARS) && log.trim() !== '' ? { type: 'askChat', about, log, ...named } : undefined;
    }
    case 'showChat':
      return short(value['key'], MAX_TITLE_CHARS) && value['key'] !== '' ? { type: 'showChat', key: value['key'] } : undefined;
    case 'command': {
      const name = WORKBENCH_COMMANDS.find((known) => known === value['name']);
      return name === undefined ? undefined : { type: 'command', name };
    }
    case 'part':
      return isPart(value['part']) ? { type: 'part', part: value['part'] } : undefined;
    default:
      return undefined;
  }
}

/** The JSON-RPC code of a method the other side does not have. */
const METHOD_NOT_FOUND = -32601;
/** The code of a request that was called off. */
const REQUEST_CANCELLED = -32800;

/**
 * Reads why the program refused, from the reason it gave and never from its words. A method
 * it does not know is not an error of the user's: the program is older than the page.
 */
export function failureOf(error: { readonly code?: unknown; readonly message: string; readonly data?: unknown; readonly closed?: boolean }): Failure {
  const data = isRecord(error.data) ? error.data : {};
  const given = data['reason'];
  const scope = typeof data['scope'] === 'string' ? { scope: data['scope'] } : {};
  const message = error.message.replace(/^Invalid params: /, '');
  if (error.closed === true) {
    return { reason: 'stopped', message };
  }
  if (error.code === METHOD_NOT_FOUND) {
    return { reason: 'unsupported', message: 'This version of the codevello program does not have this part yet.' };
  }
  if (error.code === REQUEST_CANCELLED) {
    return { reason: 'cancelled', message };
  }
  const reason = FAILURE_REASONS.find((known) => known === given && known !== 'unsupported' && known !== 'stopped') ?? 'other';
  const wait = data['retryAfter'];
  const resume = actionRequest(data['resume']);
  const lines = (value: unknown): string[] => (Array.isArray(value) ? value.filter((line): line is string => typeof line === 'string').slice(0, 50) : []);
  return {
    reason,
    message,
    ...scope,
    ...(typeof wait === 'number' && Number.isFinite(wait) && wait >= 0 ? { retryAfter: Math.ceil(wait) } : {}),
    ...(reason === 'incomplete' || reason === 'refused' ? { done: lines(data['done']), left: lines(data['left']), ...(resume === undefined ? {} : { resume }) } : {}),
  };
}
