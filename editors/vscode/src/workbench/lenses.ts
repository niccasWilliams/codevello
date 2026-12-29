// Beside a line of a pipeline file whose version is behind, missing or moving: a word about
// it and the way to change it. Read from the program once for a folder and again when a file
// is saved; never while typing. Switched off with `codevello.versionHints`.

import * as vscode from 'vscode';
import type { ChatController } from '../chat/controller';
import type { VersionUse } from '../shared/workbench';
import { versionHints } from '../shared/versionHints';
import { versions } from '../shared/workbenchRead';
import type { Program } from './desk';
import { roots } from './panel';

const FILES: vscode.DocumentSelector = { scheme: 'file', pattern: '**/*.{yml,yaml}' };

/** Two paths of the same file, on a file system that may not tell capitals apart. */
function samePath(one: string, other: string): boolean {
  const [a, b] = [vscode.Uri.file(one).fsPath, vscode.Uri.file(other).fsPath];
  return process.platform === 'win32' || process.platform === 'darwin' ? a.toLowerCase() === b.toLowerCase() : a === b;
}

export class VersionLenses implements vscode.CodeLensProvider, vscode.Disposable {
  private readonly changed = new vscode.EventEmitter<void>();
  readonly onDidChangeCodeLenses = this.changed.event;
  private known: { readonly cwd: string; readonly uses: Promise<readonly VersionUse[]> } | undefined;
  private readonly watch: vscode.Disposable[];

  constructor(
    private readonly controller: ChatController,
    /** What answers: the program, or what stands in for it in a test. */
    private readonly program: () => Program,
  ) {
    this.watch = [
      vscode.languages.registerCodeLensProvider(FILES, this),
      vscode.workspace.onDidSaveTextDocument((document) => {
        if (vscode.languages.match(FILES, document) > 0) {
          this.again();
        }
      }),
      vscode.workspace.onDidChangeConfiguration((event) => {
        if (event.affectsConfiguration('codevello.versionHints') || event.affectsConfiguration('codevello.gitlab.roots')) {
          this.again();
        }
      }),
      // A program that came up, or came up anew, may know what the one before did not.
      controller.onDidChange(() => {
        if (this.known === undefined && this.controller.greeted) {
          this.changed.fire();
        }
      }),
    ];
  }

  dispose(): void {
    this.changed.dispose();
    for (const entry of this.watch) {
      entry.dispose();
    }
  }

  /** Forgets what was read, so that the next look asks the program. */
  again(): void {
    this.known = undefined;
    this.changed.fire();
  }

  private uses(cwd: string): Promise<readonly VersionUse[]> {
    if (this.known?.cwd !== cwd) {
      const kept = roots();
      // A program that does not know versions, or does not run, has nothing to say: no hints.
      const greeted = this.controller.greeted;
      const uses = this.program()
        .call('repo/versions', { cwd, ...(kept.length > 0 ? { roots: kept } : {}) })
        .then(
          (answer) => versions(answer).uses,
          () => {
            if (!greeted && this.known?.uses === uses) {
              // Asked before the program ran: it is asked again once it does.
              this.known = undefined;
            }
            return [];
          },
        );
      this.known = { cwd, uses };
    }
    return this.known.uses;
  }

  async provideCodeLenses(document: vscode.TextDocument): Promise<vscode.CodeLens[]> {
    const folder = this.controller.project;
    if (folder === undefined || !vscode.workspace.getConfiguration('codevello').get<boolean>('versionHints', true)) {
      return [];
    }
    if (vscode.workspace.getWorkspaceFolder(document.uri)?.uri.toString() !== folder.uri.toString()) {
      return [];
    }
    const hints = versionHints(await this.uses(folder.uri.fsPath), document.uri.fsPath, samePath);
    return hints
      .filter((hint) => hint.line <= document.lineCount)
      .map((hint) => new vscode.CodeLens(new vscode.Range(hint.line - 1, 0, hint.line - 1, 0), { title: `$(versions) ${hint.text} \u00b7 ${hint.action}`, command: 'codevello.changeVersion', arguments: [hint.use], tooltip: 'Opens the workbench with the versions to choose from. Nothing changes until you confirm.' }));
  }
}
