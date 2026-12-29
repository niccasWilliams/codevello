// A chat that waits for an approval or an answer goes no further, so that is said outside
// its view too: a number at the icon in the activity bar, an entry in the status bar that
// names the chat and leads to it, and a notification if the chat is not in sight when the
// wait begins. None of it moves or blinks; it stays until the answer is given.

import * as vscode from 'vscode';
import { type ChatSummary, waitLine, whoWaits } from '../shared/openChats';
import { unlinked, withoutSigns } from '../shared/untrusted';
import type { Chats } from './chats';
import type { ChatController } from './controller';
import type { ChatView } from './view';

export class Attention implements vscode.Disposable {
  private readonly status = vscode.window.createStatusBarItem('codevello.waiting', vscode.StatusBarAlignment.Left);
  /** How many answers each chat waited for at the last look. */
  private waited = new Map<string, number>();
  private said = '';
  private readonly watch: vscode.Disposable;

  constructor(
    private readonly chats: Chats,
    private readonly view: ChatView,
    private readonly inSight: (chat: ChatController) => boolean,
  ) {
    this.status.name = 'Codevello: waiting for you';
    this.status.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground');
    this.watch = chats.onDidChange(() => this.mark());
  }

  dispose(): void {
    this.watch.dispose();
    this.status.dispose();
  }

  private mark(): void {
    const total = this.chats.waiting;
    const open = this.chats.list();
    const waiting = open.filter((chat) => chat.state === 'waiting');
    const several = this.chats.severalProjects;
    const counts = new Map(waiting.map((chat) => [chat.key, this.chats.byKey(chat.key)?.waiting ?? 0]));
    const signature = JSON.stringify([[...counts], waiting.map((chat) => [chat.title, chat.doing, chat.project]), open.length]);
    if (signature === this.said) {
      return;
    }
    this.said = signature;
    const line = waitLine(waiting, open.length, several);
    const [only] = waiting;
    // One chat that asks more than once says how often, as it always did.
    const text = line === undefined ? '' : open.length === 1 && total > 1 ? `Codevello waits for ${total} answers` : line.text;
    this.view.mark(total, text);
    if (line === undefined || only === undefined) {
      this.status.hide();
    } else {
      this.status.text = `$(bell-dot) ${withoutSigns(text)}`;
      this.status.tooltip = line.tooltip;
      this.status.command = waiting.length === 1 ? { command: 'codevello.showChat', title: 'Show the Chat', arguments: [only.key] } : 'codevello.openChats';
      this.status.show();
    }
    for (const chat of waiting) {
      const controller = this.chats.byKey(chat.key);
      if (controller !== undefined && (counts.get(chat.key) ?? 0) > (this.waited.get(chat.key) ?? 0) && !this.inSight(controller)) {
        this.notify(chat, open.length, several);
      }
    }
    this.waited = counts;
  }

  /** Says which chat waits and what it asks. What it asks is not the user's text, so no link in it works. */
  private notify(chat: ChatSummary, open: number, several: boolean): void {
    const who = whoWaits(chat, open, several);
    const message = unlinked(chat.doing === '' ? `${who}.` : `${who}: ${chat.doing}`);
    void vscode.window.showInformationMessage(message, 'Show').then((chosen) => {
      const controller = this.chats.byKey(chat.key);
      if (chosen !== undefined && controller !== undefined) {
        void this.chats.show(controller);
      }
    });
  }
}
