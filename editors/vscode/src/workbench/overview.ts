// The strip above the chat: asked for with a button in the title of the view, remembered for
// the workspace, and read again only when something may have changed and the chat is in
// sight. While a pipeline runs it is asked about every quarter of a minute, otherwise never
// by the clock.

import * as vscode from 'vscode';
import type { ChatController } from '../chat/controller';
import type { ChatView } from '../chat/view';
import type { NextStep } from '../shared/workbench';
import type { Program } from './desk';
import { roots } from './panel';
import { readStrip } from './strip';

const SHOWN = 'codevello.overviewShown';
const LIVE_MS = 15_000;
const SETTLE_MS = 500;

export class OverviewStrip implements vscode.Disposable {
  private shown: boolean;
  private next: NextStep | undefined;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private reading = false;
  private again = false;
  /** The program, the turn and the project as they were at the last look. */
  private state = '';
  private readonly watch: vscode.Disposable[];

  constructor(
    private readonly memory: vscode.Memento,
    private readonly controller: ChatController,
    private readonly view: ChatView,
    /** What answers: the program, or what stands in for it in a test. */
    private readonly program: () => Program,
    private readonly log: (line: string) => void,
  ) {
    this.shown = memory.get<boolean>(SHOWN, false);
    void vscode.commands.executeCommand('setContext', SHOWN, this.shown);
    this.watch = [
      controller.onDidChange(() => {
        // Of all that changes in the chat, only this can say something else about the repository:
        // the cursor that moved or a piece of an answer is no reason to ask a server.
        const state = `${controller.greeted} ${controller.frame().running} ${controller.project?.uri.toString() ?? ''}`;
        if (state !== this.state) {
          this.state = state;
          this.soon();
        }
      }),
      view.onDidChangeVisibility((visible) => {
        if (visible) {
          this.soon();
        } else {
          clearTimeout(this.timer);
        }
      }),
      vscode.workspace.onDidSaveTextDocument(() => this.soon()),
      vscode.window.onDidChangeWindowState((state) => {
        if (state.focused) {
          this.soon();
        }
      }),
    ];
  }

  dispose(): void {
    clearTimeout(this.timer);
    for (const entry of this.watch) {
      entry.dispose();
    }
  }

  get isShown(): boolean {
    return this.shown;
  }

  /** The step the strip offers, as the program gave it. */
  get step(): NextStep | undefined {
    return this.next;
  }

  async set(shown: boolean): Promise<void> {
    this.shown = shown;
    await this.memory.update(SHOWN, shown);
    await vscode.commands.executeCommand('setContext', SHOWN, shown);
    if (shown) {
      await this.refresh();
    } else {
      clearTimeout(this.timer);
      this.view.setStrip(null);
    }
  }

  /** Looks again in a moment: several reasons at once are one look. */
  soon(after = SETTLE_MS): void {
    if (!this.shown || !this.view.visible) {
      return;
    }
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.refresh(), after);
  }

  async refresh(): Promise<void> {
    if (!this.shown) {
      return;
    }
    if (this.reading) {
      this.again = true;
      return;
    }
    const folder = this.controller.project;
    if (folder === undefined) {
      this.view.setStrip({ name: '', empty: { text: 'Open a folder to see its repository here.', reason: 'other' }, stages: [], problems: 0 });
      return;
    }
    this.reading = true;
    try {
      const answer = await readStrip(this.program(), folder.uri.fsPath, folder.name, roots());
      this.next = answer.next;
      // It may have been closed while the answer was on its way.
      if (this.isShown) {
        this.view.setStrip(answer.strip);
      }
      if (answer.live) {
        this.soon(LIVE_MS);
      }
    } catch (error) {
      this.log(`the overview could not be read: ${error instanceof Error ? error.message : 'unknown error'}`);
    } finally {
      this.reading = false;
      if (this.again) {
        this.again = false;
        this.soon();
      }
    }
  }
}
