// The program in the editor's terminal: the same one the chat uses, started by the user.
//
// It is started as the terminal's own process, without a shell in between, so no path or
// argument is ever read as a command. What it may do there is decided by the program.

import * as path from 'node:path';
import * as vscode from 'vscode';
import type { Located } from './agent/locate';
import { ensureExecutable } from './agent/process';

const NAME = 'Codevello';

/**
 * Shows the terminal that runs the program in `folder`, starting it if none is open.
 * Nothing starts in a workspace that is not trusted, as for the chat.
 */
export function openInTerminal(located: Located, folder: vscode.WorkspaceFolder | undefined): string | undefined {
  if (!vscode.workspace.isTrusted) {
    return 'Codevello does not start in Restricted Mode. Trust the workspace first.';
  }
  if (located.kind === 'missing') {
    return located.reason;
  }
  const open = vscode.window.terminals.find(
    (terminal) => terminal.exitStatus === undefined && 'shellPath' in terminal.creationOptions && terminal.creationOptions.shellPath === located.path,
  );
  if (open !== undefined) {
    open.show();
    return undefined;
  }
  if (located.source === 'bundled') {
    ensureExecutable(located.path);
  }
  vscode.window
    .createTerminal({
      name: NAME,
      shellPath: located.path,
      ...(folder === undefined ? {} : { cwd: folder.uri }),
      iconPath: new vscode.ThemeIcon('terminal'),
    })
    .show();
  return undefined;
}

/**
 * Makes `codevello` a command in the editor's terminals by naming the folder of the
 * program that came with the extension at the end of the search path. At the end, so that
 * a `codevello` the user installed is found first and stays the one that runs.
 */
export function offerInTerminals(
  collection: vscode.GlobalEnvironmentVariableCollection,
  located: Located,
): void {
  const wanted =
    vscode.workspace.isTrusted &&
    vscode.workspace.getConfiguration('codevello').get<boolean>('terminal.addToPath', true) &&
    located.kind === 'found' &&
    located.source === 'bundled';
  if (!wanted) {
    collection.clear();
    return;
  }
  const entry = `${path.delimiter}${path.dirname(located.path)}`;
  if (collection.get('PATH')?.value !== entry) {
    collection.description = 'Makes the `codevello` command available, after any you installed yourself';
    collection.append('PATH', entry);
  }
}
