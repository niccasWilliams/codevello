// As much of the editor as the chats of a window need, for tests without one: what they ask
// of it is answered from a few fields a test can set, and written down where a test looks.
// Importing this file puts it in the place of `vscode`, so it comes before what uses that.

import Module from 'node:module';
import { basename, isAbsolute } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

type Listener<T> = (value: T) => void;

class EventEmitter<T> {
  private readonly listeners = new Set<Listener<T>>();
  readonly event = (listener: Listener<T>): { dispose(): void } => {
    this.listeners.add(listener);
    return { dispose: () => this.listeners.delete(listener) };
  };

  fire(value: T): void {
    for (const listener of [...this.listeners]) {
      listener(value);
    }
  }

  dispose(): void {
    this.listeners.clear();
  }
}

class Uri {
  private constructor(private readonly address: URL) {}

  static file(path: string): Uri {
    return new Uri(pathToFileURL(isAbsolute(path) ? path : `/${path}`));
  }

  static parse(address: string): Uri {
    return new Uri(new URL(address));
  }

  static joinPath(base: Uri, ...parts: string[]): Uri {
    return new Uri(new URL([base.address.href, ...parts].join('/')));
  }

  get scheme(): string {
    return this.address.protocol.slice(0, -1);
  }

  get fsPath(): string {
    return fileURLToPath(this.address);
  }

  toString(): string {
    return this.address.href;
  }
}

export interface Folder {
  readonly uri: Uri;
  readonly name: string;
  readonly index: number;
}

/** A tab of the editor with a page in it, as far as the extension sees one. */
export class Panel {
  readonly gone = new EventEmitter<void>();
  readonly moved = new EventEmitter<void>();
  readonly said = new EventEmitter<unknown>();
  readonly posted: unknown[] = [];
  visible = true;
  active = true;
  disposed = false;
  iconPath: unknown;
  readonly webview = {
    options: {},
    html: '',
    cspSource: 'page:',
    asWebviewUri: (uri: Uri) => uri,
    onDidReceiveMessage: this.said.event,
    postMessage: (message: unknown) => Promise.resolve(this.posted.push(message) > 0),
  };
  readonly onDidDispose = this.gone.event;
  readonly onDidChangeViewState = this.moved.event;

  constructor(
    readonly viewType: string,
    public title: string,
  ) {}

  reveal(): void {
    this.active = true;
  }

  dispose(): void {
    if (!this.disposed) {
      this.disposed = true;
      this.gone.fire();
    }
  }
}

/** What a test sets, and what it looks at afterwards. */
export const editor = {
  folders: [] as Folder[],
  settings: {} as Record<string, unknown>,
  trusted: true,
  panels: [] as Panel[],
  commands: [] as unknown[][],
};

export function folder(path: string, index = 0): Folder {
  return { uri: Uri.file(path), name: basename(path), index };
}

/** A colour or a sign of the theme, by its name. */
class Themed {
  constructor(
    readonly id: string,
    readonly color?: Themed,
  ) {}
}

const vscode = {
  EventEmitter,
  Uri,
  ThemeColor: Themed,
  ThemeIcon: Themed,
  Disposable: { from: (...all: { dispose(): void }[]) => ({ dispose: () => all.forEach((one) => one.dispose()) }) },
  CodeActionKind: { QuickFix: 'quickfix' },
  ViewColumn: { Active: -1 },
  FileType: { File: 1, Directory: 2 },
  DiagnosticSeverity: { Error: 0, Warning: 1, Information: 2, Hint: 3 },
  workspace: {
    get isTrusted() {
      return editor.trusted;
    },
    get workspaceFolders() {
      return editor.folders.length === 0 ? undefined : editor.folders;
    },
    textDocuments: [],
    getWorkspaceFolder: (uri: Uri) => editor.folders.find((one) => uri.toString().startsWith(one.uri.toString())),
    getConfiguration: (section: string) => ({ get: (name: string, otherwise?: unknown) => editor.settings[`${section}.${name}`] ?? otherwise }),
    asRelativePath: (uri: Uri) => uri.fsPath,
    fs: { stat: () => Promise.reject(new Error('no such file')) },
  },
  window: {
    activeTextEditor: undefined,
    createTreeView: () => ({
      visible: true,
      selection: [],
      onDidChangeVisibility: new EventEmitter<void>().event,
      reveal: () => Promise.resolve(),
      dispose: () => undefined,
    }),
    createWebviewPanel: (viewType: string, title: string) => {
      const panel = new Panel(viewType, title);
      editor.panels.push(panel);
      return panel;
    },
  },
  languages: { getDiagnostics: () => [] },
  commands: {
    executeCommand: (...asked: unknown[]) => {
      editor.commands.push(asked);
      return Promise.resolve(undefined);
    },
  },
};

type Load = (request: string, ...rest: unknown[]) => unknown;
const loader = Module as unknown as { _load: Load };
const load = loader._load;
loader._load = (request, ...rest) => (request === 'vscode' ? vscode : load(request, ...rest));
