// The one place where a task of the workbench becomes a chat. A change such as "install this
// component" or "bring this repository in line with its template" changes nothing itself: it
// makes a task, which the user reads in the preview, and a chat of its own then works on it.
//
// Whoever can open a chat with a title, a prompt, a folder to work in and files to attach
// implements `TaskChats` and hands it to the workbench in `extension.ts`. Nothing else of the
// workbench knows how a chat is opened.

import { samePath } from '../shared/paths';
import type { Task } from '../shared/workbench';
import type { Handed } from '../shared/workbenchMessages';

export interface TaskChats {
  /** Opens a chat for each task, in their order, and says for each how far that got. */
  start(tasks: readonly Task[]): Promise<readonly Handed[]>;
}

/**
 * The way there is without chats of their own: the task for the folder of this window is put
 * into the prompt of its chat, for the user to send. A window has one prompt, so every other
 * task waits, and the workbench offers its text to copy.
 */
export function askCodevello(ways: { project(): string | undefined; compose(request: string): void }): TaskChats {
  return {
    start: (tasks) => {
      const project = ways.project();
      const first = project === undefined ? -1 : tasks.findIndex((task) => samePath(task.cwd, project));
      const own = tasks[first];
      if (own !== undefined) {
        ways.compose(own.prompt);
      }
      return Promise.resolve(tasks.map((_, index): Handed => (index === first ? 'composed' : 'waiting')));
    },
  };
}
