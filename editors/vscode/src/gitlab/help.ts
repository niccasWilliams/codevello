// Help with GitLab pipeline files in the editor: suggestions, explanations, links to
// definitions and hints. All of it comes from the program; this passes it on.
//
// The program starts with the first file that looks like a pipeline, never in a workspace that
// is not trusted, and not at all with `codevello.gitlab.enabled` off.

import * as vscode from 'vscode';
import { ensureExecutable } from '../agent/process';
import { program } from '../agent/program';
import { isRecord } from '../shared/read';
import { isCandidate } from './candidate';
import { Elsewhere } from './elsewhere';
import { Server } from './server';

/** The program names a file that is only in Git by this. */
const SOURCE_SCHEME = 'codevello-gitlab';
const ADD_ROOT = 'codevello.gitlab.addRoot';
const DISABLE_CHECK = 'codevello.gitlab.disableCheck';
const SIGN_IN = 'codevello.gitlabSignIn';
const YAML = 'redhat.vscode-yaml';
/** The files the YAML extension has a schema for. */
const KNOWN_NAME = /\.gitlab-ci\.ya?ml$/;
/** By any language: other extensions give these files one of their own. */
const FILES: vscode.DocumentSelector = { scheme: 'file', pattern: '**/*.{yml,yaml}' };
/** How often a program that ended by itself is started again in one window. */
const MAX_RESTARTS = 3;

const settings = (): vscode.WorkspaceConfiguration => vscode.workspace.getConfiguration('codevello.gitlab');

/** `auto` leaves to another extension what it does, in the files it does it in. */
function shared(name: 'keywords' | 'predefinedVariables', other: string): [on: boolean, elsewhere: boolean] {
  const chosen = settings().get<string>(name, 'auto');
  return [chosen !== 'off', chosen === 'auto' && vscode.extensions.getExtension(other) !== undefined];
}

function settingsForProgram(isExplained: boolean): Record<string, unknown> {
  const own = settings();
  const [keywords, isInstalled] = shared('keywords', YAML);
  const [predefinedVariables, predefinedElsewhere] = shared('predefinedVariables', 'gitlab.gitlab-workflow');
  return {
    roots: own.get('roots', []),
    projects: own.get('projects', {}),
    variables: own.get('variables', {}),
    registries: own.get('registries', []),
    disabledChecks: own.get('disabledChecks', []),
    askServer: own.get('askServer', true),
    keywords,
    keywordsElsewhere: isInstalled && isExplained,
    predefinedVariables,
    predefinedElsewhere,
  };
}

const folders = (list: readonly vscode.WorkspaceFolder[]): unknown[] =>
  list.filter((folder) => folder.uri.scheme === 'file').map((folder) => ({ uri: folder.uri.toString(), name: folder.name }));

const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const entries = (value: unknown): Record<string, unknown>[] => (Array.isArray(value) ? value.filter(isRecord) : []);

function position(value: unknown): vscode.Position {
  const { line, character } = isRecord(value) ? value : {};
  return new vscode.Position(typeof line === 'number' ? line : 0, typeof character === 'number' ? character : 0);
}

function range(value: unknown): vscode.Range {
  const { start, end } = isRecord(value) ? value : {};
  return new vscode.Range(position(start), position(end));
}

/** Text of repositories is in it, so it may show no picture and run no command. */
const markdown = (value: unknown): vscode.MarkdownString => new vscode.MarkdownString(text(isRecord(value) ? value['value'] : undefined));

/** The kinds the program sends, by their numbers in the protocol. */
const KINDS: Readonly<Record<number, vscode.CompletionItemKind>> = {
  3: vscode.CompletionItemKind.Function,
  5: vscode.CompletionItemKind.Field,
  6: vscode.CompletionItemKind.Variable,
  7: vscode.CompletionItemKind.Class,
  9: vscode.CompletionItemKind.Module,
  12: vscode.CompletionItemKind.Value,
  14: vscode.CompletionItemKind.Keyword,
  17: vscode.CompletionItemKind.File,
  18: vscode.CompletionItemKind.Reference,
  19: vscode.CompletionItemKind.Folder,
  20: vscode.CompletionItemKind.EnumMember,
};

function item(from: Record<string, unknown>): vscode.CompletionItem {
  const made = new vscode.CompletionItem({ label: text(from['label']), description: text(from['detail']) }, KINDS[Number(from['kind'])] ?? vscode.CompletionItemKind.Text);
  const edit = isRecord(from['textEdit']) ? from['textEdit'] : {};
  made.insertText = text(edit['newText']);
  made.range = range(edit['range']);
  made.sortText = text(from['sortText']);
  if (from['filterText'] !== undefined) {
    made.filterText = text(from['filterText']);
  }
  if (from['documentation'] !== undefined) {
    made.documentation = markdown(from['documentation']);
  }
  if (isRecord(from['command'])) {
    made.command = { title: 'Suggest', command: 'editor.action.triggerSuggest' };
  }
  return made;
}

const SEVERITY: Readonly<Record<number, vscode.DiagnosticSeverity>> = {
  1: vscode.DiagnosticSeverity.Error,
  2: vscode.DiagnosticSeverity.Warning,
  3: vscode.DiagnosticSeverity.Information,
};

function diagnostic(from: Record<string, unknown>): vscode.Diagnostic {
  const made = new vscode.Diagnostic(range(from['range']), text(from['message']), SEVERITY[Number(from['severity'])] ?? vscode.DiagnosticSeverity.Information);
  made.source = 'Codevello GitLab';
  made.code = text(from['code']);
  return made;
}

export class GitlabHelp implements vscode.Disposable {
  private server: Server | undefined;
  private restarts = 0;
  /** Files the program has open. */
  private readonly open = new Set<string>();
  private readonly elsewhere = new Elsewhere();
  /** The place another extension is asked about, where this one has to keep still. */
  private silent: string | undefined;
  private readonly found = vscode.languages.createDiagnosticCollection('codevello-gitlab');
  private readonly parts: { dispose(): unknown }[];

  constructor(
    private readonly extensionDir: string,
    private readonly log: (line: string) => void,
  ) {
    this.parts = [
      this.found,
      vscode.workspace.onDidOpenTextDocument((document) => this.look(document)),
      vscode.workspace.onDidChangeTextDocument(({ document }) => this.look(document, true)),
      vscode.workspace.onDidSaveTextDocument((document) => this.tell('textDocument/didSave', document)),
      vscode.workspace.onDidCloseTextDocument((document) => {
        this.tell('textDocument/didClose', document);
        this.open.delete(document.uri.toString());
        this.found.delete(document.uri);
      }),
      vscode.workspace.onDidGrantWorkspaceTrust(() => this.lookAtAll()),
      vscode.workspace.onDidChangeWorkspaceFolders(({ added, removed }) =>
        this.server?.notify('workspace/didChangeWorkspaceFolders', { event: { added: folders(added), removed: folders(removed) } }),
      ),
      vscode.extensions.onDidChange(() => {
        this.elsewhere.forget();
        this.sendSettings();
      }),
      vscode.workspace.onDidChangeConfiguration((change) => {
        if (change.affectsConfiguration('codevello.gitlab.enabled') || change.affectsConfiguration('codevello.executablePath')) {
          this.restarts = 0;
          this.stop();
          this.lookAtAll();
        } else if (change.affectsConfiguration('codevello.gitlab')) {
          this.sendSettings();
        }
      }),
      vscode.languages.registerCompletionItemProvider(FILES, { provideCompletionItems: (document, at, _, context) => this.complete(document, at, context) }, '$', '.', ':', ' ', '[', '/', '"', "'", '@', '\n'),
      vscode.languages.registerHoverProvider(FILES, { provideHover: (document, at) => this.hover(document, at) }),
      vscode.languages.registerDefinitionProvider(FILES, { provideDefinition: (document, at) => this.definition(document, at) }),
      vscode.languages.registerCodeActionsProvider(FILES, { provideCodeActions: (_, __, { diagnostics }) => this.actions(diagnostics) }, { providedCodeActionKinds: [vscode.CodeActionKind.QuickFix] }),
      vscode.workspace.registerTextDocumentContentProvider(SOURCE_SCHEME, { provideTextDocumentContent: (uri) => this.source(uri) }),
      vscode.commands.registerCommand(ADD_ROOT, () => this.addRoot()),
      vscode.commands.registerCommand(DISABLE_CHECK, (code?: unknown) => this.disable(code)),
    ];
    this.lookAtAll();
  }

  /** Looks at everything again: the user signed in to a server or out of one. */
  refresh(): void {
    this.sendSettings();
  }

  /** Whether the program runs, for a test. */
  get running(): boolean {
    return this.server !== undefined;
  }

  private lookAtAll(): void {
    vscode.workspace.textDocuments.forEach((document) => this.look(document));
  }

  /** Passes a file on if it may be a pipeline, and starts the program for the first one. */
  private look(document: vscode.TextDocument, changed = false): void {
    const uri = document.uri.toString();
    if (this.open.has(uri)) {
      if (changed) {
        this.server?.notify('textDocument/didChange', { textDocument: { uri, version: document.version }, contentChanges: [{ text: document.getText() }] });
      }
      return;
    }
    if (document.uri.scheme !== 'file' || !isCandidate(document.uri.path, document.getText())) {
      return;
    }
    const server = this.start();
    if (server !== undefined) {
      this.open.add(uri);
      server.notify('textDocument/didOpen', { textDocument: { uri, languageId: 'yaml', version: document.version, text: document.getText() } });
    }
  }

  private start(): Server | undefined {
    if (this.server !== undefined || !vscode.workspace.isTrusted || !settings().get<boolean>('enabled', true) || this.restarts > MAX_RESTARTS) {
      return this.server;
    }
    const located = program(this.extensionDir);
    if (located.kind === 'missing') {
      return undefined;
    }
    if (located.source === 'bundled') {
      ensureExecutable(located.path);
    }
    this.log(`starting ${located.path} gitlab lsp`);
    const server = new Server(located.path, this.extensionDir, {
      notification: (method, params) => this.receive(method, params),
      log: (line) => this.log(`GitLab help: ${line}`),
      gone: (served) => {
        // A program that never answered is one from before it knew GitLab files.
        this.restarts = served ? this.restarts + 1 : MAX_RESTARTS + 1;
        this.log(served ? 'GitLab help ended by itself' : 'this program has no help for GitLab files');
        this.forget();
        this.lookAtAll();
      },
    });
    this.server = server;
    // The program reads messages in order, so there is no need to wait for the answer.
    void server.ask('initialize', {
      processId: process.pid,
      capabilities: {},
      workspaceFolders: folders(vscode.workspace.workspaceFolders ?? []),
      initializationOptions: { sources: true, suggestAgain: 'editor.action.triggerSuggest', settings: settingsForProgram(this.elsewhere.explained) },
    });
    server.notify('initialized', {});
    return server;
  }

  private forget(): void {
    this.server = undefined;
    this.open.clear();
    this.found.clear();
  }

  private stop(): void {
    this.server?.stop();
    this.forget();
  }

  private sendSettings(): void {
    this.server?.notify('workspace/didChangeConfiguration', { settings: settingsForProgram(this.elsewhere.explained) });
  }

  private tell(method: string, document: vscode.TextDocument): void {
    const uri = document.uri.toString();
    if (this.open.has(uri)) {
      this.server?.notify(method, { textDocument: { uri } });
    }
  }

  private receive(method: string, params: Record<string, unknown>): void {
    const uri = text(params['uri']);
    if (method === 'codevello/suggestAgain') {
      this.suggestAgain(uri, position(params['position']));
      return;
    }
    if (method !== 'textDocument/publishDiagnostics' || !this.open.has(uri)) {
      return;
    }
    const document = vscode.workspace.textDocuments.find((candidate) => candidate.uri.toString() === uri);
    // Hints about a text that changed since would stand in the wrong lines; new ones follow.
    if (document !== undefined && document.version === params['version']) {
      this.found.set(document.uri, entries(params['diagnostics']).map(diagnostic));
    }
  }

  /** The server of GitLab had more to say: a list that is open, or was empty, is made anew. */
  private suggestAgain(uri: string, place: vscode.Position): void {
    const editor = vscode.window.activeTextEditor;
    if (editor?.document.uri.toString() === uri && editor.selection.isEmpty && editor.selection.active.isEqual(place)) {
      void vscode.commands.executeCommand('editor.action.triggerSuggest');
    }
  }

  /** Finds out whether the YAML extension explains keywords here, without holding anything up. */
  private lookElsewhere(document: vscode.TextDocument): void {
    if (!KNOWN_NAME.test(document.uri.path) || vscode.extensions.getExtension(YAML) === undefined) {
      return;
    }
    const explains = async (offset: number): Promise<boolean> => {
      const place = document.positionAt(offset);
      this.silent = `${document.uri.toString()}:${offset}`;
      try {
        const hovers = await vscode.commands.executeCommand<vscode.Hover[]>('vscode.executeHoverProvider', document.uri, place);
        return hovers.length > 0;
      } finally {
        this.silent = undefined;
      }
    };
    this.elsewhere.look(document.getText(), explains).then(
      (isNew) => isNew && this.sendSettings(),
      (error: unknown) => this.log(`GitLab help: ${String(error)}`),
    );
  }

  private async at(what: string, document: vscode.TextDocument, place: vscode.Position, more: Record<string, unknown> = {}): Promise<unknown> {
    const uri = document.uri.toString();
    if (!this.open.has(uri)) {
      return undefined;
    }
    return this.server?.ask(`textDocument/${what}`, { textDocument: { uri }, position: { line: place.line, character: place.character }, ...more });
  }

  private async complete(document: vscode.TextDocument, place: vscode.Position, context: vscode.CompletionContext): Promise<vscode.CompletionList> {
    this.lookElsewhere(document);
    const answer = await this.at('completion', document, place, { context: { triggerKind: context.triggerKind + 1, triggerCharacter: context.triggerCharacter } });
    const { items, isIncomplete } = isRecord(answer) ? answer : {};
    return new vscode.CompletionList(entries(items).map(item), isIncomplete === true);
  }

  private async hover(document: vscode.TextDocument, place: vscode.Position): Promise<vscode.Hover | undefined> {
    if (this.silent === `${document.uri.toString()}:${document.offsetAt(place)}`) {
      return undefined;
    }
    this.lookElsewhere(document);
    const answer = await this.at('hover', document, place);
    return isRecord(answer) ? new vscode.Hover(markdown(answer['contents']), range(answer['range'])) : undefined;
  }

  private async definition(document: vscode.TextDocument, place: vscode.Position): Promise<vscode.Location[]> {
    const answer = await this.at('definition', document, place);
    return entries(answer).map((from) => new vscode.Location(vscode.Uri.parse(text(from['uri']), true), range(from['range'])));
  }

  private async source(uri: vscode.Uri): Promise<string> {
    const answer = await this.server?.ask('codevello/source', { id: Number(uri.query) });
    return isRecord(answer) ? text(answer['text']) : '# This version of the file is no longer at hand. Follow the link to it again.\n';
  }

  private actions(diagnostics: readonly vscode.Diagnostic[]): vscode.CodeAction[] {
    return diagnostics
      .filter((entry) => entry.source === 'Codevello GitLab')
      .flatMap((entry) => {
        const code = text(entry.code);
        const make = (title: string, command: string, args: unknown[]): vscode.CodeAction => {
          const action = new vscode.CodeAction(title, vscode.CodeActionKind.QuickFix);
          action.command = { title, command, arguments: args };
          action.diagnostics = [entry];
          return action;
        };
        const hide = make(`Turn off the hint "${code}"`, DISABLE_CHECK, [code]);
        if (code !== 'include-not-read') {
          return [hide];
        }
        const signIn = entry.message.includes('Sign in to GitLab') ? [make('Sign in to GitLab…', SIGN_IN, [])] : [];
        return [...signIn, make('Add a folder with GitLab repositories…', ADD_ROOT, []), hide];
      });
  }

  private async addRoot(): Promise<void> {
    const chosen = await vscode.window.showOpenDialog({
      canSelectFiles: false,
      canSelectFolders: true,
      canSelectMany: true,
      openLabel: 'Use Folder',
      title: 'Folder with checkouts of GitLab repositories',
    });
    if (chosen === undefined) {
      return;
    }
    const known = settings().get<string[]>('roots', []);
    const added = chosen.map((folder) => folder.fsPath).filter((folder) => !known.includes(folder));
    await settings().update('roots', [...known, ...added], vscode.ConfigurationTarget.Global);
  }

  private async disable(code: unknown): Promise<void> {
    const known = settings().get<string[]>('disabledChecks', []);
    if (typeof code === 'string' && !known.includes(code)) {
      await settings().update('disabledChecks', [...known, code], vscode.ConfigurationTarget.Global);
    }
  }

  dispose(): void {
    this.stop();
    this.parts.forEach((part) => void part.dispose());
  }
}
