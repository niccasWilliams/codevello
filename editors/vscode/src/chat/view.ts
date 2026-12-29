// The sidebar view: a webview that runs one script of this extension and nothing else.

import { randomBytes } from 'node:crypto';
import * as vscode from 'vscode';
import { fromView, type ToView } from '../shared/messages';
import { unlinked } from '../shared/untrusted';
import type { Strip } from '../shared/workbenchMessages';
import type { ChatController } from './controller';

export const VIEW_ID = 'codevello.chat';

export class ChatView implements vscode.WebviewViewProvider {
  private view: vscode.WebviewView | undefined;
  private loaded = false;
  /** What the page has to get once it runs: a page that is hidden or loading hears nothing. */
  private waiting: ToView[] = [];
  /** What the strip above the chat shows. A page that comes anew is told again. */
  private strip: Strip | null = null;
  private readonly seen = new vscode.EventEmitter<boolean>();
  /** Fires when the view comes into sight or goes out of it. */
  readonly onDidChangeVisibility = this.seen.event;
  private readonly watch: vscode.Disposable;
  /** Shown in the status bar while the chat waits for the user, wherever the view is. */
  private readonly status = vscode.window.createStatusBarItem('codevello.waiting', vscode.StatusBarAlignment.Left);
  private marked = 0;

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly controller: ChatController,
    private readonly log: (line: string) => void,
  ) {
    this.watch = controller.onDidChange(() => this.mark());
    this.status.name = 'Codevello: waiting for you';
    this.status.command = 'codevello.focus';
    this.status.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground');
  }

  dispose(): void {
    this.watch.dispose();
    this.status.dispose();
    this.seen.dispose();
  }

  /**
   * An answer that waits for an approval or a question goes no further, so that is shown
   * outside the view too: a number at the icon in the activity bar, an entry in the status
   * bar, and a notification if the view is not in sight when the wait begins.
   */
  private mark(): void {
    const count = this.controller.waiting;
    const said = count === 1 ? 'Codevello waits for your answer' : `Codevello waits for ${count} answers`;
    if (this.view !== undefined && (this.view.badge?.value ?? 0) !== count) {
      this.view.badge = count === 0 ? undefined : { value: count, tooltip: said };
    }
    if (count === this.marked) {
      return;
    }
    const more = count > this.marked;
    this.marked = count;
    if (count === 0) {
      this.status.hide();
      return;
    }
    this.status.text = `$(bell-dot) ${said}`;
    this.status.tooltip = 'Show the chat';
    this.status.show();
    if (more && this.view?.visible !== true) {
      const about = this.controller.waitingFor;
      void vscode.window.showInformationMessage(about === '' ? `${said}.` : unlinked(`${said}: ${about}`), 'Show').then((chosen) => {
        if (chosen !== undefined) {
          void this.focus();
        }
      });
    }
  }

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    const dist = vscode.Uri.joinPath(this.extensionUri, 'dist');
    view.webview.options = { enableScripts: true, localResourceRoots: [dist] };
    view.webview.html = this.html(view.webview, dist);
    this.controller.attach((message: ToView) => void view.webview.postMessage(message));
    view.webview.onDidReceiveMessage((raw: unknown) => {
      const message = fromView(raw);
      if (message === undefined) {
        // Never echoed: what a page sends unasked is not worth a line of its content.
        this.log('ignored a message of the view that has no known shape');
        return;
      }
      this.loaded = true;
      if (message.type === 'ready') {
        void view.webview.postMessage({ type: 'strip', strip: this.strip } satisfies ToView);
      }
      this.controller
        .receive(message)
        .catch((error: unknown) => {
          this.log(`the view's request failed: ${error instanceof Error ? error.message : 'unknown error'}`);
        })
        .finally(() => this.deliver());
    });
    // A hidden view keeps no page; the next one reports in again.
    view.onDidChangeVisibility(() => {
      this.loaded = this.loaded && view.visible;
      this.seen.fire(view.visible);
    });
    view.onDidDispose(() => {
      this.view = undefined;
      this.loaded = false;
      this.controller.detach();
    });
    this.mark();
  }

  private deliver(): void {
    if (this.loaded && this.view !== undefined) {
      for (const message of this.waiting.splice(0)) {
        void this.view.webview.postMessage(message);
      }
    }
  }

  /** Whether the view is in sight. */
  get visible(): boolean {
    return this.view?.visible === true;
  }

  /** Shows the repository in a few facts above the chat, or takes that away with `null`. */
  setStrip(strip: Strip | null): void {
    this.strip = strip;
    if (this.loaded && this.view !== undefined) {
      void this.view.webview.postMessage({ type: 'strip', strip } satisfies ToView);
    }
  }

  /** Sends a message that must not be lost: now, or as soon as there is a page to take it. */
  put(message: ToView): void {
    this.waiting.push(message);
    this.deliver();
  }

  private async show(message: ToView): Promise<void> {
    this.waiting.push(message);
    await vscode.commands.executeCommand(`${VIEW_ID}.focus`);
    this.deliver();
  }

  /** The page ran its script and reported in, which a broken bundle or policy prevents. */
  get isLoaded(): boolean {
    return this.loaded;
  }

  /** Brings the view to the front and puts the cursor into the prompt. */
  focus(): Promise<void> {
    return this.show({ type: 'focus' });
  }

  /**
   * Brings the view to the front and puts a request or mentions of files into the prompt.
   * Nothing is sent, and what the user has written there stays.
   */
  compose(draft: { readonly request?: string; readonly mentions?: readonly string[] }): Promise<void> {
    return this.show({ type: 'compose', ...draft });
  }

  /**
   * The page. Its policy allows this extension's script, by a nonce, and its style sheet;
   * no inline script, no remote content, no connections, no forms that submit anywhere.
   * An image is shown from the memory of the page alone (`blob:`): one the user attached,
   * after the page itself found it to be a bitmap. No address, no `data:`, and so no SVG.
   */
  private html(webview: vscode.Webview, dist: vscode.Uri): string {
    const nonce = randomBytes(16).toString('base64');
    const script = webview.asWebviewUri(vscode.Uri.joinPath(dist, 'webview.js')).toString();
    const style = webview.asWebviewUri(vscode.Uri.joinPath(dist, 'webview.css')).toString();
    const policy = [
      "default-src 'none'",
      `style-src ${webview.cspSource}`,
      'img-src blob:',
      `script-src 'nonce-${nonce}'`,
      "form-action 'none'",
      "base-uri 'none'",
    ].join('; ');
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${policy}">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${style}">
<title>Codevello</title>
</head>
<body>
<div id="app"></div>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
  }
}
