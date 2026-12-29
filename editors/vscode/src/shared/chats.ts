// Saved chats as the view and the editor's list show them. Titles come from files of the
// program, written by whoever wrote into them: they are shown, never acted on.

import type { Refusal } from '../agent/protocol';
import { visible, withoutSigns } from './untrusted';

/** A saved chat of the project. */
export interface ChatEntry {
  readonly id: string;
  /** As saved. Whoever shows it spells out what would hide in it. */
  readonly title: string | undefined;
  /** When it was last written, in milliseconds since 1970. */
  readonly updatedAt: number | undefined;
  /** The chat the view shows right now. */
  readonly current: boolean;
}

/** How many of them the empty chat offers. */
export const RECENT_CHATS = 3;
const MAX_TITLE_CHARS = 80;
const MINUTE = 60_000;

/** The title of a chat as one line that hides nothing. */
export function shownTitle(title: string | undefined): string {
  const line = Array.from(visible(title ?? '').replace(/\s+/g, ' ').trim());
  if (line.length === 0) {
    return 'Untitled chat';
  }
  return line.length > MAX_TITLE_CHARS ? `${line.slice(0, MAX_TITLE_CHARS - 1).join('')}\u2026` : line.join('');
}

function plural(count: number, one: string): string {
  return `${count} ${one}${count === 1 ? '' : 's'} ago`;
}

/**
 * How long ago `then` was, the way one would say it: `2 hours ago`, `yesterday`, `Mar 12`.
 * `brief` is the same for a narrow column: `2 h ago`.
 */
export function ago(then: number, now: number, brief = false): string {
  const said = (count: number, one: string, short: string): string => (brief ? `${count} ${short} ago` : plural(count, one));
  const minutes = Math.floor(Math.max(0, now - then) / MINUTE);
  if (minutes < 1) {
    return 'just now';
  }
  if (minutes < 60) {
    return said(minutes, 'minute', 'min');
  }
  const hours = Math.floor(minutes / 60);
  if (hours < 24) {
    return said(hours, 'hour', 'h');
  }
  const days = Math.floor(hours / 24);
  if (days < 7) {
    return days === 1 ? 'yesterday' : said(days, 'day', 'd');
  }
  const [date, today] = [new Date(then), new Date(now)];
  const sameYear = date.getFullYear() === today.getFullYear();
  return date.toLocaleDateString('en-US', { day: 'numeric', month: 'short', ...(sameYear ? {} : { year: 'numeric' }) });
}

/**
 * A chat as a row of the editor's list: its title, and when it was last written. The
 * list draws `$(name)` as a sign, which a title must not be able to place there.
 */
export function listed(chat: ChatEntry, now: number): { readonly label: string; readonly description: string } {
  const when = chat.updatedAt === undefined ? '' : ago(chat.updatedAt, now);
  const parts = [chat.current ? 'current chat' : '', when].filter((part) => part !== '');
  return { label: withoutSigns(shownTitle(chat.title)), description: parts.join(' \u00b7 ') };
}

/**
 * Said in the new chat that stands in for the last one of the project, when that could
 * not be opened as the window started. It is news, not a failure: the chat can be used.
 */
export function insteadOfLast(why: Refusal, said: string): { readonly title: string; readonly text: string } {
  switch (why) {
    case 'in_use':
      return {
        title: 'The last chat is open elsewhere',
        text: 'Another window or a terminal has it open, so this is a new chat. Close it there to go on with it here.',
      };
    case 'unknown':
      return { title: 'The last chat is gone', text: 'It was deleted, so this is a new chat.' };
    case 'damaged':
      return { title: 'The last chat cannot be read', text: 'Its file is damaged, so this is a new chat.' };
    case 'other_project':
      return { title: 'The last chat belongs to another folder', text: 'This is a new chat.' };
    default:
      return { title: 'The last chat could not be opened', text: `This is a new chat. The program said: ${said}` };
  }
}

/** Said when a chat chosen from the list cannot be opened or deleted. The chat on screen stays. */
export function refused(action: 'opened' | 'deleted', why: Refusal, said: string): string {
  switch (why) {
    case 'in_use':
      return `This chat is open in another window or in a terminal, so it was not ${action}. Close it there first.`;
    case 'unknown':
      return action === 'opened' ? 'This chat no longer exists.' : 'This chat was deleted already.';
    case 'damaged':
      return `This chat was not ${action}: its file is damaged.`;
    case 'other_project':
      return `This chat belongs to another folder and was not ${action}.`;
    default:
      return `This chat was not ${action}. The program said: ${said}`;
  }
}
