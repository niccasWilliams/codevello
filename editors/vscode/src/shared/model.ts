// What the chat view shows, as plain data. The extension host keeps it and sends it to the
// webview, which only draws: closing and reopening the view loses nothing.

import type { BackgroundCommand, ChoiceGroup, ContextReport, QuestionOption, UsageReport } from '../agent/protocol';
import type { Limits, Pending, Picture } from './attachments';
import type { ChatEntry } from './chats';

export type ToolStatus = 'running' | 'waiting' | 'done' | 'failed';

/**
 * An approval takes an answer only after it has been in front of the user for this long:
 * a press or a key meant for something else must not approve.
 */
export const APPROVAL_GUARD_MS = 700;

/** How an approval ended. */
export type ApprovalOutcome = 'allowed' | 'allowed-session' | 'denied' | 'cancelled';

export interface ApprovalChoice {
  readonly id: string;
  readonly label: string;
  /** `once`, `session` or `deny`, by which the view orders and guards the buttons. */
  readonly role: 'once' | 'session' | 'deny';
}

/** What an approval is about, which decides how it is drawn. */
export type ApprovalKind = 'command' | 'edit' | 'mcp' | 'other';

export interface Approval {
  readonly requestId: string;
  readonly kind: ApprovalKind;
  /** What is asked, e.g. "Run a shell command". */
  readonly title: string;
  /** The command or the arguments, in full. Empty for a file change. */
  readonly body: string;
  /** The folder a command runs in, where that is not the root of the project. */
  readonly where?: string;
  /**
   * Asked in the mode that runs through, which stops only for what it holds risky: the
   * reason then names that risk.
   */
  readonly auto?: boolean;
  /** Why the policy asks. */
  readonly reason: string;
  readonly choices: readonly ApprovalChoice[];
  /** The file whose unsaved changes have to be saved first. It is not the change that is allowed. */
  readonly unsaved?: string;
  /** Other chats that changed the same file or wait to change it, said before the answer is given. */
  readonly others?: readonly SameFile[];
  readonly outcome?: ApprovalOutcome;
}

/** Another chat that has to do with the file of an approval, as it is named to the user. */
export interface SameFile {
  /** Its title, with nothing hidden in it. */
  readonly title: string;
  readonly state: 'changed' | 'waiting';
}

/** A suggestion of the model that the user can look at before anything holds. */
export interface Proposal {
  readonly title: string;
  readonly why: string;
  /** What the step is called where it is confirmed, such as `Save`. */
  readonly label: string;
}

export interface DiffSummary {
  /** The path as the user knows it, relative to the workspace where it is inside. */
  readonly label: string;
  readonly additions?: number;
  readonly deletions?: number;
  /**
   * Both texts are here or can be asked for, so the editor's diff view can be opened. Of a
   * change in a chat that was opened again the program may have kept only the counts.
   */
  readonly canOpen: boolean;
  /** What the program calls the change, where it kept the texts. */
  readonly changeId?: string;
  readonly undone?: boolean;
}

/** One file among the changes of an answer. */
export interface ChangedFile extends DiffSummary {
  /** The item of the last change to it, whose comparison can be opened. */
  readonly itemId: string;
  /** The program can take back all that this answer changed in it. */
  readonly canUndo?: boolean;
}

export type Item =
  | {
      readonly id: string;
      readonly kind: 'user';
      readonly text: string;
      readonly attached: readonly string[];
      /** The images that went with it. Their content is asked for when they are shown. */
      readonly pictures?: readonly Picture[];
      /** Written while a turn ran and read by it: it began no turn of its own. */
      readonly between?: boolean;
    }
  | { readonly id: string; readonly kind: 'assistant'; readonly text: string }
  | { readonly id: string; readonly kind: 'thought'; readonly text: string }
  | {
      readonly id: string;
      readonly kind: 'tool';
      readonly title: string;
      /** The protocol's category: read, search, edit, execute or other. */
      readonly toolKind: string;
      /** What the model suggests for the repository. The user looks at it in the workbench; here nothing happens. */
      readonly proposal?: Proposal;
      readonly status: ToolStatus;
      /** What the tool wrote, or how it ended if it wrote nothing. */
      readonly detail: string;
      /** How it ended, such as `exit code 3`, where `detail` is its output. */
      readonly note?: string;
      readonly diff?: DiffSummary;
      readonly approval?: Approval;
      readonly durationMs?: number;
      /** When it began to run, by the clock of the extension host, in milliseconds since 1970. */
      readonly startedAt?: number;
    }
  | {
      readonly id: string;
      readonly kind: 'question';
      readonly requestId: string;
      readonly question: string;
      readonly options: readonly QuestionOption[];
      readonly freeText: boolean;
      /** The answer given, or `null` once the question was declined. */
      readonly answer?: string | null;
    }
  /** The files an answer changed, below it once it is done. */
  | { readonly id: string; readonly kind: 'changes'; readonly files: readonly ChangedFile[] }
  | {
      readonly id: string;
      readonly kind: 'notice';
      readonly severity: 'info' | 'warning' | 'error';
      readonly title: string;
      readonly text: string;
      /** The request that failed can be repeated. */
      readonly retry?: boolean;
      /** It failed for its images, so it can be repeated without them too. */
      readonly withoutImages?: boolean;
    };

export type ItemPatch = Partial<Omit<Extract<Item, { kind: 'tool' }>, 'id' | 'kind'>> & {
  readonly answer?: string | null;
  /** Of a prompt that is told again in pieces. */
  readonly text?: string;
  readonly attached?: readonly string[];
  readonly pictures?: readonly Picture[];
  readonly files?: readonly ChangedFile[];
  readonly retry?: boolean;
};

/** One change to the transcript, in the order it happened. */
export type Change =
  | { readonly type: 'append'; readonly item: Item }
  | { readonly type: 'delta'; readonly id: string; readonly text: string }
  | { readonly type: 'patch'; readonly id: string; readonly patch: ItemPatch }
  | { readonly type: 'remove'; readonly id: string };

export interface Select {
  readonly current: string;
  readonly groups: readonly ChoiceGroup[];
}

/** Why there is no conversation to show. */
export type Blocked =
  | { readonly kind: 'untrusted' }
  | { readonly kind: 'noFolder' }
  | { readonly kind: 'starting' }
  /** A saved chat is being read. */
  | { readonly kind: 'opening' }
  /** No chat is shown here: those that are open are in tabs or windows of their own. */
  | { readonly kind: 'elsewhere'; readonly chats: number }
  | {
      readonly kind: 'failed';
      readonly title: string;
      readonly detail: string;
      readonly log: readonly string[];
      /** The cause lies in a setting the user can change. */
      readonly settings: boolean;
      /** This chat could not be opened; the program runs, and so do the other chats. */
      readonly chatOnly?: boolean;
    };

export interface EditorContext {
  /** The file in the active editor, as a label. */
  readonly file?: string;
  /** The selection in it, as a label such as `src/main.rs:3-9`. */
  readonly selection?: string;
  /** How many problems the editor lists for that file. */
  readonly fileProblems?: number;
  /** Problems the user put next to the prompt: `3 problems`, and what and where they are. */
  readonly problems?: { readonly label: string; readonly detail: string };
  /** How many problems the editor lists for the whole project. */
  readonly projectProblems?: number;
}

/** What of the editor goes with a prompt unless the user says otherwise. */
export type AutoContext = 'fileAndSelection' | 'selection' | 'never';

/** Everything around the transcript. */
export interface Frame {
  readonly blocked?: Blocked;
  /**
   * What the extension host calls the chat this frame is of. The page sends it back with
   * everything the user does, so that nothing meant for one chat reaches another.
   */
  readonly chat?: string;
  /** The chat is shown in a tab of the editor, not in the side bar. */
  readonly inTab?: boolean;
  /** How many chats are open in this window, this one included. */
  readonly openChats?: number;
  readonly agent: string;
  readonly folder: string;
  readonly folders: number;
  readonly running: boolean;
  /** Since when the answer has been running, by the clock of the extension host. */
  readonly runningSince?: number;
  /** The title of the chat, once something was said in it, with nothing hidden in it. */
  readonly title?: string;
  /** What runs is not an answer but the summary of the conversation so far. */
  readonly compacting?: boolean;
  readonly mode?: Select;
  readonly model?: Select;
  /** The reasoning effort, where the model in use can be asked for one. */
  readonly thought?: Select;
  readonly usage?: UsageReport;
  readonly context: EditorContext;
  readonly autoContext: AutoContext;
  /** The message written while an answer was running, which is sent when that answer is done. */
  readonly queued?: string;
  /** How many images and files wait with it. */
  readonly queuedWith?: number;
  /**
   * The program takes messages while a turn runs: what is sent then is read before its next
   * step and begins nothing new.
   */
  readonly canAdd?: boolean;
  /** Messages sent while a turn ran that the program has not read yet. Each can be taken back. */
  readonly waiting?: readonly WaitingMessage[];
  /** Commands the model left running, and those that ended lately, in the order they began. */
  readonly background?: readonly BackgroundCommand[];
  /** What a message may carry besides text. Missing for a program that takes text alone. */
  readonly attach?: Limits;
  /** What waits at the prompt to go with the next message. */
  readonly attachments?: readonly Pending[];
  /** Why the last thing was not attached, until something else is. */
  readonly attachNote?: string;
  readonly canSetUp: boolean;
  readonly canSearchFiles: boolean;
  /** The connection in use can be asked again which models it serves. */
  readonly canRefreshModels: boolean;
  /** The program says what the context window holds. */
  readonly canShowContext: boolean;
  /** The conversation so far can be summarised to free room. */
  readonly canCompact: boolean;
  /** The user put the recommendation to compact away for this chat. */
  readonly compactLater?: boolean;
  /** The length of the context window can be set for the connection in use, here. */
  readonly canSetWindow?: boolean;
  /** The program keeps chats, so earlier ones can be listed and opened. */
  readonly canOpenChats: boolean;
  /** The newest other chats of the project, which the empty chat offers. */
  readonly recent: readonly ChatEntry[];
  /** The built-in offline connection is in use, which answers without a model. */
  readonly demo: boolean;
}

export interface WaitingMessage {
  readonly id: string;
  readonly text: string;
  /** How many images and files go with it. */
  readonly attached: number;
}

/** What the view asked about the context window, or why there is no answer. */
export type ContextAnswer = { readonly report: ContextReport } | { readonly error: string };

/** The parts of the settings, by which a link can lead to one of them. */
export const SETTINGS_SECTIONS = ['connections', 'mcp', 'behavior', 'context', 'about'] as const;
export type SettingsSection = (typeof SETTINGS_SECTIONS)[number];
