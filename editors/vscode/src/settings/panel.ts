// The settings: a page in an editor tab that shows and changes what the codevello program
// keeps. The page only asks; the program does the work, and whatever needs a yes from the
// user is asked by the editor itself, where no page can press the button.

import { randomBytes } from 'node:crypto';
import * as vscode from 'vscode';
import { RpcError } from '../agent/rpc';
import type { ChatController } from '../chat/controller';
import type { SettingsSection } from '../shared/model';
import { isRecord, list, record, text } from '../shared/read';
import { type CallError, fromSettings, type FromSettings, type SettingsFile, type SettingsMethod, type SettingsState, type ToSettings } from '../shared/settingsMessages';
import { visible } from '../shared/untrusted';
import { type Launch, launchOf, launchQuestion, withoutConfirmed } from './launch';

export interface SettingsHost {
  readonly version: string;
  confirm(message: string, detail: string, action: string): Promise<boolean>;
  command(name: 'showLog' | 'restart' | 'editorSettings' | 'openFolder' | 'manageTrust'): void;
  log(line: string): void;
}

/** What is asked before something is given up for good. */
const SURE: Partial<Record<SettingsMethod, (name: string) => [string, string, string]>> = {
  'connections/delete': (name) => [`Delete the connection "${name}"?`, 'Its key is removed from the credential store of this system. Chats that use it go on with the connection that is then in use.', 'Delete'],
  'mcp/delete': (name) => [`Delete the MCP server "${name}"?`, 'Its credentials and its sign-in are removed with it.', 'Delete'],
  'mcp/logout': (name) => [`Sign out of the MCP server "${name}"?`, 'The tokens stored on this machine are removed. They are not revoked at the provider.', 'Sign Out'],
};

function failure(error: unknown): CallError {
  if (error instanceof RpcError) {
    const data = isRecord(error.data) ? error.data : undefined;
    const reason = text(data?.['reason']);
    return { message: error.message.replace(/^Invalid params: /, ''), ...(reason === undefined ? {} : { reason }), ...(data === undefined ? {} : { data }) };
  }
  return { message: error instanceof Error ? error.message : String(error) };
}

export class SettingsPanel implements vscode.Disposable {
  private panel: vscode.WebviewPanel | undefined;
  private ready = false;
  private wanted: SettingsSection | undefined;
  private told = '';
  private readonly watch: vscode.Disposable[];

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly controller: ChatController,
    private readonly host: SettingsHost,
  ) {
    this.watch = [
      controller.onDidChange(() => this.tellState()),
      controller.onDidTell((said) => this.post({ type: 'told', method: said.method, params: said.params })),
    ];
  }

  dispose(): void {
    for (const entry of this.watch) {
      entry.dispose();
    }
    this.panel?.dispose();
  }

  /** For tests: whether the tab is open. */
  get isOpen(): boolean {
    return this.panel !== undefined;
  }

  /** Opens the settings, or brings them to the front, at one of their parts. */
  show(section?: SettingsSection): void {
    this.wanted = section ?? this.wanted;
    if (this.panel !== undefined) {
      this.panel.reveal();
      if (section !== undefined && this.ready) {
        this.post({ type: 'show', section });
      }
      return;
    }
    const dist = vscode.Uri.joinPath(this.extensionUri, 'dist');
    const media = vscode.Uri.joinPath(this.extensionUri, 'media');
    const panel = vscode.window.createWebviewPanel('codevello.settings', 'Codevello Settings', vscode.ViewColumn.Active, {
      enableScripts: true,
      localResourceRoots: [dist],
      // A form that is half filled in stays so while another tab is looked at.
      retainContextWhenHidden: true,
    });
    panel.iconPath = { light: vscode.Uri.joinPath(media, 'mark-light.svg'), dark: vscode.Uri.joinPath(media, 'mark-dark.svg') };
    panel.webview.html = this.html(panel.webview, dist);
    panel.webview.onDidReceiveMessage((raw: unknown) => {
      const message = fromSettings(raw);
      if (message === undefined) {
        this.host.log('ignored a message of the settings page that is none');
        return;
      }
      void this.receive(message);
    });
    panel.onDidDispose(() => {
      this.panel = undefined;
      this.ready = false;
      this.told = '';
    });
    this.panel = panel;
  }

  private post(message: ToSettings): void {
    if (this.panel !== undefined && this.ready) {
      void this.panel.webview.postMessage(message);
    }
  }

  private state(): SettingsState {
    const frame = this.controller.frame();
    const about = this.controller.about;
    const blocked = frame.blocked;
    const why: Pick<SettingsState, 'why' | 'whyAction'> =
      blocked === undefined
        ? {}
        : blocked.kind === 'untrusted'
          ? { why: 'Codevello does not start in Restricted Mode. Trust the workspace to see and change its settings.', whyAction: 'manageTrust' }
          : blocked.kind === 'noFolder'
            ? { why: 'Codevello works inside a project folder. Open one to see and change its settings.', whyAction: 'openFolder' }
            : blocked.kind === 'failed'
              ? { why: `${blocked.title}. ${blocked.detail}`, whyAction: 'restart' }
              : { why: 'Codevello is starting\u2026' };
    return {
      usable: this.controller.live,
      ...why,
      folder: frame.folder,
      extensionVersion: this.host.version,
      ...(about === undefined ? {} : { program: about }),
      remote: vscode.env.remoteName !== undefined,
    };
  }

  private tellState(): void {
    const state = this.state();
    const said = JSON.stringify(state);
    if (said !== this.told) {
      this.told = said;
      this.post({ type: 'state', state });
    }
  }

  private async receive(message: FromSettings): Promise<void> {
    switch (message.type) {
      case 'ready':
        this.ready = true;
        this.told = '';
        this.tellState();
        if (this.wanted !== undefined) {
          this.post({ type: 'show', section: this.wanted });
        }
        if (!this.controller.wasStarted) {
          // The settings are those of the program, so it is started for them.
          void this.controller.start();
        }
        return;
      case 'call':
        try {
          this.post({ type: 'result', id: message.id, result: await this.call(message.method, withoutConfirmed(message.params)) });
        } catch (error) {
          this.post({ type: 'result', id: message.id, error: failure(error) });
        }
        return;
      case 'browse': {
        const folder = message.what === 'folder';
        const chosen = await vscode.window.showOpenDialog({ canSelectFiles: !folder, canSelectFolders: folder, canSelectMany: false, openLabel: 'Choose' });
        this.post({ type: 'result', id: message.id, result: { path: chosen?.[0]?.fsPath ?? null } });
        return;
      }
      case 'openFile':
        return this.openFile(message.file, message.line);
      case 'command':
        return this.host.command(message.name);
    }
  }

  /**
   * Calls the program for the page. A yes the program needs is asked for here: before a
   * local program is started, and before something is deleted for good.
   */
  private async call(method: SettingsMethod, params: Record<string, unknown>): Promise<unknown> {
    const sure = SURE[method];
    if (sure !== undefined) {
      const [message, detail, action] = sure(visible(text(params['name']) ?? ''));
      if (!(await this.host.confirm(message, detail, action))) {
        return { declined: true };
      }
    }
    switch (method) {
      case 'mcp/save':
      case 'mcp/test': {
        const answer = await this.controller.call(method, params);
        const launch = launchOf(text(record(params['server'])['name']) ?? '', record(answer)['confirm']);
        if (launch === undefined) {
          return answer;
        }
        if (!(await this.agreed([launch]))) {
          return { declined: true };
        }
        return this.controller.call(method, { ...params, confirmed: launch.launch });
      }
      case 'mcp/save_import': {
        // What each server would start is read from the program again, not from the page.
        const preview = record(await this.controller.call('mcp/preview_import', { text: params['text'] }, false));
        const previewed = new Map(list(preview['servers']).map((server) => [text(record(server)['name']) ?? '', record(server)['confirm']]));
        const servers = list(params['servers']).filter(isRecord);
        const launches = servers
          .map((server) => launchOf(text(server['as']) ?? text(server['name']) ?? '', previewed.get(text(server['name']) ?? '')))
          .filter((launch): launch is Launch => launch !== undefined);
        if (launches.length > 0 && !(await this.agreed(launches))) {
          return { declined: true };
        }
        const confirmed = servers.map((server) => {
          const launch = launchOf('', previewed.get(text(server['name']) ?? ''));
          return launch === undefined ? server : { ...server, confirmed: launch.launch };
        });
        return this.controller.call(method, { ...params, servers: confirmed });
      }
      case 'mcp/login':
        return this.signIn(params);
      case 'connections/rename':
      case 'connections/delete':
      case 'connections/activate':
      case 'mcp/delete':
      case 'mcp/cancel_login':
      case 'mcp/logout':
      case 'mcp/preview_import':
        return this.controller.call(method, params, method === 'connections/activate');
      default:
        return this.controller.call(method, params);
    }
  }

  private agreed(launches: readonly Launch[]): Promise<boolean> {
    const { message, detail, action } = launchQuestion(launches);
    return this.host.confirm(message, detail, action);
  }

  /**
   * Starts a sign-in and opens the provider's page in the browser. The browser comes back
   * to a port of the machine the program runs on, so where the window is elsewhere that
   * port is forwarded first. Only an address of the web is ever opened.
   */
  private async signIn(params: Record<string, unknown>): Promise<unknown> {
    const answer = record(await this.controller.call('mcp/login', params, false));
    const address = text(answer['authorizationUrl']) ?? '';
    const port = answer['callbackPort'];
    let page: vscode.Uri;
    try {
      page = vscode.Uri.parse(address, true);
    } catch {
      throw new Error('The server named no page to sign in at.');
    }
    if (page.scheme !== 'https' && page.scheme !== 'http') {
      throw new Error('The server named a page to sign in at that is no web address. It was not opened.');
    }
    let forwarded = false;
    if (typeof port === 'number' && Number.isInteger(port) && port > 0 && port < 65536) {
      const local = vscode.Uri.parse(`http://127.0.0.1:${port}`);
      const reached = await vscode.env.asExternalUri(local);
      // Elsewhere the browser cannot come back to the address the provider was given.
      forwarded = reached.authority !== local.authority;
    }
    const opened = await vscode.env.openExternal(page);
    return { opened, forwarded, expiresInSeconds: answer['expiresInSeconds'] };
  }

  /** Opens a file of the program in the editor. Where it is, the program says, not the page. */
  private async openFile(file: SettingsFile, line: number | undefined): Promise<void> {
    try {
      const listed = list(record(await this.controller.call('settings/get', {}))['files']).map(record);
      const entry = listed.find((candidate) => candidate['id'] === file);
      let path = text(entry?.['path']);
      if (entry !== undefined && entry['exists'] === false && entry['canPrepare'] === true) {
        path = text(record(await this.controller.call('settings/prepare_file', { id: file }, false))['path']) ?? path;
      }
      if (path === undefined) {
        throw new Error('There is no such file for this chat.');
      }
      const at = line === undefined ? {} : { selection: new vscode.Range(line - 1, 0, line - 1, 0) };
      // A file the program does not make itself, as the rules of a project, is begun in the
      // editor: it is on disk once it is saved there, and not before.
      const begun = entry?.['exists'] === false && entry['canPrepare'] !== true;
      const uri = begun ? vscode.Uri.file(path).with({ scheme: 'untitled' }) : vscode.Uri.file(path);
      await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(uri), { ...at, preview: false });
    } catch (error) {
      void vscode.window.showWarningMessage(`Codevello: the file could not be opened. ${failure(error).message}`);
    }
  }

  /** The page, under the same policy as the chat: this extension's script and style, nothing else. */
  private html(webview: vscode.Webview, dist: vscode.Uri): string {
    const nonce = randomBytes(16).toString('base64');
    const script = webview.asWebviewUri(vscode.Uri.joinPath(dist, 'settings.js')).toString();
    const style = webview.asWebviewUri(vscode.Uri.joinPath(dist, 'settings.css')).toString();
    const policy = ["default-src 'none'", `style-src ${webview.cspSource}`, `script-src 'nonce-${nonce}'`, "form-action 'none'", "base-uri 'none'"].join('; ');
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${policy}">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${style}">
<title>Codevello Settings</title>
</head>
<body>
<div id="app"></div>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
  }
}
