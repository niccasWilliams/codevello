// The workbench: a page in an editor tab about the repository one works in. The page asks,
// `Desk` decides what is passed on to the program, and whatever only the editor can do, such
// as opening a file or the browser, is done here.

import { randomBytes } from 'node:crypto';
import * as vscode from 'vscode';
import type { Chats } from '../chat/chats';
import { samePath } from '../shared/paths';
import { unlinked } from '../shared/untrusted';
import { fromWorkbench, type Intent, type ToWorkbench, type WorkbenchChat, type WorkbenchCommand, type WorkbenchPart, type WorkbenchState } from '../shared/workbenchMessages';
import { actionRequest } from '../shared/workbenchRead';
import { Desk, type Program } from './desk';

export interface WorkbenchHost {
  confirm(message: string, detail: string, action: string): Promise<boolean>;
  command(name: WorkbenchCommand): void;
  log(line: string): void;
  /** Opens a chat with a task in its prompt and brings it to the front. Nothing is sent. */
  ask(task: { readonly title?: string; readonly prompt: string }): void;
  /** Brings one of the open chats to the front. */
  showChat(key: string): void;
  /** Something was changed from the workbench. */
  changed(): void;
}

/** The folders the user keeps other checkouts in. The setting is one of the machine, never of a workspace. */
export function roots(): string[] {
  const kept = vscode.workspace.getConfiguration('codevello.gitlab').get<unknown>('roots', []);
  return Array.isArray(kept) ? kept.filter((entry): entry is string => typeof entry === 'string' && entry !== '') : [];
}

/** Text documents with changes that are not on disk yet, among `paths`. */
function unsaved(paths: readonly string[]): vscode.TextDocument[] {
  const isNamed = (file: string): boolean => paths.some((path) => samePath(path, file));
  return vscode.workspace.textDocuments.filter((document) => document.isDirty && document.uri.scheme === 'file' && isNamed(document.uri.fsPath));
}

export class WorkbenchPanel implements vscode.Disposable {
  private panel: vscode.WebviewPanel | undefined;
  private ready = false;
  private wanted: { part?: WorkbenchPart; intent?: Intent } | undefined;
  private told = '';
  private part: WorkbenchPart | undefined;
  private program: Program;
  private standIn = false;
  private desk: Desk;
  private readonly watch: vscode.Disposable[];
  private staleTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly controller: Chats,
    private readonly host: WorkbenchHost,
  ) {
    this.program = { call: (method, params, calledOff) => controller.call(method, params, false, calledOff) };
    this.desk = this.newDesk();
    this.watch = [
      controller.onDidChange(() => this.tellState()),
      // What the page shows is read from files and from Git: when those change, it looks again.
      vscode.workspace.onDidSaveTextDocument(() => this.stale()),
      vscode.window.onDidChangeWindowState((state) => {
        if (state.focused) {
          this.stale();
        }
      }),
    ];
  }

  dispose(): void {
    clearTimeout(this.staleTimer);
    for (const entry of this.watch) {
      entry.dispose();
    }
    this.panel?.dispose();
  }

  /** For tests: whether the tab is open, and whether its page reported in. */
  get isOpen(): boolean {
    return this.panel !== undefined;
  }

  get isLoaded(): boolean {
    return this.ready;
  }

  /**
   * For tests and for trying the page out: answers come from `program` in place of the
   * codevello program. Nothing in the extension calls this.
   */
  useProgram(program: Program): void {
    this.desk.dropAll();
    this.program = program;
    this.standIn = true;
    this.desk = this.newDesk();
    this.told = '';
    this.tellState();
    this.post({ type: 'stale' });
  }

  /**
   * Shows what an action would do, the way every change is shown: the workbench opens at the
   * part the action belongs to, with the usual preview of the program. Nothing is run by this;
   * that takes the button of the preview. For whoever has an action the program proposed, such
   * as a card in the chat. Answers `false` for anything that is no action of the workbench.
   */
  propose(action: unknown): boolean {
    const request = actionRequest(action);
    if (request === undefined) {
      return false;
    }
    // What is said on the button of a card is no part of what is asked.
    const { label, ...asked } = request;
    const kind = request.kind;
    const part: WorkbenchPart =
      kind === 'repo.changeVersion' || kind === 'gitlab.replaceVersion' ? 'versions' : kind === 'repo.saveEnvironment' || kind === 'repo.shareProfile' ? 'environment' : kind.startsWith('repo.') ? 'map' : kind === 'gitlab.retryJob' || kind === 'gitlab.runManualJob' || kind === 'gitlab.cancelPipeline' ? 'pipeline' : 'branches';
    this.show(part, { kind: 'change', request: { ...asked, kind }, label: typeof label === 'string' ? label : '' });
    return true;
  }

  /** What answers the workbench: the program, or what stands in for it in a test. */
  get source(): Program {
    return this.program;
  }

  private cwd(): string | undefined {
    return this.controller.project?.uri.fsPath;
  }

  private newDesk(): Desk {
    return new Desk(
      { call: (method, params, calledOff) => this.program.call(method, params, calledOff) },
      {
        post: (message) => this.post(message),
        cwd: () => this.cwd(),
        open: (path, line) => void this.open(path, line),
        openUrl: (url) => void this.openUrl(url),
        compose: (request, title) => this.host.ask({ prompt: request, ...(title === undefined || title === '' ? {} : { title }) }),
        showChat: (key) => this.host.showChat(key),
        confirm: (message, detail, action) => this.host.confirm(message, detail, action),
        command: (name) => this.host.command(name),
        log: (line) => this.host.log(`workbench: ${line}`),
        changed: () => this.host.changed(),
        roots,
        saved: (paths) => this.saved(paths),
      },
    );
  }

  /** Opens the workbench, or brings it to the front, at one of its parts or for something to do. */
  show(part?: WorkbenchPart, intent?: Intent): void {
    if (part !== undefined || intent !== undefined) {
      this.wanted = { ...(part === undefined ? {} : { part }), ...(intent === undefined ? {} : { intent }) };
    }
    if (this.panel !== undefined) {
      this.panel.reveal();
      if (this.ready && this.wanted !== undefined) {
        this.post({ type: 'show', ...this.wanted });
        this.wanted = undefined;
      }
      return;
    }
    const dist = vscode.Uri.joinPath(this.extensionUri, 'dist');
    const media = vscode.Uri.joinPath(this.extensionUri, 'media');
    const panel = vscode.window.createWebviewPanel('codevello.workbench', 'Codevello Workbench', vscode.ViewColumn.Active, {
      enableScripts: true,
      localResourceRoots: [dist],
      // A name that is half typed stays so while another tab is looked at.
      retainContextWhenHidden: true,
    });
    panel.iconPath = { light: vscode.Uri.joinPath(media, 'mark-light.svg'), dark: vscode.Uri.joinPath(media, 'mark-dark.svg') };
    panel.webview.html = this.html(panel.webview, dist);
    panel.webview.onDidReceiveMessage((raw: unknown) => {
      const message = fromWorkbench(raw);
      if (message === undefined) {
        this.host.log('ignored a message of the workbench page that is none');
        return;
      }
      if (message.type === 'ready') {
        this.ready = true;
        this.told = '';
        this.tellState();
        this.post({ type: 'visible', visible: panel.visible });
        const wanted = this.wanted ?? (this.part === undefined ? undefined : { part: this.part });
        this.wanted = undefined;
        if (wanted !== undefined) {
          this.post({ type: 'show', ...wanted });
        }
        if (!this.controller.wasStarted && !this.standIn) {
          // The workbench asks the program, so it is started for it.
          void this.controller.start();
        }
        return;
      }
      if (message.type === 'part') {
        this.part = message.part;
        return;
      }
      void this.desk.receive(message);
    });
    // Out of sight, the page asks for nothing: a run is not followed in a tab nobody looks at.
    panel.onDidChangeViewState(() => this.post({ type: 'visible', visible: panel.visible }));
    panel.onDidDispose(() => {
      // Nobody reads the answers any more: the program need not work on them.
      this.desk.dropAll();
      this.panel = undefined;
      this.ready = false;
      this.told = '';
    });
    this.panel = panel;
  }

  /** Tells the page that what it shows may be old. Several reasons at once are one. */
  stale(): void {
    if (this.panel?.visible !== true || !this.ready) {
      return;
    }
    clearTimeout(this.staleTimer);
    this.staleTimer = setTimeout(() => this.post({ type: 'stale' }), 400);
  }

  private post(message: ToWorkbench): void {
    if (this.panel !== undefined && this.ready) {
      void this.panel.webview.postMessage(message);
    }
  }

  private state(): WorkbenchState {
    const frame = this.controller.frame();
    const blocked = frame.blocked;
    const path = this.cwd();
    const running = this.standIn || this.controller.greeted;
    const why: Pick<WorkbenchState, 'why' | 'whyAction'> =
      path === undefined || blocked?.kind === 'noFolder'
        ? { why: 'The workbench shows the repository of a project folder. Open one to see it.', whyAction: 'openFolder' }
        : running
          ? {}
          : blocked?.kind === 'untrusted'
            ? { why: 'Codevello does not start in Restricted Mode. Trust the workspace to see its repository.', whyAction: 'manageTrust' }
            : blocked?.kind === 'failed'
              ? { why: `${blocked.title}. ${blocked.detail}`, whyAction: 'restart' }
              : { why: 'Codevello is starting\u2026' };
    // The chats that work on this repository: whoever changes it from here should know of them.
    const here = this.controller.project?.uri.toString();
    const chats = this.controller
      .list()
      .filter((chat) => chat.folder === here && (chat.state === 'waiting' || chat.state === 'running' || chat.commands > 0))
      .map((chat): WorkbenchChat => ({ key: chat.key, title: chat.title, state: chat.state === 'waiting' ? 'waiting' : 'running', doing: chat.doing, commands: chat.commands }));
    return { usable: running && path !== undefined, ...why, folder: frame.folder, ...(path === undefined ? {} : { path }), ...(chats.length === 0 ? {} : { chats }) };
  }

  private tellState(): void {
    const state = this.state();
    const said = JSON.stringify(state);
    if (said !== this.told) {
      this.told = said;
      this.post({ type: 'state', state });
    }
  }

  /**
   * Before the program writes files of the repository: what is open and unsaved in the
   * editor is saved first, if the user agrees. Otherwise the program would write over the
   * file on disk and the editor would hold another text, and one of the two would be lost.
   */
  private async saved(paths: readonly string[]): Promise<boolean> {
    const open = unsaved(paths);
    if (open.length === 0) {
      return true;
    }
    const names = open.map((document) => vscode.workspace.asRelativePath(document.uri)).join(', ');
    const sure = await this.host.confirm(open.length === 1 ? `Save ${names} first?` : `Save ${open.length} files first?`, `${names} ${open.length === 1 ? 'has' : 'have'} changes that are not saved yet. The change is made in the file on disk, so they are saved first. Nothing is lost.`, 'Save and Go On');
    if (!sure) {
      return false;
    }
    for (const document of open) {
      if (!(await document.save())) {
        return false;
      }
    }
    return true;
  }

  /** Opens a place the program named: a file at its line, or a folder in a window of its own. */
  private async open(path: string, line: number | undefined): Promise<void> {
    const uri = vscode.Uri.file(path);
    try {
      const found = await vscode.workspace.fs.stat(uri);
      if ((found.type & vscode.FileType.Directory) !== 0) {
        await vscode.commands.executeCommand('vscode.openFolder', uri, { forceNewWindow: true });
        return;
      }
      const at = line === undefined ? {} : { selection: new vscode.Range(line - 1, 0, line - 1, 0) };
      // Beside the workbench where there is room, so that both stay in sight.
      await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(uri), { ...at, preview: true, viewColumn: vscode.ViewColumn.Beside });
    } catch (error) {
      void vscode.window.showWarningMessage(unlinked(`Codevello: this could not be opened. ${error instanceof Error ? error.message : String(error)}`));
    }
  }

  private async openUrl(address: string): Promise<void> {
    let page: vscode.Uri;
    try {
      page = vscode.Uri.parse(address, true);
    } catch {
      return;
    }
    if (page.scheme === 'https' || page.scheme === 'http') {
      await vscode.env.openExternal(page);
    }
  }

  /** The page, under the same policy as the chat: this extension's script and style, nothing else. */
  private html(webview: vscode.Webview, dist: vscode.Uri): string {
    const nonce = randomBytes(16).toString('base64');
    const script = webview.asWebviewUri(vscode.Uri.joinPath(dist, 'workbench.js')).toString();
    const style = webview.asWebviewUri(vscode.Uri.joinPath(dist, 'workbench.css')).toString();
    const policy = ["default-src 'none'", `style-src ${webview.cspSource}`, `script-src 'nonce-${nonce}'`, "form-action 'none'", "base-uri 'none'"].join('; ');
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${policy}">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${style}">
<title>Codevello Workbench</title>
</head>
<body class="workbench-page">
</body>
<script nonce="${nonce}" src="${script}"></script>
</html>`;
  }
}
