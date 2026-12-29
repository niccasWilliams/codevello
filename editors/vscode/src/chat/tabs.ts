// A chat in a tab of the editor. The tab is the editor's own: it can be put beside a file,
// into another group or, with the editor's way of doing that, into a window of its own.
// Closing it ends nothing; the chat is then back in the side bar.

import * as vscode from 'vscode';
import type { ToView } from '../shared/messages';
import type { ChatSummary } from '../shared/openChats';
import type { Chats } from './chats';
import type { ChatController } from './controller';
import { ChatPage } from './page';

export const TAB_TYPE = 'codevello.chatTab';

interface Tab {
  readonly panel: vscode.WebviewPanel;
  readonly page: ChatPage;
}

/** How much of a title a tab shows. The editor cuts a long name at its end, where the state stands. */
const TAB_TITLE_CHARS = 32;
/** How long a tab may take to come to the front. */
const FRONT_MS = 3000;

/** What the tab is called: the chat, and that it waits, since a tab has no other sign for it. */
export function tabTitle(chat: Pick<ChatSummary, 'title' | 'state'>): string {
  const title = Array.from(chat.title);
  const shown = title.length > TAB_TITLE_CHARS ? `${title.slice(0, TAB_TITLE_CHARS - 1).join('').trimEnd()}\u2026` : chat.title;
  return chat.state === 'waiting' ? `${shown} \u00b7 waits for you` : shown;
}

export class ChatTabs implements vscode.WebviewPanelSerializer, vscode.Disposable {
  private readonly tabs = new Map<ChatController, Tab>();
  private readonly watch: vscode.Disposable;

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly chats: Chats,
    private readonly log: (line: string) => void,
  ) {
    this.watch = chats.onDidChange(() => this.name());
  }

  /**
   * The extension goes, most often because the window is loaded again. The tabs are the
   * editor's to keep: it hands them to the extension that comes next, and closing them here
   * would send every chat back to the side bar.
   */
  dispose(): void {
    this.watch.dispose();
    for (const tab of this.tabs.values()) {
      tab.page.dispose();
    }
    this.tabs.clear();
  }

  private name(): void {
    for (const [chat, tab] of this.tabs) {
      const title = tabTitle(chat.summary(false));
      if (tab.panel.title !== title) {
        tab.panel.title = title;
      }
    }
  }

  private adopt(chat: ChatController, panel: vscode.WebviewPanel): Tab {
    const media = vscode.Uri.joinPath(this.extensionUri, 'media');
    panel.iconPath = { light: vscode.Uri.joinPath(media, 'mark-light.svg'), dark: vscode.Uri.joinPath(media, 'mark-dark.svg') };
    panel.title = tabTitle(chat.summary(false));
    const page = new ChatPage(panel.webview, this.extensionUri, this.chats, this.log);
    const tab = { panel, page };
    this.tabs.set(chat, tab);
    page.show(chat);
    panel.onDidChangeViewState(() => {
      if (!panel.visible) {
        page.hidden();
      }
      if (panel.active) {
        this.chats.touched(chat);
      }
    });
    panel.onDidDispose(() => {
      page.dispose();
      if (this.tabs.get(chat) === tab) {
        this.tabs.delete(chat);
        this.chats.tabClosed(chat);
      }
    });
    return tab;
  }

  /** Opens the tab of a chat, beside what is in front, or closes the one it has. */
  set(chat: ChatController, open: boolean): void {
    const tab = this.tabs.get(chat);
    if (!open) {
      this.tabs.delete(chat);
      tab?.panel.dispose();
    } else if (tab === undefined) {
      this.adopt(chat, vscode.window.createWebviewPanel(TAB_TYPE, 'Chat', { viewColumn: vscode.ViewColumn.Active, preserveFocus: true }, { enableFindWidget: true }));
    }
  }

  has(chat: ChatController): boolean {
    return this.tabs.has(chat);
  }

  /** Whether the tab of a chat is the one in front of its group. */
  inSight(chat: ChatController): boolean {
    return this.tabs.get(chat)?.panel.visible === true;
  }

  /**
   * Waits until the tab of a chat is the one the editor's commands are about, which it is a
   * moment after it was shown. Says no if something else keeps that place.
   */
  inFront(chat: ChatController): Promise<boolean> {
    return this.once(chat, (panel) => panel.active);
  }

  /** Waits until the tab of a chat is as `reached` says, and says no if that does not come. */
  private once(chat: ChatController, reached: (panel: vscode.WebviewPanel) => boolean): Promise<boolean> {
    const panel = this.tabs.get(chat)?.panel;
    if (panel === undefined || reached(panel)) {
      return Promise.resolve(panel !== undefined);
    }
    return new Promise((done) => {
      const end = (): void => {
        clearTimeout(timer);
        moved.dispose();
        closed.dispose();
        done(this.tabs.get(chat)?.panel === panel && reached(panel));
      };
      const timer = setTimeout(end, FRONT_MS);
      const moved = panel.onDidChangeViewState(() => (reached(panel) ? end() : undefined));
      const closed = panel.onDidDispose(() => {
        clearTimeout(timer);
        moved.dispose();
        done(false);
      });
    });
  }

  /** The page of a chat's tab reported in. */
  isLoaded(chat: ChatController): boolean {
    return this.tabs.get(chat)?.page.isLoaded === true;
  }

  /** Brings the tab of a chat to the front, opening it if it has none, and tells its page. */
  async reveal(chat: ChatController, message: ToView): Promise<void> {
    this.set(chat, true);
    const tab = this.tabs.get(chat);
    tab?.page.hold(message);
    // Without the focus, as in the side bar: the page takes it, and nothing else does after it.
    // It cannot while its tab is behind another one.
    tab?.panel.reveal(undefined, true);
    await this.once(chat, (panel) => panel.visible);
    tab?.page.deliver();
  }

  /** Has the editor give the tab of a chat the focus, with the window it is in. */
  raise(chat: ChatController): void {
    this.tabs.get(chat)?.panel.reveal(undefined, false);
  }

  /**
   * A tab the editor kept over a reload. Its page says which chat it showed; if the window
   * still knows that chat, the tab is its again, and otherwise it closes.
   */
  deserializeWebviewPanel(panel: vscode.WebviewPanel, state: unknown): Thenable<void> {
    const key = typeof state === 'object' && state !== null ? (state as { chat?: unknown }).chat : undefined;
    const chat = typeof key === 'string' ? this.chats.byKey(key) : undefined;
    if (chat === undefined || this.tabs.has(chat)) {
      panel.dispose();
    } else {
      chat.place = 'tab';
      this.adopt(chat, panel);
    }
    return Promise.resolve();
  }
}
