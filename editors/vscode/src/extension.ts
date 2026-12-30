// Entry point: wires the chat view to the editor. Nothing here reads or writes project
// files or runs a command; that is the program's work, under its own rules.

import * as vscode from 'vscode';
import { program } from './agent/program';
import { Attention } from './chat/attention';
import { Chats, type ChatTask } from './chat/chats';
import { DiffDocuments, DIFF_SCHEME, REVIEW_SCHEME } from './chat/diffs';
import { EXPLAIN_COMMAND, FIX_COMMAND, ProblemActions } from './chat/problems';
import { Review } from './chat/review';
import { pickChat } from './chat/previous';
import { ChatList } from './chat/list';
import { ChatTabs, TAB_TYPE } from './chat/tabs';
import { ChatView, VIEW_ID } from './chat/view';
import { SettingsPanel } from './settings/panel';
import { isSection } from './shared/settingsMessages';
import { unlinked } from './shared/untrusted';
import { isPart } from './shared/workbenchMessages';
import { type Problem, type Request, request } from './shared/problems';
import { GitlabHelp } from './gitlab/help';
import { PyprojectView } from './pyproject/view';
import { offerInTerminals, openInTerminal } from './terminal';
import { VersionLenses } from './workbench/lenses';
import { OverviewStrip } from './workbench/overview';
import { WorkbenchPanel } from './workbench/panel';
import { sameFolder } from './workbench/folders';
import { taskChats } from './workbench/taskChats';

/** What a test may use to drive the chat the way the view does. */
export interface TestApi {
  /** The chats of the window. What is asked of it without naming a chat is about the one in front. */
  readonly controller: Chats;
  readonly view: ChatView;
  readonly tabs: ChatTabs;
  readonly settings: SettingsPanel;
  readonly workbench: WorkbenchPanel;
  readonly overview: OverviewStrip;
  readonly lenses: VersionLenses;
  readonly pyproject: PyprojectView;
}

/** How long the editor may move the cursor before the context shown follows. */
const SELECTION_SETTLE_MS = 150;
export function activate(context: vscode.ExtensionContext): TestApi | undefined {
  const log = vscode.window.createOutputChannel('Codevello', { log: true });
  const diffs = new DiffDocuments();
  const version = (context.extension.packageJSON as { version?: string }).version ?? '';
  const confirm = async (message: string, detail: string, action: string): Promise<boolean> =>
    (await vscode.window.showWarningMessage(message, { modal: true, detail }, action)) === action;
  const controller: Chats = new Chats(
    {
      extensionDir: context.extensionPath,
      storageDir: context.globalStorageUri.fsPath,
      version,
      log: (line) => log.info(line),
      showLog: () => log.show(true),
      confirm,
      warn: (message) => void vscode.window.showWarningMessage(unlinked(message)),
      previousChats: () => void vscode.commands.executeCommand('codevello.previousChats'),
      settings: (section) => settings.show(section),
      // The one place the chat reaches into the workbench: its preview of a change.
      preview: (action) => workbench.propose(action),
      workbench: (part, act) => {
        if (act === 'close') {
          void overview.set(false);
        } else if (act === 'next' && overview.step !== undefined) {
          // The step is the program's own: the workbench shows what it would do before anything happens.
          workbench.show(undefined, { kind: 'change', request: overview.step.action, label: overview.step.label });
        } else {
          workbench.show(part);
        }
      },
    },
    diffs,
    context.workspaceState,
  );
  const settings = new SettingsPanel(context.extensionUri, controller, {
    version,
    confirm,
    log: (line) => log.warn(line),
    command: (name) => {
      const command = {
        showLog: 'codevello.showLog',
        restart: 'codevello.restart',
        openFolder: 'workbench.action.files.openFolder',
        manageTrust: 'workbench.trust.manage',
      } as const;
      void (name === 'editorSettings'
        ? vscode.commands.executeCommand('workbench.action.openSettings', `@ext:${context.extension.id}`)
        : vscode.commands.executeCommand(command[name]));
    },
  });
  const view: ChatView = new ChatView(context.extensionUri, controller, (line) => log.warn(line));
  const tabs = new ChatTabs(context.extensionUri, controller, (line) => log.warn(line));
  const inSight = (chat: ReturnType<Chats['byKey']> & object): boolean => (chat.place === 'tab' ? tabs.inSight(chat) : view.visible && controller.side === chat);
  controller.use({
    side: () => view.show(),
    tab: (chat, open) => tabs.set(chat, open),
    reveal: (chat, message) => (chat.place === 'tab' ? tabs.reveal(chat, message) : view.reveal(message)),
    raise: (chat) => (chat.place === 'tab' ? tabs.raise(chat) : void view.raise()),
    inSight,
    inFront: (chat) => tabs.inFront(chat),
  });
  const list = new ChatList(controller);
  const attention = new Attention(controller, view, inSight);
  /** The chat a command is about: the one a row of the list names, or the one in front. */
  const chatOf = (named?: unknown): ReturnType<Chats['byKey']> => (typeof named === 'string' ? controller.byKey(named) : controller.current);
  const workbench: WorkbenchPanel = new WorkbenchPanel(context.extensionUri, controller, {
    confirm,
    log: (line) => log.warn(line),
    command: (name) => {
      const command = {
        showLog: 'codevello.showLog',
        restart: 'codevello.restart',
        openFolder: 'workbench.action.files.openFolder',
        manageTrust: 'workbench.trust.manage',
        openChat: 'codevello.focus',
      } as const;
      void vscode.commands.executeCommand(command[name]);
    },
    // A question from the workbench is a task with a name: it gets a chat of its own, and nothing is sent.
    ask: (task: ChatTask) => void controller.openWith(task),
    showChat: (key) => {
      const chat = controller.byKey(key);
      if (chat !== undefined) {
        void controller.show(chat);
      }
    },
    // A task of a change: the user read every word of it in the preview and pressed the button.
    chats: taskChats<vscode.WorkspaceFolder>({
      several: () => controller.several,
      folder: (cwd) => (vscode.workspace.workspaceFolders ?? []).find((folder) => folder.uri.scheme === 'file' && sameFolder(folder.uri.fsPath, cwd)),
      inFront: (folder) => controller.project?.uri.toString() === folder.uri.toString(),
      mayAnswer: () => controller.limits?.maxRunning,
      answering: () => controller.list().filter((chat) => chat.state === 'running' || chat.state === 'waiting').length,
      room: () => {
        const most = controller.limits?.maxOpen;
        return most === undefined ? undefined : Math.max(0, most - controller.count);
      },
      isOpen: (key) => controller.byKey(key) !== undefined,
      open: (task) => controller.openWith({ title: task.title, prompt: task.prompt, folder: task.folder, attachments: task.attachments.map((path) => vscode.Uri.file(path)), send: task.send }),
    }),
    changed: () => {
      overview.soon();
      lenses.again();
      gitlabHelp.refresh();
    },
  });
  const gitlabHelp = new GitlabHelp(context.extensionPath, (line) => log.info(line));
  const overview: OverviewStrip = new OverviewStrip(context.workspaceState, controller, view, () => workbench.source, (line) => log.warn(line));
  const lenses: VersionLenses = new VersionLenses(controller, () => workbench.source);
  const pyproject = new PyprojectView(context.extensionUri, controller, {
    command: (name) => void vscode.commands.executeCommand({ showLog: 'codevello.showLog', restart: 'codevello.restart', manageTrust: 'workbench.trust.manage' }[name]),
    changeVersion: (use) => workbench.show('versions', { kind: 'changeVersion', use }),
    log: (line) => log.warn(line),
  });
  const review = new Review(controller, diffs);
  let waited = 0;
  let keepsChats: boolean | undefined;

  let settle: NodeJS.Timeout | undefined;
  const editorChanged = (): void => {
    clearTimeout(settle);
    settle = setTimeout(() => {
      controller.editorChanged();
      // Lets the editor's menu offer the file's problems only where there are some.
      const found = controller.frame().context.fileProblems ?? 0;
      void vscode.commands.executeCommand('setContext', 'codevello.fileHasProblems', found > 0);
    }, SELECTION_SETTLE_MS);
  };
  const start = (): void => void controller.start();
  /** A change that asks for another program or folder. Before the first chat it starts nothing. */
  const restart = (): void => {
    offerInTerminals(context.environmentVariableCollection, program(context.extensionPath));
    if (controller.wasStarted) {
      start();
    }
  };

  /** Puts problems next to the prompt, with a request for the user to send or change. */
  const hand = async (found: readonly Problem[], kind?: Request): Promise<void> => {
    if (!controller.usable) {
      return controller.focus();
    }
    if (found.length === 0) {
      void vscode.window.showInformationMessage('Codevello: there are no problems to add.');
      return;
    }
    controller.hand(found);
    await controller.compose(kind === undefined ? {} : { request: request(kind, found.length) });
  };
  const handOne = (kind: Request) => (uri?: vscode.Uri, diagnostics?: readonly vscode.Diagnostic[]) =>
    hand(uri === undefined || diagnostics === undefined ? [] : controller.problemsOf(uri, diagnostics), kind);

  context.subscriptions.push(
    log,
    view,
    tabs,
    list,
    attention,
    vscode.window.registerWebviewPanelSerializer(TAB_TYPE, tabs),
    settings,
    workbench,
    overview,
    lenses,
    pyproject,
    review,
    gitlabHelp,
    controller.onDidChange(() => {
      // An answer given in the chat closes the diff that asked for it.
      if (controller.waiting !== waited) {
        waited = controller.waiting;
        review.sync();
      }
      // An older program keeps no chats; the list of them is then not offered.
      if (controller.canOpenChats !== keepsChats) {
        keepsChats = controller.canOpenChats;
        void vscode.commands.executeCommand('setContext', 'codevello.canOpenChats', keepsChats);
      }
    }),
    vscode.window.tabGroups.onDidChangeTabs(() => review.sync()),
    vscode.window.tabGroups.onDidChangeTabGroups(() => review.sync()),
    vscode.workspace.registerTextDocumentContentProvider(REVIEW_SCHEME, diffs),
    vscode.commands.registerCommand('codevello.allowChange', (uri?: vscode.Uri) => review.decide('once', uri)),
    vscode.commands.registerCommand('codevello.denyChange', (uri?: vscode.Uri) => review.decide('deny', uri)),
    { dispose: () => controller.dispose() },
    { dispose: () => clearTimeout(settle) },
    vscode.workspace.registerTextDocumentContentProvider(DIFF_SCHEME, diffs),
    vscode.window.registerWebviewViewProvider(VIEW_ID, view),
    vscode.window.onDidChangeActiveTextEditor(editorChanged),
    vscode.window.onDidChangeTextEditorSelection(editorChanged),
    vscode.languages.onDidChangeDiagnostics(editorChanged),
    // Fires for a file that is saved or reverted too: the text or the mark for unsaved changes.
    vscode.workspace.onDidChangeTextDocument(() => void controller.documentsChanged()),
    vscode.workspace.onDidSaveTextDocument(() => void controller.documentsChanged()),
    vscode.workspace.onDidCloseTextDocument(() => void controller.documentsChanged()),
    vscode.workspace.onDidGrantWorkspaceTrust(restart),
    vscode.workspace.onDidChangeWorkspaceFolders(() => void controller.foldersChanged()),
    vscode.workspace.onDidChangeConfiguration((change) => {
      if (change.affectsConfiguration('codevello.executablePath')) {
        restart();
      } else if (change.affectsConfiguration('codevello.autoContext')) {
        controller.settingsChanged();
      } else if (change.affectsConfiguration('codevello.terminal.addToPath')) {
        offerInTerminals(context.environmentVariableCollection, program(context.extensionPath));
      }
    }),
    vscode.languages.registerCodeActionsProvider({ scheme: 'file' }, new ProblemActions(), {
      providedCodeActionKinds: ProblemActions.kinds,
    }),
    vscode.commands.registerCommand(FIX_COMMAND, handOne('fix')),
    vscode.commands.registerCommand(EXPLAIN_COMMAND, handOne('explain')),
    vscode.commands.registerCommand('codevello.addFileProblems', () => {
      const document = vscode.window.activeTextEditor?.document;
      return hand(document === undefined ? [] : controller.problemsOf(document.uri, vscode.languages.getDiagnostics(document.uri)));
    }),
    vscode.commands.registerCommand('codevello.addAllProblems', () => hand(controller.problemsOfProject())),
    vscode.commands.registerCommand('codevello.addSelection', () => controller.focus()),
    vscode.commands.registerCommand('codevello.addFile', (clicked?: vscode.Uri, chosen?: readonly vscode.Uri[]) => {
      const files = chosen ?? (clicked === undefined ? [] : [clicked]);
      const active = vscode.window.activeTextEditor?.document.uri;
      return controller.compose({ mentions: controller.mentionable(files.length === 0 && active !== undefined ? [active] : files) });
    }),
    vscode.commands.registerCommand('codevello.openInTerminal', () => {
      const refused = openInTerminal(program(context.extensionPath), controller.project);
      if (refused !== undefined) {
        void vscode.window.showWarningMessage(refused);
      }
    }),
    vscode.commands.registerCommand('codevello.newChat', () => controller.newChat()),
    vscode.commands.registerCommand('codevello.previousChats', () => pickChat(controller)),
    // Not in the palette: for a row of the list and for what points to a chat that waits.
    vscode.commands.registerCommand('codevello.showChat', (named?: unknown) => {
      const chat = chatOf(named);
      return chat === undefined ? undefined : controller.show(chat);
    }),
    vscode.commands.registerCommand('codevello.openChats', () => controller.pick()),
    vscode.commands.registerCommand('codevello.closeChat', (named?: unknown) => {
      const chat = chatOf(named);
      return chat === undefined ? undefined : controller.close(chat);
    }),
    vscode.commands.registerCommand('codevello.chatToTab', (named?: unknown) => controller.toTab(chatOf(named))),
    vscode.commands.registerCommand('codevello.chatToSide', (named?: unknown) => controller.toSide(chatOf(named))),
    vscode.commands.registerCommand('codevello.chatToWindow', (named?: unknown) => controller.toWindow(chatOf(named))),
    vscode.commands.registerCommand('codevello.stop', () => controller.stop()),
    vscode.commands.registerCommand('codevello.restart', start),
    vscode.commands.registerCommand('codevello.showLog', () => log.show(true)),
    vscode.commands.registerCommand('codevello.focus', () => controller.focus()),
    vscode.commands.registerCommand('codevello.openSettings', (section?: unknown) => settings.show(isSection(section) ? section : undefined)),
    vscode.commands.registerCommand('codevello.openWorkbench', (part?: unknown) => workbench.show(isPart(part) ? part : undefined)),
    vscode.commands.registerCommand('codevello.newBranch', () => workbench.show('branches', { kind: 'newBranch' })),
    vscode.commands.registerCommand('codevello.openMergeRequest', () => workbench.show('branches', { kind: 'mergeRequest' })),
    vscode.commands.registerCommand('codevello.newTag', () => workbench.show('branches', { kind: 'newTag' })),
    // Not in the palette: for a card in the chat that carries an action the program proposed.
    vscode.commands.registerCommand('codevello.previewAction', (action?: unknown) => workbench.propose(action)),
    vscode.commands.registerCommand('codevello.gitlabSignIn', () => workbench.show(undefined, { kind: 'signIn' })),
    vscode.commands.registerCommand('codevello.changeVersion', (use?: unknown) => workbench.show('versions', typeof use === 'string' && use !== '' ? { kind: 'changeVersion', use } : undefined)),
    vscode.commands.registerCommand('codevello.showPyproject', (file?: unknown) => pyproject.show(file instanceof vscode.Uri ? file : undefined)),
    vscode.commands.registerCommand('codevello.showOverview', () => overview.set(true)),
    vscode.commands.registerCommand('codevello.hideOverview', () => overview.set(false)),
    // The way to a first connection that the walkthroughs and older habits know.
    vscode.commands.registerCommand('codevello.setupConnection', () => settings.show('connections')),
  );
  offerInTerminals(context.environmentVariableCollection, program(context.extensionPath));
  return context.extensionMode === vscode.ExtensionMode.Test ? { controller, view, tabs, settings, workbench, overview, lenses, pyproject } : undefined;
}

export function deactivate(): void {
  // The controller is disposed with the subscriptions, which ends the program.
}
