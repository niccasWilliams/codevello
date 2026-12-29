// The chats that are open in a window, as the list of them, the status bar and a
// notification name them, and as the window keeps them over a reload. Titles come from
// conversations: they are shown, never acted on.

import { MAX_PROMPT_CHARS } from './messages';
import type { SameFile } from './model';

/** Where a chat is shown: in the side bar, or in a tab of the editor, which can be a window of its own. */
export type Place = 'side' | 'tab';

/** `waiting` is for the user's answer; `opening` while the program tells a saved chat again. */
export type ChatState = 'waiting' | 'running' | 'opening' | 'idle';

/** One open chat in a few facts. */
export interface ChatSummary {
  /** What the extension host calls it. It says nothing to the user. */
  readonly key: string;
  /** With nothing hidden in it; `New chat` before something was said. */
  readonly title: string;
  /** The name of the folder it works in. */
  readonly project: string;
  /** That folder, as an address. */
  readonly folder: string;
  readonly state: ChatState;
  /** What it does right now, or what it asks, in one line. Empty while nothing goes on. */
  readonly doing: string;
  /** How many commands it has running in the background. */
  readonly commands: number;
  readonly place: Place;
  /** It is the chat the user last looked at. */
  readonly current: boolean;
  /** Files it changed, as paths of its project, newest last. */
  readonly changed: readonly string[];
}

export function plural(count: number, one: string): string {
  return `${count} ${one}${count === 1 ? '' : 's'}`;
}

/** What a chat does, in a few words that stand on their own. */
export function stateWords(chat: ChatSummary): string {
  switch (chat.state) {
    case 'waiting':
      return chat.doing === '' ? 'Waits for you' : `Waits for you: ${chat.doing}`;
    case 'running':
      return chat.doing === '' ? 'Working' : chat.doing;
    case 'opening':
      return 'Opening';
    case 'idle':
      return '';
  }
}

/**
 * The line beside the title of a chat in the list: what it does, what it has running, and
 * where it is when that is not the place one would look first.
 */
export function described(chat: ChatSummary, severalProjects: boolean): string {
  return [
    stateWords(chat),
    chat.commands === 0 ? '' : `${plural(chat.commands, 'command')} in the background`,
    severalProjects ? chat.project : '',
    chat.place === 'tab' ? 'in a tab' : '',
  ]
    .filter((part) => part !== '')
    .join(' \u00b7 ');
}

/** The same as one sentence, for a screen reader. */
export function spoken(chat: ChatSummary, severalProjects: boolean): string {
  const state = chat.state === 'idle' ? 'nothing runs' : stateWords(chat);
  const rest = described({ ...chat, state: 'idle', doing: '' }, severalProjects).replace(/ \u00b7 /g, ', ');
  return [`Chat ${chat.title}`, state, rest].filter((part) => part !== '').join(', ');
}

/** How much of a title the status bar shows: the editor cuts an entry that is long, and the end is lost first. */
const MAX_NAMED_CHARS = 40;

/** Which chat is meant, with its project where a window has several: `"Fix the build" (shop-api)`. */
export function named(chat: Pick<ChatSummary, 'title' | 'project'>, severalProjects: boolean, most = MAX_NAMED_CHARS): string {
  const title = Array.from(chat.title);
  const shown = title.length > most ? `${title.slice(0, most - 1).join('').trimEnd()}\u2026` : chat.title;
  return severalProjects && chat.project !== '' ? `"${shown}" (${chat.project})` : `"${shown}"`;
}

/**
 * Who waits, as the status bar and a notification say it: `Codevello waits for your answer`
 * while there is one chat and nothing to tell apart, and with the name of the chat once
 * there are several. What matters comes first, the name last: a line that is cut loses its end.
 */
export function whoWaits(chat: Pick<ChatSummary, 'title' | 'project'>, openChats: number, severalProjects: boolean): string {
  return openChats > 1 ? `Codevello waits for your answer in ${named(chat, severalProjects)}` : 'Codevello waits for your answer';
}

/** What the status bar says while chats wait for the user: which one, or how many. */
export function waitLine(waiting: readonly ChatSummary[], openChats: number, severalProjects: boolean): { readonly text: string; readonly tooltip: string } | undefined {
  const [first, ...more] = waiting;
  if (first === undefined) {
    return undefined;
  }
  const whole = (chat: ChatSummary): string => named(chat, severalProjects, Infinity);
  if (more.length > 0) {
    return {
      text: `Codevello: ${waiting.length} chats wait for your answer`,
      tooltip: `${waiting.map((chat) => `${whole(chat)}${chat.doing === '' ? '' : `: ${chat.doing}`}`).join('\n')}\nChoose one to answer`,
    };
  }
  const about = openChats > 1 ? [whole(first)] : [];
  return { text: whoWaits(first, openChats, severalProjects), tooltip: [...about, ...(first.doing === '' ? [] : [first.doing]), 'Show the chat'].join('\n') };
}

/** A chat as the window keeps it: where it was, and what waited in its prompt. Never what was said. */
export interface KeptChat {
  readonly key: string;
  /** The saved chat of the program, once something was said in it. */
  readonly session?: string;
  readonly title?: string;
  /** The name a task gave it. It holds while the chat is open; the program names a saved chat after its first message. */
  readonly name?: string;
  /** The folder it works in, as an address. */
  readonly folder: string;
  readonly place: Place;
  readonly draft?: string;
  /** Which word of its page about the prompt that is, so that the page knows whether it has a later one. */
  readonly draftAt?: number;
}

export interface KeptChats {
  readonly chats: readonly KeptChat[];
  /** The chat the side bar showed. */
  readonly shown?: string;
}

/** More than the program holds open is not worth keeping. */
const MAX_KEPT = 32;
/** A name a task gives a chat is a few words. */
export const MAX_NAME_CHARS = 80;
/** What can be sent is kept whole. What came back into a prompt can make it longer than that. */
export const MAX_KEPT_DRAFT_CHARS = MAX_PROMPT_CHARS;

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value !== '' ? value : undefined;
}

/** What a window kept, read with care: it is a file on disk like any other. */
export function keptChats(value: unknown): KeptChats {
  const kept = typeof value === 'object' && value !== null ? (value as { chats?: unknown; shown?: unknown }) : {};
  const seen = new Set<string>();
  const chats = (Array.isArray(kept.chats) ? kept.chats : []).flatMap((entry: unknown): KeptChat[] => {
    const chat = typeof entry === 'object' && entry !== null ? (entry as Record<string, unknown>) : {};
    const [key, folder, session, title, draft] = [text(chat['key']), text(chat['folder']), text(chat['session']), text(chat['title']), text(chat['draft'])];
    const name = text(chat['name'])?.slice(0, MAX_NAME_CHARS);
    if (key === undefined || folder === undefined || seen.has(key)) {
      return [];
    }
    seen.add(key);
    return [
      {
        key,
        folder,
        place: chat['place'] === 'tab' ? 'tab' : 'side',
        ...(session === undefined ? {} : { session }),
        ...(title === undefined ? {} : { title }),
        ...(name === undefined ? {} : { name }),
        ...(draft === undefined ? {} : { draft: draft.slice(0, MAX_KEPT_DRAFT_CHARS) }),
        ...(Number.isSafeInteger(chat['draftAt']) ? { draftAt: chat['draftAt'] as number } : {}),
      },
    ];
  });
  const shown = text(kept.shown);
  return { chats: chats.slice(0, MAX_KEPT), ...(shown !== undefined && seen.has(shown) ? { shown } : {}) };
}

/** A chat is worth keeping once something was said or written in it; an empty one comes anew. */
export function worthKeeping(chat: KeptChat): boolean {
  return chat.session !== undefined || (chat.draft ?? '').trim() !== '';
}

/** What is asked before a chat is closed in which something still goes on, or nothing where it can just go. */
export function closingQuestion(chat: Pick<ChatSummary, 'title' | 'state' | 'commands'>): { readonly message: string; readonly detail: string } | undefined {
  const going = [
    chat.state === 'waiting' ? 'it waits for your answer' : chat.state === 'running' ? 'an answer is still being written' : '',
    chat.commands === 0 ? '' : `${plural(chat.commands, 'command')} still ${chat.commands === 1 ? 'runs' : 'run'} in the background`,
  ].filter((part) => part !== '');
  if (going.length === 0) {
    return undefined;
  }
  return {
    message: `Close the chat "${chat.title}"? ${going.join(' and ').replace(/^./, (first) => first.toUpperCase())}.`,
    detail: 'Closing stops it. What was said so far is kept, and the chat can be opened again.',
  };
}

function chatNames(chats: readonly SameFile[]): string {
  const names = [...new Set(chats.map((chat) => `"${chat.title}"`))];
  const last = names.pop() ?? '';
  return names.length === 0 ? last : `${names.join(', ')} and ${last}`;
}

/**
 * What an approval says when other chats have to do with the same file, before the user
 * answers. The program writes a change only over the text it was made from, so the note
 * says what follows from that: nothing of anybody is lost, and one of two may be refused.
 */
export function sameFileNote(others: readonly SameFile[]): string | undefined {
  const waiting = others.filter((chat) => chat.state === 'waiting');
  const changed = others.filter((chat) => chat.state === 'changed' && !waiting.some((other) => other.title === chat.title));
  if (waiting.length > 0) {
    const several = waiting.length > 1;
    return `The ${several ? 'chats' : 'chat'} ${chatNames(waiting)} also ${several ? 'wait' : 'waits'} to change this file. Whichever is allowed first is written. The other is then not written, and its chat reads the file again.`;
  }
  if (changed.length > 0) {
    const several = changed.length > 1;
    return `The ${several ? 'chats' : 'chat'} ${chatNames(changed)} changed this file too. This change builds on ${several ? 'theirs' : 'that'}. If the file changes again before you answer, nothing is written.`;
  }
  return undefined;
}
