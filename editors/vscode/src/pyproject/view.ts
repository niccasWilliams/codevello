// `pyproject.toml` beside its text: a page that says what the file means, and follows it
// while it is typed. The program reads the file, from the text the editor holds; this side
// asks, passes the answer on, and moves the cursor to a line on a click. The text stays the
// editor's: nothing here changes the file.

import { randomBytes } from 'node:crypto';
import { basename, dirname } from 'node:path';
import * as vscode from 'vscode';
import type { Chats } from '../chat/chats';
import { samePath } from '../shared/paths';
import { type FilePlace, fromPyprojectPage, placesOf, pyproject, type PyprojectCommand, type PyprojectState, type ToPyproject } from '../shared/pyproject';
import { isRecord } from '../shared/read';
import { unlinked } from '../shared/untrusted';
import { failureOf } from '../shared/workbenchMessages';
import type { Program } from '../workbench/desk';
import { sameFolder } from '../workbench/folders';
import { roots } from '../workbench/panel';

export const FILE_NAME = 'pyproject.toml';
/** As much as the program takes. A file beyond it is none that is written by hand. */
const MAX_TEXT_CHARS = 1_000_000;
/** How long typing may pause before the page follows. */
const TYPING_SETTLE_MS = 200;
/** After a file was saved or the window came back: other files the answer rests on may be new. */
const AROUND_SETTLE_MS = 400;

export interface PyprojectHost {
  command(name: PyprojectCommand): void;
  /** Opens the place where a version is changed, for a use the program named. */
  changeVersion(use: string): void;
  log(line: string): void;
}

export function isPyproject(document: vscode.TextDocument): boolean {
  return document.uri.scheme === 'file' && basename(document.uri.fsPath) === FILE_NAME;
}

export class PyprojectView implements vscode.Disposable {
  private panel: vscode.WebviewPanel | undefined;
  private ready = false;
  /** The file the page is about. */
  private document: vscode.TextDocument | undefined;
  private program: Program;
  private standIn = false;
  private serial = 0;
  private asked: AbortController | undefined;
  private timer: ReturnType<typeof setTimeout> | undefined;
  /** Whether the text in sight was answered for, so that a program that comes up later is asked. */
  private answered = false;
  /** The files the last answer named. Only they are opened on a click of the page. */
  private places: FilePlace[] = [];
  private told = '';
  private readonly watch: vscode.Disposable[];

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly controller: Chats,
    private readonly host: PyprojectHost,
  ) {
    this.program = { call: (method, params, calledOff) => controller.call(method, params, false, calledOff) };
    this.watch = [
      controller.onDidChange(() => {
        this.tellState();
        if (!this.answered && (this.standIn || controller.greeted)) {
          this.soon(0);
        }
      }),
      vscode.window.onDidChangeActiveTextEditor((editor) => {
        // Another such file in front: the page is about that one from now on.
        if (this.panel !== undefined && editor !== undefined && isPyproject(editor.document) && editor.document !== this.document) {
          this.follow(editor.document);
        }
      }),
      vscode.workspace.onDidChangeTextDocument((change) => {
        if (change.document === this.document && change.contentChanges.length > 0) {
          this.soon(TYPING_SETTLE_MS);
        }
      }),
      // The pipeline, the lock file and the files of other repositories are read from disk.
      vscode.workspace.onDidSaveTextDocument(() => this.soon(AROUND_SETTLE_MS)),
      vscode.window.onDidChangeWindowState((state) => {
        if (state.focused) {
          this.soon(AROUND_SETTLE_MS);
        }
      }),
      vscode.window.onDidChangeTextEditorSelection((change) => {
        if (change.textEditor.document === this.document) {
          this.post({ type: 'cursor', line: change.textEditor.selection.active.line + 1 });
        }
      }),
      vscode.workspace.onDidChangeConfiguration((change) => {
        if (change.affectsConfiguration('codevello.gitlab.roots')) {
          this.soon(0);
        }
      }),
      vscode.workspace.onDidGrantWorkspaceTrust(() => this.tellState()),
    ];
  }

  dispose(): void {
    clearTimeout(this.timer);
    this.asked?.abort();
    for (const entry of this.watch) {
      entry.dispose();
    }
    this.panel?.dispose();
  }

  /** For tests: whether the tab is open, whether its page reported in, and what it is about. */
  get isOpen(): boolean {
    return this.panel !== undefined;
  }

  get isLoaded(): boolean {
    return this.ready;
  }

  get file(): string | undefined {
    return this.document?.uri.fsPath;
  }

  /** How many texts were asked about so far. */
  get reads(): number {
    return this.serial;
  }

  /**
   * For tests and for trying the page out: answers come from `program` in place of the
   * codevello program. Nothing in the extension calls this.
   */
  useProgram(program: Program): void {
    this.program = program;
    this.standIn = true;
    this.told = '';
    this.tellState();
    this.soon(0);
  }

  /** Opens the page beside the text of `file`, or of the file in front. */
  async show(file?: vscode.Uri): Promise<void> {
    const front = vscode.window.activeTextEditor?.document;
    let document = front !== undefined && isPyproject(front) && (file === undefined || samePath(file.fsPath, front.uri.fsPath)) ? front : undefined;
    if (document === undefined && file !== undefined && file.scheme === 'file' && basename(file.fsPath) === FILE_NAME) {
      try {
        document = await vscode.workspace.openTextDocument(file);
      } catch (error) {
        void vscode.window.showWarningMessage(unlinked(`Codevello: the file could not be opened. ${error instanceof Error ? error.message : String(error)}`));
        return;
      }
    }
    if (document === undefined) {
      void vscode.window.showInformationMessage(`Codevello: open a ${FILE_NAME} to see it read.`);
      return;
    }
    if (this.panel !== undefined) {
      this.follow(document);
      this.panel.reveal(undefined, true);
      return;
    }
    this.document = document;
    const dist = vscode.Uri.joinPath(this.extensionUri, 'dist');
    const media = vscode.Uri.joinPath(this.extensionUri, 'media');
    // Beside the text and without taking the cursor from it, as the preview of Markdown does.
    const panel = vscode.window.createWebviewPanel('codevello.pyproject', this.title(), { viewColumn: vscode.ViewColumn.Beside, preserveFocus: true }, {
      enableScripts: true,
      localResourceRoots: [dist],
      // What is unfolded stays so while another tab is looked at.
      retainContextWhenHidden: true,
    });
    panel.iconPath = { light: vscode.Uri.joinPath(media, 'mark-light.svg'), dark: vscode.Uri.joinPath(media, 'mark-dark.svg') };
    panel.webview.html = this.html(panel.webview, dist);
    panel.webview.onDidReceiveMessage((raw: unknown) => this.receive(raw));
    panel.onDidChangeViewState(() => {
      // Out of sight nothing was asked: what is shown may be old.
      if (panel.visible && !this.answered) {
        this.soon(0);
      }
    });
    panel.onDidDispose(() => {
      clearTimeout(this.timer);
      this.asked?.abort();
      this.panel = undefined;
      this.document = undefined;
      this.ready = false;
      this.answered = false;
      this.places = [];
      this.told = '';
    });
    this.panel = panel;
  }

  private title(): string {
    const folder = this.document === undefined ? '' : basename(dirname(this.document.uri.fsPath));
    return folder === '' ? `Preview ${FILE_NAME}` : `Preview ${FILE_NAME} (${folder})`;
  }

  private follow(document: vscode.TextDocument): void {
    if (document === this.document) {
      return;
    }
    this.document = document;
    this.answered = false;
    this.places = [];
    if (this.panel !== undefined) {
      this.panel.title = this.title();
    }
    this.tellState();
    this.soon(0);
  }

  private receive(raw: unknown): void {
    const message = fromPyprojectPage(raw);
    if (message === undefined) {
      this.host.log('ignored a message of the pyproject page that is none');
      return;
    }
    switch (message.type) {
      case 'ready':
        this.ready = true;
        this.told = '';
        this.tellState();
        if (!this.controller.wasStarted && !this.standIn && vscode.workspace.isTrusted) {
          // The page asks the program, so it is started for it.
          void this.controller.start();
        }
        this.soon(0);
        return;
      case 'open':
        void this.reveal(message.line);
        return;
      case 'openPlace': {
        // Only what the program named: a page cannot have any file opened.
        const known = this.places.find((place) => samePath(place.path, message.path));
        if (known !== undefined) {
          void this.openPlace(known.path, message.line);
        }
        return;
      }
      case 'changeVersion':
        this.host.changeVersion(message.use);
        return;
      case 'command':
        this.host.command(message.name);
        return;
    }
  }

  /** The folder the program is asked about: the one of the workspace the file is in. */
  private cwd(document: vscode.TextDocument): string {
    return vscode.workspace.getWorkspaceFolder(document.uri)?.uri.fsPath ?? dirname(document.uri.fsPath);
  }

  private state(): PyprojectState {
    const document = this.document;
    const file = document === undefined ? FILE_NAME : vscode.workspace.asRelativePath(document.uri, (vscode.workspace.workspaceFolders?.length ?? 0) > 1);
    const blocked = this.controller.frame().blocked;
    const running = this.standIn || this.controller.greeted;
    const project = this.controller.project?.uri.fsPath;
    const why: Pick<PyprojectState, 'why' | 'whyAction'> = running
      ? {}
      : !vscode.workspace.isTrusted || blocked?.kind === 'untrusted'
        ? { why: 'Codevello does not start in Restricted Mode. Trust the workspace to see this file read.', whyAction: 'manageTrust' }
        : blocked?.kind === 'failed'
          ? { why: `${blocked.title}. ${blocked.detail}`, whyAction: 'restart' }
          : blocked?.kind === 'noFolder'
            ? { why: 'Codevello reads the file with the program that runs for a project folder. Open the folder of this file to see it read.' }
            : { why: 'Codevello is starting\u2026' };
    // A version is changed in the workbench, which is about the project folder.
    const canChange = document !== undefined && project !== undefined && sameFolder(project, this.cwd(document));
    return { file, ...why, canChange };
  }

  private tellState(): void {
    const state = this.state();
    const said = JSON.stringify(state);
    if (said !== this.told) {
      this.told = said;
      this.post({ type: 'state', state });
    }
  }

  /** Asked anew after every wait: the page may have been closed meanwhile. */
  private isClosed(): boolean {
    return this.panel === undefined;
  }

  private post(message: ToPyproject): void {
    if (this.panel !== undefined && this.ready) {
      void this.panel.webview.postMessage(message);
    }
  }

  /** Reads again in a moment. Several reasons at once are one. */
  private soon(wait: number): void {
    if (this.panel === undefined || !this.ready) {
      return;
    }
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.read(), wait);
  }

  private async read(): Promise<void> {
    let document = this.document;
    if (this.panel === undefined || document === undefined) {
      return;
    }
    if (!this.panel.visible) {
      // Nobody looks: it is read when the tab comes back.
      this.answered = false;
      return;
    }
    if (!this.standIn && !this.controller.greeted) {
      this.answered = false;
      return;
    }
    if (document.isClosed) {
      // The tab with the text was closed. The page stays, about the file as it is on disk.
      try {
        document = await vscode.workspace.openTextDocument(document.uri);
        this.document = document;
      } catch {
        this.post({ type: 'failure', reason: 'other', message: 'The file is no longer there.' });
        return;
      }
    }
    // An older question is of no use any more: the program need not finish it.
    this.asked?.abort();
    const asked = new AbortController();
    this.asked = asked;
    const serial = ++this.serial;
    const text = document.getText();
    if (text.length > MAX_TEXT_CHARS) {
      this.answered = true;
      this.post({ type: 'failure', reason: 'tooLarge', message: 'The file is too large to be shown this way.' });
      return;
    }
    this.post({ type: 'reading' });
    const kept = roots();
    try {
      const answer = await this.program.call('repo/pyproject', { cwd: this.cwd(document), path: document.uri.fsPath, text, ...(kept.length > 0 ? { roots: kept } : {}) }, asked.signal);
      if (serial !== this.serial || this.isClosed()) {
        return;
      }
      this.answered = true;
      const read = pyproject(answer);
      // While the text cannot be read the page keeps what it showed, and with it these.
      if (read !== undefined && read.broken === undefined) {
        this.places = placesOf(read);
      }
      this.post({ type: 'answer', serial, answer });
    } catch (error) {
      if (serial !== this.serial || asked.signal.aborted || this.isClosed()) {
        return;
      }
      const fields = isRecord(error) ? error : {};
      const failure = failureOf({
        message: error instanceof Error ? error.message : String(error),
        code: fields['code'],
        data: fields['data'],
        closed: (error instanceof Error && error.name === 'ConnectionClosed') || fields['closed'] === true,
      });
      if (failure.reason === 'cancelled') {
        return;
      }
      // A program that stopped is asked again once it runs.
      this.answered = failure.reason !== 'stopped';
      const reason = failure.reason === 'unsupported' || failure.reason === 'stopped' ? failure.reason : 'other';
      this.post({ type: 'failure', reason, message: unlinked(failure.message) });
    }
  }

  /** Puts the cursor on a line of the file, in the editor that shows it. */
  private async reveal(line: number): Promise<void> {
    const document = this.document;
    if (document === undefined) {
      return;
    }
    try {
      const open = document.isClosed ? await vscode.workspace.openTextDocument(document.uri) : document;
      const shown = vscode.window.visibleTextEditors.find((editor) => editor.document === open);
      const at = Math.min(Math.max(line, 1), Math.max(open.lineCount, 1)) - 1;
      // Not in the column of the page itself: the text belongs beside it.
      const beside = this.panel?.viewColumn === vscode.ViewColumn.One ? vscode.ViewColumn.Two : vscode.ViewColumn.One;
      const editor = await vscode.window.showTextDocument(open, { viewColumn: shown?.viewColumn ?? beside, preserveFocus: false, preview: false });
      const range = new vscode.Range(at, 0, at, 0);
      editor.selection = new vscode.Selection(range.start, range.start);
      editor.revealRange(range, vscode.TextEditorRevealType.InCenterIfOutsideViewport);
    } catch (error) {
      void vscode.window.showWarningMessage(unlinked(`Codevello: the line could not be shown. ${error instanceof Error ? error.message : String(error)}`));
    }
  }

  private async openPlace(path: string, line: number | undefined): Promise<void> {
    try {
      const document = await vscode.workspace.openTextDocument(vscode.Uri.file(path));
      const shown = vscode.window.visibleTextEditors.find((editor) => editor.document === this.document);
      const at = line === undefined ? {} : { selection: new vscode.Range(line - 1, 0, line - 1, 0) };
      await vscode.window.showTextDocument(document, { ...at, preview: true, viewColumn: shown?.viewColumn ?? vscode.ViewColumn.One });
    } catch (error) {
      void vscode.window.showWarningMessage(unlinked(`Codevello: this could not be opened. ${error instanceof Error ? error.message : String(error)}`));
    }
  }

  /** The page, under the same policy as the chat: this extension's script and style, nothing else. */
  private html(webview: vscode.Webview, dist: vscode.Uri): string {
    const nonce = randomBytes(16).toString('base64');
    const script = webview.asWebviewUri(vscode.Uri.joinPath(dist, 'pyproject.js')).toString();
    const style = webview.asWebviewUri(vscode.Uri.joinPath(dist, 'pyproject.css')).toString();
    const policy = ["default-src 'none'", `style-src ${webview.cspSource}`, `script-src 'nonce-${nonce}'`, "form-action 'none'", "base-uri 'none'"].join('; ');
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${policy}">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${style}">
<title>Preview ${FILE_NAME}</title>
</head>
<body class="pyproject-page">
</body>
<script nonce="${nonce}" src="${script}"></script>
</html>`;
  }
}
