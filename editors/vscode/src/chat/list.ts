// The open chats in one place: the editor's own list in the side bar, above the chat. Each
// row says what its chat is called, what it does right now, whether it waits for the user
// and what it has running in the background, and a press leads there. A row keeps its
// place: nothing moves because a chat began to wait.
//
// It is the editor's list, so it is worked with the keyboard, read out by a screen reader
// and drawn in the colours of the theme like every other list of the editor.

import * as vscode from 'vscode';
import { type ChatSummary, described, spoken } from '../shared/openChats';
import type { Chats } from './chats';

export const LIST_ID = 'codevello.chats';
/** How many chats are open, for what is offered only once there are several. */
const COUNT_KEY = 'codevello.chatCount';

const SIGN: Readonly<Record<ChatSummary['state'], vscode.ThemeIcon>> = {
  // The one colour of the list: it marks the chats that cannot go on without the user.
  waiting: new vscode.ThemeIcon('bell-dot', new vscode.ThemeColor('notificationsWarningIcon.foreground')),
  running: new vscode.ThemeIcon('loading~spin'),
  opening: new vscode.ThemeIcon('loading~spin'),
  idle: new vscode.ThemeIcon('comment'),
};

/**
 * How much of a title a row shows while its chat does something. The editor gives the name
 * all the room and cuts the line beside it first, and in a narrow side bar that line would
 * be gone: so the name makes room for the words that say what goes on.
 */
const BUSY_TITLE_CHARS = 22;

function shortTitle(chat: ChatSummary, line: string): string {
  const title = Array.from(chat.title);
  return line === '' || title.length <= BUSY_TITLE_CHARS ? chat.title : `${title.slice(0, BUSY_TITLE_CHARS - 1).join('').trimEnd()}\u2026`;
}

export class ChatList implements vscode.TreeDataProvider<string>, vscode.Disposable {
  private rows: readonly ChatSummary[] = [];
  private readonly view: vscode.TreeView<string>;
  /** The row that is marked as the chat in front. */
  private marked: string | undefined;
  private several = false;
  private drawn = '';
  private held = false;
  private gone = false;
  private readonly changed = new vscode.EventEmitter<void>();
  readonly onDidChangeTreeData = this.changed.event;
  private readonly watch: vscode.Disposable;

  constructor(private readonly chats: Chats) {
    this.view = vscode.window.createTreeView(LIST_ID, { treeDataProvider: this });
    this.watch = vscode.Disposable.from(
      chats.onDidChange(() => this.sync()),
      this.view.onDidChangeVisibility(() => this.mark()),
    );
    this.sync();
  }

  dispose(): void {
    this.gone = true;
    this.watch.dispose();
    this.view.dispose();
    this.changed.dispose();
  }

  /**
   * The chat in front is the selected row, as the editor marks the file in front in its
   * explorer. Only while the list is in sight: to reveal a row would bring the list up.
   */
  private mark(): void {
    const current = this.rows.find((row) => row.current)?.key;
    if (!this.view.visible || current === undefined || (current === this.marked && this.view.selection[0] === current)) {
      return;
    }
    this.marked = current;
    this.view.reveal(current, { select: true, focus: false }).then(undefined, () => undefined);
  }

  getParent(): undefined {
    return undefined;
  }

  /**
   * A list that had the focus takes it again when the editor has drawn it anew, even if a page
   * took it meanwhile and the window does not know yet. Going to a chat changes the rows, so
   * they are drawn once its page has the focus.
   */
  private sync(): void {
    if (this.chats.underWay) {
      this.hold();
    } else if (!this.gone) {
      this.draw();
    }
  }

  private hold(): void {
    if (!this.held) {
      this.held = true;
      void this.chats.settled().then(() => {
        this.held = false;
        this.sync();
      });
    }
  }

  private draw(): void {
    const rows = this.chats.list();
    const several = this.chats.severalProjects;
    const drawn = JSON.stringify([rows.map((row) => [row.key, row.title, row.state, row.doing, row.commands, row.place, row.current, row.project, row.changed.length]), several]);
    if (drawn === this.drawn) {
      return;
    }
    if (rows.length !== this.rows.length) {
      void vscode.commands.executeCommand('setContext', COUNT_KEY, rows.length);
    }
    this.drawn = drawn;
    this.rows = rows;
    this.several = several;
    this.changed.fire();
    this.mark();
  }

  getChildren(parent?: string): string[] {
    return parent === undefined ? this.rows.map((row) => row.key) : [];
  }

  getTreeItem(key: string): vscode.TreeItem {
    const chat = this.rows.find((row) => row.key === key);
    if (chat === undefined) {
      return new vscode.TreeItem('');
    }
    const line = described(chat, this.several);
    const item = new vscode.TreeItem(shortTitle(chat, line));
    item.id = chat.key;
    item.description = line;
    item.iconPath = SIGN[chat.state];
    item.contextValue = `chat-${chat.place}`;
    item.command = { command: 'codevello.showChat', title: 'Show Chat', arguments: [chat.key] };
    item.accessibilityInformation = { label: `${spoken(chat, this.several)}${chat.current ? ', current chat' : ''}` };
    const files = chat.changed.slice(-8);
    const more = chat.changed.length - files.length;
    item.tooltip = [
      chat.title,
      line === '' ? 'Nothing runs' : line,
      ...(files.length === 0 ? [] : [`Changed: ${files.join(', ')}${more > 0 ? ` and ${more} more` : ''}`]),
    ].join('\n');
    return item;
  }
}
