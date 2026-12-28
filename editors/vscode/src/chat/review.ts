// "Allow once" and "Deny" at the diff of a change that waits, next to where it is read.
//
// The same rules as in the chat hold: an answer counts only once the diff has been in
// front for a moment, only for the change that diff shows, and only while its approval
// waits. The answer itself takes the chat's way to the program, which checks it again.

import * as vscode from 'vscode';
import { APPROVAL_GUARD_MS } from '../shared/model';
import type { ChatController } from './controller';
import { type DiffDocuments, REVIEW_SCHEME } from './diffs';

function reviewed(tab: vscode.Tab | undefined): vscode.Uri | undefined {
  const input = tab?.input;
  return input instanceof vscode.TabInputTextDiff && input.modified.scheme === REVIEW_SCHEME ? input.modified : undefined;
}

export class Review implements vscode.Disposable {
  /** The diff in front, if its change still waits, and since when it is in front. */
  private front: string | undefined;
  private since = 0;
  private timer: NodeJS.Timeout | undefined;

  constructor(
    private readonly controller: ChatController,
    private readonly diffs: DiffDocuments,
  ) {}

  dispose(): void {
    clearTimeout(this.timer);
  }

  private waits(uri: vscode.Uri): boolean {
    const item = this.diffs.item(uri);
    return item !== undefined && this.controller.waitsFor(item);
  }

  /** Follows the tab in front and the chat. A diff whose question is answered is closed. */
  sync(): void {
    const answered = vscode.window.tabGroups.all
      .flatMap((group) => group.tabs)
      .filter((tab) => {
        const uri = reviewed(tab);
        return uri !== undefined && !this.waits(uri);
      });
    if (answered.length > 0) {
      void vscode.window.tabGroups.close(answered);
    }
    const uri = reviewed(vscode.window.tabGroups.activeTabGroup.activeTab);
    const front = uri !== undefined && this.waits(uri) ? uri.toString() : undefined;
    if (front !== this.front) {
      this.front = front;
      this.since = Date.now();
      clearTimeout(this.timer);
      if (front !== undefined) {
        this.timer = setTimeout(() => this.publish(), APPROVAL_GUARD_MS + 20);
      }
    }
    this.publish();
  }

  private get ready(): boolean {
    return this.front !== undefined && Date.now() >= this.since + APPROVAL_GUARD_MS;
  }

  /** Until the diff has been in front for a moment, the two buttons are there but take no press. */
  private publish(): void {
    void vscode.commands.executeCommand('setContext', 'codevello.canDecide', this.ready);
  }

  /** Answers for the diff in front. `uri` is the diff whose button was pressed. */
  decide(role: 'once' | 'deny', uri?: vscode.Uri): void {
    this.sync();
    const front = this.front;
    if (front === undefined || !this.ready || (uri !== undefined && uri.toString() !== front)) {
      return;
    }
    const item = this.diffs.item(vscode.Uri.parse(front));
    if (item !== undefined) {
      this.controller.decide(item, role);
    }
  }
}
