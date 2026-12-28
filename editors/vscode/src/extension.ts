// Entry point: wires the chat view to the editor. Nothing here reads or writes project
// files or runs a command; that is the program's work, under its own rules.

import * as vscode from 'vscode';
import { ChatController } from './chat/controller';
import { DiffDocuments, DIFF_SCHEME } from './chat/diffs';
import { ChatView, VIEW_ID } from './chat/view';

/** What a test may use to drive the chat the way the view does. */
export interface TestApi {
  readonly controller: ChatController;
  readonly view: ChatView;
}

/** How long the editor may move the cursor before the context shown follows. */
const SELECTION_SETTLE_MS = 150;

export function activate(context: vscode.ExtensionContext): TestApi | undefined {
  const log = vscode.window.createOutputChannel('Codevello', { log: true });
  const diffs = new DiffDocuments();
  const version = (context.extension.packageJSON as { version?: string }).version ?? '';
  const controller = new ChatController(
    {
      extensionDir: context.extensionPath,
      storageDir: context.globalStorageUri.fsPath,
      version,
      log: (line) => log.info(line),
      showLog: () => log.show(true),
    },
    diffs,
  );
  const view = new ChatView(context.extensionUri, controller, (line) => log.warn(line));

  let settle: NodeJS.Timeout | undefined;
  const editorChanged = (): void => {
    clearTimeout(settle);
    settle = setTimeout(() => controller.editorChanged(), SELECTION_SETTLE_MS);
  };
  const restart = (): void => void controller.start();

  context.subscriptions.push(
    log,
    { dispose: () => controller.dispose() },
    { dispose: () => clearTimeout(settle) },
    vscode.workspace.registerTextDocumentContentProvider(DIFF_SCHEME, diffs),
    vscode.window.registerWebviewViewProvider(VIEW_ID, view),
    vscode.window.onDidChangeActiveTextEditor(editorChanged),
    vscode.window.onDidChangeTextEditorSelection(editorChanged),
    vscode.workspace.onDidGrantWorkspaceTrust(restart),
    vscode.workspace.onDidChangeWorkspaceFolders(restart),
    vscode.workspace.onDidChangeConfiguration((change) => {
      if (change.affectsConfiguration('codevello.executablePath')) {
        restart();
      }
    }),
    vscode.commands.registerCommand('codevello.newChat', () => controller.newChat()),
    vscode.commands.registerCommand('codevello.stop', () => controller.stop()),
    vscode.commands.registerCommand('codevello.restart', restart),
    vscode.commands.registerCommand('codevello.showLog', () => log.show(true)),
    vscode.commands.registerCommand('codevello.focus', () => view.focus()),
    vscode.commands.registerCommand('codevello.setupConnection', async () => {
      await view.focus();
      await controller.openSetup();
    }),
  );
  restart();
  return context.extensionMode === vscode.ExtensionMode.Test ? { controller, view } : undefined;
}

export function deactivate(): void {
  // The controller is disposed with the subscriptions, which ends the program.
}
