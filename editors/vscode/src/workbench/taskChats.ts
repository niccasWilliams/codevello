// The one place where a task of the workbench becomes a chat. A change such as "install this
// component" or "bring this repository in line with its template" changes nothing itself: it
// makes a task, which the user reads in the preview, and a chat of its own then works on it.
//
// Nothing else of the workbench knows how a chat is opened, and nothing here knows the editor:
// `extension.ts` hands in the few ways that are needed.

import type { Task } from '../shared/workbench';
import type { Handed } from '../shared/workbenchMessages';

export interface TaskChats {
  /** Opens a chat for each task, in their order, and says for each how far that got. */
  start(tasks: readonly Task[]): Promise<readonly Handed[]>;
}

/** What is needed of the window and its chats. `Folder` is how the window names a folder it has open. */
export interface ChatWays<Folder> {
  /** Whether several chats can be open at once. Without that there is the one chat on screen. */
  several(): boolean;
  /**
   * The folder this window has open that is exactly `cwd`. A chat works in a folder of the
   * window and in no other, so a task for any other folder gets no chat from here.
   */
  folder(cwd: string): Folder | undefined;
  /** Whether the chat the user looked at last works in this folder. */
  inFront(folder: Folder): boolean;
  /** How many chats may answer at once, if the program says. */
  mayAnswer(): number | undefined;
  /** How many answer right now. */
  answering(): number;
  /**
   * Opens a chat in `folder` with the task: to be sent at once, or unsent in its prompt.
   * Answers what the window calls the chat and whether the task was sent, or nothing if there
   * is no chat with it.
   */
  open(task: { readonly title: string; readonly prompt: string; readonly folder: Folder; readonly attachments: readonly string[]; readonly send: boolean }): Promise<{ readonly key: string; readonly sent: boolean } | undefined>;
}

/**
 * A chat for each task, in the folder the preview named and in no other.
 *
 * The user has read every word in the preview and pressed the button, so a task is sent at
 * once, as long as the program lets another chat answer. A task above that stands unsent in
 * the prompt of its chat. A task for a folder this window does not have open waits: a chat
 * here would work in another folder than the one that was shown.
 */
export function taskChats<Folder>(ways: ChatWays<Folder>): TaskChats {
  return {
    start: async (tasks) => {
      const handed: Handed[] = [];
      // Counted once: a chat that was begun here answers by the time the next task is looked at.
      const before = ways.answering();
      let sent = 0;
      let full = false;
      let composed = false;
      for (const task of tasks) {
        const folder = ways.folder(task.cwd);
        if (folder === undefined) {
          handed.push({ state: 'waiting', why: 'elsewhere' });
          continue;
        }
        const several = ways.several();
        // One chat for everything: it takes one task into its prompt, if it is in that folder.
        if (full || (!several && (composed || !ways.inFront(folder)))) {
          handed.push({ state: 'waiting', why: 'full' });
          continue;
        }
        const limit = ways.mayAnswer();
        const send = several && (limit === undefined || before + sent < limit);
        const chat = await ways.open({ title: task.title, prompt: task.prompt, folder, attachments: task.attachments ?? [], send });
        if (chat === undefined) {
          // As many chats are open as can be: the same would be said for every task after it.
          full = true;
          handed.push({ state: 'waiting', why: 'full' });
        } else if (chat.sent) {
          sent += 1;
          handed.push({ state: 'started', chat: chat.key });
        } else {
          composed = true;
          // Meant to be sent and not taken: its chat says why, with the task in the prompt.
          handed.push({ state: 'composed', chat: chat.key, ...(several && !send ? { why: 'busy' as const } : {}) });
        }
      }
      return handed;
    },
  };
}
