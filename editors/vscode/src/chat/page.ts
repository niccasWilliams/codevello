// The page of a chat, in the side bar or in a tab: one script of this extension and
// nothing else. It shows one chat at a time, and what the user does in it reaches that chat
// and no other.

import { randomBytes } from 'node:crypto';
import * as vscode from 'vscode';
import { chatOf, fromView, type ToView } from '../shared/messages';
import type { Frame } from '../shared/model';
import type { Chats } from './chats';
import type { ChatController } from './controller';

/** What a page shows while no chat is in it: where the chats are, and how to get one here. */
function elsewhere(chats: number): Frame {
  return {
    blocked: { kind: 'elsewhere', chats },
    agent: 'Codevello',
    folder: '',
    folders: vscode.workspace.workspaceFolders?.length ?? 0,
    running: false,
    context: {},
    autoContext: 'never',
    canSetUp: false,
    canSearchFiles: false,
    canRefreshModels: false,
    canShowContext: false,
    canCompact: false,
    canOpenChats: false,
    recent: [],
    demo: false,
  };
}

export class ChatPage {
  private chat: ChatController | undefined;
  private loaded = false;
  /** What the page has to get once it runs: a page that is hidden or loading hears nothing. */
  private waiting: ToView[] = [];
  /** What waits is kept until `deliver`, also if the page comes up meanwhile. */
  private held = false;
  private readonly listener: vscode.Disposable;

  constructor(
    private readonly webview: vscode.Webview,
    extensionUri: vscode.Uri,
    private readonly chats: Chats,
    private readonly log: (line: string) => void,
    /** The page reported in: what it shows besides the chat is told again. */
    private readonly ready: () => void = () => undefined,
  ) {
    const dist = vscode.Uri.joinPath(extensionUri, 'dist');
    webview.options = { enableScripts: true, localResourceRoots: [dist] };
    webview.html = html(webview, dist);
    this.listener = webview.onDidReceiveMessage((raw: unknown) => this.receive(raw));
  }

  dispose(): void {
    this.listener.dispose();
    this.chat?.detach(this.post);
    this.chat = undefined;
  }

  /** Says whether there is a page to hear it. */
  private readonly post = (message: ToView): boolean => {
    void this.webview.postMessage(message);
    return this.loaded;
  };

  /** The chat this page shows from here on, or none. The one before is no longer shown here. */
  show(chat: ChatController | undefined): void {
    if (chat === this.chat) {
      return;
    }
    this.chat?.detach(this.post);
    this.chat = chat;
    chat?.attach(this.post);
    if (this.loaded) {
      this.tell();
    }
  }

  get shown(): ChatController | undefined {
    return this.chat;
  }

  /** Has the page draw its chat from the beginning, as a page does that comes anew. */
  private tell(): void {
    if (this.chat === undefined) {
      return void this.post({ type: 'reset', frame: elsewhere(this.chats.count), items: [], now: Date.now() });
    }
    void this.chat.receive({ type: 'ready' });
  }

  private receive(raw: unknown): void {
    const message = fromView(raw);
    if (message === undefined) {
      // Never echoed: what a page sends unasked is not worth a line of its content.
      this.log('ignored a message of the view that has no known shape');
      return;
    }
    const about = chatOf(raw);
    if (message.type === 'ready') {
      // Only this says that there is a page: the last words of one that is gone come later than its end.
      this.loaded = true;
      this.ready();
      this.tell();
      return this.held ? undefined : this.deliver();
    }
    if (message.type === 'arrived') {
      return this.chats.arrived(message.ask, message.focused);
    }
    if (message.type === 'draft') {
      // What was written belongs to the chat it was written in, also when the page shows another by now.
      const chat = about === undefined ? undefined : this.chats.byKey(about);
      const before = chat?.draft;
      void chat?.receive(message);
      if (chat !== undefined && chat !== this.chat && chat.draft !== before) {
        // It moved to another page meanwhile, which was drawn without these words.
        void chat.receive({ type: 'ready' });
      }
      return;
    }
    const chat = this.chat;
    if (message.type === 'send' && about !== undefined && about !== chat?.key) {
      // The page has emptied its prompt already: what was to be sent waits there again.
      this.log('a message was meant for a chat that is no longer shown here, and is back in its prompt');
      return this.chats.byKey(about)?.toPrompt(message.text);
    }
    if (chat === undefined) {
      // A page without a chat offers two things: a new chat, and the list of those that are open.
      if (message.type === 'newChat') {
        void this.chats.newChat();
      } else if (message.type === 'command' && message.name === 'openChats') {
        void this.chats.pick();
      }
      return;
    }
    if (about !== chat.key) {
      // Sent for the chat this page showed a moment ago: an answer must never reach another one.
      this.log('ignored a message of the view that was meant for another chat');
      return;
    }
    this.chats.touched(chat);
    chat
      .receive(message)
      .catch((error: unknown) => {
        this.log(`the view's request failed: ${error instanceof Error ? error.message : 'unknown error'}`);
      });
  }

  /** The page went out of sight and with it everything it had drawn; the next one reports in again. */
  hidden(): void {
    this.loaded = false;
  }

  /** The page ran its script and reported in, which a broken bundle or policy prevents. */
  get isLoaded(): boolean {
    return this.loaded;
  }

  /** Hands the page what waits for it, if it is there to take it. */
  deliver(): void {
    this.held = false;
    if (this.loaded) {
      for (const message of this.waiting.splice(0)) {
        this.post(this.chats.stillWanted(message));
      }
    }
  }

  /** Sends what is not about a chat, if there is a page to take it. */
  tellNow(message: ToView): void {
    if (this.loaded) {
      this.post(message);
    }
  }

  /** Keeps a message for `deliver`: one that puts the cursor somewhere is of use only once the page is in front. */
  hold(message: ToView): void {
    this.held = true;
    this.waiting.push(message);
  }
}

/**
 * The page. Its policy allows this extension's script, by a nonce, and its style sheet;
 * no inline script, no remote content, no connections, no forms that submit anywhere.
 * An image is shown from the memory of the page alone (`blob:`): one the user attached,
 * after the page itself found it to be a bitmap. No address, no `data:`, and so no SVG.
 */
function html(webview: vscode.Webview, dist: vscode.Uri): string {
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
