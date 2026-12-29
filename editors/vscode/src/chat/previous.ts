// The earlier chats of the project, in the editor's own list to choose from. That list is
// searched by typing, worked with the keyboard alone (Tab leads from the search to the
// list and on to the button of a row) and read out by a screen reader the way every other
// list of the editor is, and it is there when the view is not.

import * as vscode from 'vscode';
import { type ChatEntry, listed } from '../shared/chats';
import type { Chats } from './chats';

interface Row extends vscode.QuickPickItem {
  readonly chat: ChatEntry;
}

const DELETE: vscode.QuickInputButton = { iconPath: new vscode.ThemeIcon('trash'), tooltip: 'Delete This Chat' };

/**
 * Shows the list. Choosing a chat opens it beside those that are open; the button of a row deletes that
 * chat, after a question, and leaves the list open.
 */
export async function pickChat(controller: Chats): Promise<void> {
  if (!controller.canOpenChats) {
    // Before the program said what it can do, nothing is known of its chats.
    void vscode.window.showInformationMessage(controller.greeted ? 'This version of the codevello program keeps no chats.' : 'The codevello program is not running yet.');
    return;
  }
  const picker = vscode.window.createQuickPick<Row>();
  const folder = controller.project?.name ?? 'this folder';
  picker.title = 'Previous Chats';
  picker.matchOnDescription = true;
  const fill = async (): Promise<void> => {
    picker.busy = true;
    try {
      const chats = await controller.chats();
      const now = Date.now();
      picker.items = chats.map((chat) => ({ ...listed(chat, now), chat, buttons: [DELETE] }));
      // Enter on the chat that is open already would do nothing.
      picker.activeItems = picker.items.filter((row) => !row.chat.current).slice(0, 1);
      picker.placeholder = chats.length === 0 ? `No chat of ${folder} has been saved yet` : `Search the chats of ${folder}`;
    } catch (error) {
      picker.hide();
      void vscode.window.showWarningMessage(`The chats could not be listed: ${error instanceof Error ? error.message : 'unknown error'}`);
    }
    picker.busy = false;
  };
  const remove = async (chat: ChatEntry): Promise<void> => {
    // The question takes the focus; the list stays, for the next chat to go.
    picker.ignoreFocusOut = true;
    const gone = await controller.deleteChat(chat);
    if (gone) {
      await fill();
    }
    picker.ignoreFocusOut = false;
    picker.show();
  };
  picker.onDidAccept(() => {
    const chosen = picker.selectedItems[0];
    if (chosen === undefined) {
      return;
    }
    picker.hide();
    void controller.openChat(chosen.chat.id).then(() => controller.focus());
  });
  picker.onDidTriggerItemButton(({ item }) => void remove(item.chat));
  picker.onDidHide(() => picker.dispose());
  picker.show();
  await fill();
}
