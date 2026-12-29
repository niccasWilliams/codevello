// The view in the side bar. It shows one of the open chats; which one is the user's choice.

import * as vscode from 'vscode';
import type { ToView } from '../shared/messages';
import type { Strip } from '../shared/workbenchMessages';
import type { Chats } from './chats';
import { ChatPage } from './page';

export const VIEW_ID = 'codevello.chat';

export class ChatView implements vscode.WebviewViewProvider {
  private view: vscode.WebviewView | undefined;
  private page: ChatPage | undefined;
  /** What a page that is not there yet has to get once it runs. */
  private waiting: ToView[] = [];
  /** The editor is bringing the view to the front, and what the page has to get comes after that. */
  private revealing = false;
  /** What the strip above the chat shows. A page that comes anew is told again. */
  private strip: Strip | null = null;
  private badge: { value: number; tooltip: string } | undefined;
  private readonly seen = new vscode.EventEmitter<boolean>();
  /** Fires when the view comes into sight or goes out of it. */
  readonly onDidChangeVisibility = this.seen.event;

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly chats: Chats,
    private readonly log: (line: string) => void,
  ) {}

  dispose(): void {
    this.page?.dispose();
    this.seen.dispose();
  }

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    const page = new ChatPage(view.webview, this.extensionUri, this.chats, this.log, () => page.tellNow({ type: 'strip', strip: this.strip }));
    this.page = page;
    page.show(this.chats.side);
    for (const message of this.waiting.splice(0)) {
      page.hold(message);
    }
    if (!this.revealing) {
      page.deliver();
    }
    // A hidden view keeps no page; the next one reports in again.
    view.onDidChangeVisibility(() => {
      if (!view.visible) {
        page.hidden();
      }
      this.seen.fire(view.visible);
    });
    view.onDidDispose(() => {
      page.dispose();
      this.view = undefined;
      this.page = undefined;
    });
    view.badge = this.badge;
  }

  /** The chat the view shows changed. */
  show(): void {
    this.page?.show(this.chats.side);
  }

  /** The number at the icon in the activity bar: how many answers the user owes, in all chats. */
  mark(count: number, tooltip: string): void {
    this.badge = count === 0 ? undefined : { value: count, tooltip };
    if (this.view !== undefined && (this.view.badge?.value ?? 0) !== count) {
      this.view.badge = this.badge;
    }
  }

  /** Whether the view is in sight. */
  get visible(): boolean {
    return this.view?.visible === true;
  }

  /** Shows the repository in a few facts above the chat, or takes that away with `null`. */
  setStrip(strip: Strip | null): void {
    this.strip = strip;
    this.page?.tellNow({ type: 'strip', strip });
  }

  /** Brings the view to the front and tells its page something that must not be lost. */
  async reveal(message: ToView): Promise<void> {
    if (this.page === undefined) {
      this.waiting.push(message);
    } else {
      this.page.hold(message);
    }
    // Without the focus, which the page takes itself. The editor says that it is done before it
    // gives the focus, and gives it to the frame around the page: late, it takes it from the page.
    this.revealing = true;
    await vscode.commands.executeCommand(`${VIEW_ID}.focus`, { preserveFocus: true });
    this.revealing = false;
    this.page?.deliver();
  }

  /** Has the editor give the view the focus, with the window it is in. */
  async raise(): Promise<void> {
    await vscode.commands.executeCommand(`${VIEW_ID}.focus`);
  }

  /** The page ran its script and reported in, which a broken bundle or policy prevents. */
  get isLoaded(): boolean {
    return this.page?.isLoaded === true;
  }
}
