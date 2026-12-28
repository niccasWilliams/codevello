// The sidebar view: a webview that runs one script of this extension and nothing else.

import { randomBytes } from 'node:crypto';
import * as vscode from 'vscode';
import { fromView, type ToView } from '../shared/messages';
import type { ChatController } from './controller';

export const VIEW_ID = 'codevello.chat';

export class ChatView implements vscode.WebviewViewProvider {
  private view: vscode.WebviewView | undefined;
  private loaded = false;

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly controller: ChatController,
    private readonly log: (line: string) => void,
  ) {}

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
      this.controller.receive(message).catch((error: unknown) => {
        this.log(`the view's request failed: ${error instanceof Error ? error.message : 'unknown error'}`);
      });
    });
    view.onDidDispose(() => {
      this.view = undefined;
      this.loaded = false;
      this.controller.detach();
    });
  }

  /** The page ran its script and reported in, which a broken bundle or policy prevents. */
  get isLoaded(): boolean {
    return this.loaded;
  }

  /** Brings the view to the front and puts the cursor into the prompt. */
  async focus(): Promise<void> {
    await vscode.commands.executeCommand(`${VIEW_ID}.focus`);
    void this.view?.webview.postMessage({ type: 'focus' } satisfies ToView);
  }

  /**
   * The page. Its policy allows this extension's script, by a nonce, and its style sheet;
   * no inline script, no remote content, no connections, no forms that submit anywhere.
   */
  private html(webview: vscode.Webview, dist: vscode.Uri): string {
    const nonce = randomBytes(16).toString('base64');
    const script = webview.asWebviewUri(vscode.Uri.joinPath(dist, 'webview.js')).toString();
    const style = webview.asWebviewUri(vscode.Uri.joinPath(dist, 'webview.css')).toString();
    const policy = [
      "default-src 'none'",
      `style-src ${webview.cspSource}`,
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
