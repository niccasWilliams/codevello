// What stands between the workbench page and the program. The page asks; this decides what
// is passed on. A change is made only from what the program itself said about it, a place is
// opened only if the program named it, and a token goes only to a server the program named.
// Nothing here knows the editor, so a test and a page outside the editor can use it as it is.

import { isRecord, list } from '../shared/read';
import { visible } from '../shared/untrusted';
import type { Outcome, Preview, Task } from '../shared/workbench';
import { failureOf, type Failure, type FromWorkbench, type Handed, MAX_LOG_CHARS, type TokenScope, type ToWorkbench, type WorkbenchCommand } from '../shared/workbenchMessages';
import { gitlabStatus, outcome, prepared } from '../shared/workbenchRead';

/** The program, as far as the workbench needs it: one of its own methods, called by name. */
export interface Program {
  /** `calledOff` fires when nobody waits for the answer any more. */
  call(method: string, params: Record<string, unknown>, calledOff?: AbortSignal): Promise<unknown>;
}

/** What only the editor can do for the page. */
export interface Ports {
  post(message: ToWorkbench): void;
  /** The folder of the project, or `undefined` while there is none. */
  cwd(): string | undefined;
  open(path: string, line: number | undefined): void;
  openUrl(url: string): void;
  /** Opens a chat with text in its prompt, for the user to send or not. `title` names that chat. */
  compose(request: string, title?: string): void;
  /** Brings a chat to the front. Optional: a host without chats has none to show. */
  showChat?(key: string): void;
  confirm(message: string, detail: string, action: string): Promise<boolean>;
  command(name: WorkbenchCommand): void;
  log(line: string): void;
  /** Something was changed, so whoever else shows the repository looks again. */
  changed(): void;
  /** Other folders to look for repositories in. Only ever from the user's own settings. */
  roots(): readonly string[];
  /**
   * Before the program writes files of the repository: whether what is open and unsaved in
   * the editor is safe. Says no when the user would rather not go on.
   */
  saved(paths: readonly string[]): Promise<boolean>;
  /**
   * Opens a chat for each task, and says for each how far that got. The user has read every
   * one of them in the preview of the change that made them. `again` also for a task that
   * has a chat open already.
   */
  startChats(tasks: readonly Task[], again?: boolean): Promise<readonly Handed[]>;
  /**
   * What `startChats` would make of each task right now, with nothing opened. Optional: a
   * host that cannot say promises nothing, and the answer after the press says how it went.
   */
  chatsAhead?(tasks: readonly Task[]): Promise<readonly Handed[]>;
}

/** What `actions/run` answers the page: the outcome, and how each of its tasks reached a chat. */
export type Ran = Outcome & { readonly handed?: readonly Handed[] };

/** What looks for other repositories, and so is told where else the user keeps them. */
const WITH_ROOTS: ReadonlySet<string> = new Set(['repo/map', 'repo/environment', 'repo/overview', 'repo/pipeline', 'repo/versions', 'repo/terraform', 'repo/template', 'repo/distance', 'repo/module', 'git/strategy/plan']);
/** Changes that look for other repositories as well. */
const WIDE_CHANGES: ReadonlySet<string> = new Set(['repo.changeVersion', 'repo.addInclude', 'repo.install', 'repo.align', 'repo.startFromTemplate', 'git.savePlan']);
/** Changes that write files of the working copy. */
const WRITES_FILES: ReadonlySet<string> = new Set(['repo.changeVersion', 'repo.addInclude']);
/** What may be read about another repository, if the program named its folder on the map. */
const ELSEWHERE: ReadonlySet<string> = new Set(['repo/terraform']);
/** Fields that name a folder of another repository. The page may only pass on what the program named. */
const NAMES_FOLDERS = ['with', 'targets'] as const;
/** What is finished once it was begun: half of a change is worse than either end. */
const NEVER_CALLED_OFF: ReadonlySet<string> = new Set(['actions/run', 'gitlab/signIn', 'gitlab/signOut']);

/** Previews kept at once, as many as the program keeps. */
const MAX_WAITING = 16;
/** Places and addresses remembered; the oldest make way. */
const MAX_NAMED = 50_000;
const MAX_DEPTH = 12;

/** Adds to a set that forgets its oldest entries once it is full. */
function remember(set: Set<string>, value: string): void {
  set.delete(value);
  set.add(value);
  if (set.size > MAX_NAMED) {
    const oldest = set.values().next();
    if (oldest.done !== true) {
      set.delete(oldest.value);
    }
  }
}

function webAddress(address: string): URL | undefined {
  try {
    const url = new URL(address);
    return url.protocol === 'https:' || url.protocol === 'http:' ? url : undefined;
  } catch {
    return undefined;
  }
}

/** The page of a server where a token is made, asking for `scope` and nothing more. */
export function tokenPage(address: string | undefined, host: string | undefined, scope: TokenScope): string | undefined {
  const url = address === undefined ? undefined : webAddress(address);
  // The page must be on the server the token is for: nobody else is to be shown one.
  if (url === undefined || host === undefined || url.host.toLowerCase() !== host.toLowerCase()) {
    return undefined;
  }
  if (url.searchParams.has('scopes')) {
    url.searchParams.set('scopes', scope);
  }
  return url.toString();
}

/** What is asked of the chat about a log. The words are fixed; the log is shown as it is. */
export function logQuestion(about: string, log: string): string {
  const fence = log.includes('```') ? '~~~~' : '```';
  const cut = log.length > MAX_LOG_CHARS ? log.slice(log.length - MAX_LOG_CHARS) : log;
  return `${visible(about).trim()} Explain what went wrong and what to change.\n\n${fence}\n${visible(cut).trimEnd()}\n${fence}\n`;
}

function expired(): Error {
  return Object.assign(new Error('This preview is no longer valid. Look at the change again.'), { data: { reason: 'expired' } });
}

export class Desk {
  private readonly waiting = new Map<string, { readonly preview: Preview; readonly kind: string; readonly cwd?: string }>();
  /** Requests of the page that are still with the program, by the page's number for them. */
  private readonly flights = new Map<number, AbortController>();
  /** Folders of other repositories the program named in a plan: a step may be for one of them. */
  private readonly folders = new Set<string>();
  /** Folders of repositories the program found on this machine, as the map names them. */
  private readonly repositories = new Set<string>();
  private readonly places = new Set<string>();
  private readonly addresses = new Set<string>();
  private readonly hosts = new Set<string>();
  private tokenAddress: { page: string | undefined; host: string | undefined } = { page: undefined, host: undefined };

  constructor(
    private readonly program: Program,
    private readonly ports: Ports,
  ) {}

  /** Calls the program for the project folder. Without a folder there is nothing to ask about. */
  private call(method: string, params: Record<string, unknown>, more: { readonly calledOff?: AbortSignal; readonly cwd?: string } = {}): Promise<unknown> {
    const cwd = more.cwd ?? this.ports.cwd();
    if (cwd === undefined) {
      return Promise.reject(Object.assign(new Error('No folder is open.'), { closed: true }));
    }
    const roots = this.ports.roots();
    const kind = params['kind'];
    const wide = WITH_ROOTS.has(method) || (method === 'actions/preview' && typeof kind === 'string' && WIDE_CHANGES.has(kind));
    // `roots` and `cwd` never come from the page: they say where on this machine to look.
    const own = Object.fromEntries(Object.entries(params).filter(([name]) => name !== 'roots' && name !== 'cwd'));
    const calledOff = NEVER_CALLED_OFF.has(method) ? undefined : more.calledOff;
    return this.program.call(method, { ...own, ...(wide && roots.length > 0 ? { roots } : {}), cwd }, calledOff);
  }

  /** Does `work` for a request of the page that can be called off until it has answered. */
  private flight(id: number, work: (calledOff: AbortSignal) => Promise<unknown>): Promise<void> {
    const flight = new AbortController();
    this.flights.get(id)?.abort();
    this.flights.set(id, flight);
    return this.answer(
      id,
      work(flight.signal).finally(() => {
        if (this.flights.get(id) === flight) {
          this.flights.delete(id);
        }
      }),
    );
  }

  /** Calls off everything the page still waits for: its tab was closed, or another program answers now. */
  dropAll(): void {
    for (const flight of this.flights.values()) {
      flight.abort();
    }
    this.flights.clear();
  }

  /** For a test: how many requests of the page are still with the program. */
  get asking(): number {
    return this.flights.size;
  }

  private failure(error: unknown): Failure {
    const named = error instanceof Error ? error.name : '';
    const fields = isRecord(error) ? error : {};
    return failureOf({
      message: error instanceof Error ? error.message : String(error),
      code: fields['code'],
      data: fields['data'],
      closed: named === 'ConnectionClosed' || fields['closed'] === true,
    });
  }

  /** Notes every place and address in an answer: only those can be opened later. */
  private note(value: unknown, depth = 0): void {
    if (depth > MAX_DEPTH) {
      return;
    }
    if (Array.isArray(value)) {
      for (const entry of list(value)) {
        this.note(entry, depth + 1);
      }
      return;
    }
    if (!isRecord(value)) {
      return;
    }
    for (const [key, field] of Object.entries(value)) {
      if (typeof field === 'string') {
        if (key === 'path' || key === 'folder') {
          remember(this.places, field);
        } else if (key === 'url') {
          remember(this.addresses, field);
        }
      } else {
        this.note(field, depth + 1);
      }
    }
  }

  private answer(id: number, work: Promise<unknown>): Promise<void> {
    return work.then(
      (result) => this.ports.post({ type: 'answer', id, result }),
      (error: unknown) => this.ports.post({ type: 'answer', id, failure: this.failure(error) }),
    );
  }

  async receive(message: FromWorkbench): Promise<void> {
    switch (message.type) {
      case 'ready':
      case 'part':
        // The shell around this keeps where the page is; the program has nothing to do with it.
        return;
      case 'cancel':
        // Whatever was asked under that number: the program is told, and answers that it stopped.
        this.flights.get(message.id)?.abort();
        return;
      case 'read':
        return this.flight(message.id, async (calledOff) => {
          const elsewhere = message.in;
          if (elsewhere !== undefined && !(ELSEWHERE.has(message.method) && this.repositories.has(elsewhere))) {
            throw new Error('The program did not name this folder as a repository, so nothing is read there.');
          }
          this.known(message.params);
          return this.call(message.method, message.params, { calledOff, ...(elsewhere === undefined ? {} : { cwd: elsewhere }) }).then((result) => {
            this.note(result);
            if (message.method === 'repo/map') {
              for (const node of list(isRecord(result) ? result['nodes'] : [])) {
                if (isRecord(node) && node['kind'] === 'repository' && typeof node['folder'] === 'string') {
                  remember(this.repositories, node['folder']);
                }
              }
            }
            if (message.method === 'git/strategy/plan') {
              // Only a plan names other repositories to act in, and only its steps do.
              for (const step of list(isRecord(result) ? result['steps'] : [])) {
                if (isRecord(step) && typeof step['in'] === 'string') {
                  remember(this.folders, step['in']);
                }
              }
            }
            if (message.method === 'gitlab/status') {
              const status = gitlabStatus(result);
              this.tokenAddress = { page: status.tokenPage, host: status.host };
              if (status.host !== undefined) {
                this.hosts.add(status.host);
              }
            }
            return result;
          });
        });
      case 'preview':
        return this.flight(message.id, (calledOff) => this.preview(message.request, message.in, calledOff));
      case 'run':
        return this.answer(message.id, this.run(message.preview, message.typed, message.again === true));
      case 'ahead':
        return this.answer(message.id, this.ahead(message.preview));
      case 'signIn':
        return this.answer(message.id, this.signIn(message.host, message.token));
      case 'signOut':
        return this.answer(message.id, this.signOut(message.host));
      case 'tokenPage': {
        const page = tokenPage(this.tokenAddress.page, this.tokenAddress.host, message.scope);
        if (page === undefined) {
          this.ports.log('the server named no page to make a token at, so none was opened');
          return;
        }
        return this.ports.openUrl(page);
      }
      case 'open':
        if (!this.places.has(message.path)) {
          this.ports.log('the page asked to open a place the program did not name; it was not opened');
          return;
        }
        return this.ports.open(message.path, message.line);
      case 'openUrl':
        if (!this.addresses.has(message.url) || webAddress(message.url) === undefined) {
          this.ports.log('the page asked to open an address the program did not name; it was not opened');
          return;
        }
        return this.ports.openUrl(message.url);
      case 'askChat':
        return this.ports.compose(logQuestion(message.about, message.log), message.title === undefined ? undefined : visible(message.title).trim());
      case 'showChat':
        return this.ports.showChat?.(message.key);
      case 'command':
        return this.ports.command(message.name);
    }
  }

  /** Asks the program what a change would do, and keeps its answer: that is what may be run. */
  private async preview(request: Record<string, unknown>, folder?: string, calledOff?: AbortSignal): Promise<unknown> {
    // Another repository only if the program itself named its folder, as a step of a plan does.
    if (folder !== undefined && !this.folders.has(folder)) {
      throw new Error('The program did not name this folder, so nothing is looked at there.');
    }
    // Kept with what is shown: the window may be at another project by the time it is confirmed.
    const cwd = folder ?? this.ports.cwd();
    const there = cwd === undefined ? {} : { cwd };
    this.known(request);
    const answer = prepared(await this.call('actions/preview', request, { ...(calledOff === undefined ? {} : { calledOff }), ...there }));
    if (answer === undefined) {
      throw new Error('The program did not say what this change would do, so it is not offered.');
    }
    for (const task of answer.preview.tasks ?? []) {
      // Where a chat would work is a place the program named: its folder can be opened.
      remember(this.places, task.cwd);
    }
    this.waiting.delete(answer.id);
    this.waiting.set(answer.id, { preview: answer.preview, kind: typeof request['kind'] === 'string' ? request['kind'] : '', ...there });
    if (this.waiting.size > MAX_WAITING) {
      const oldest = this.waiting.keys().next();
      if (oldest.done !== true) {
        this.waiting.delete(oldest.value);
      }
    }
    const ahead = await this.wouldStart(answer.preview.tasks ?? []);
    return ahead === undefined ? answer : { ...answer, ahead };
  }

  /**
   * What would become of the tasks of a change that was shown, as things are in the window
   * right now: asked again whenever the page comes back to it.
   */
  private async ahead(id: string): Promise<unknown> {
    const kept = this.waiting.get(id);
    if (kept === undefined) {
      throw expired();
    }
    return { ahead: (await this.wouldStart(kept.preview.tasks ?? [])) ?? [] };
  }

  /** Never in the way of a look: where the window cannot say, the page promises nothing. */
  private async wouldStart(tasks: readonly Task[]): Promise<readonly Handed[] | undefined> {
    if (tasks.length === 0 || this.ports.chatsAhead === undefined) {
      return undefined;
    }
    try {
      const ahead = await this.ports.chatsAhead(tasks);
      return ahead.length === tasks.length ? ahead : undefined;
    } catch (error) {
      this.ports.log(`what would become of the tasks could not be said: ${error instanceof Error ? error.message : String(error)}`);
      return undefined;
    }
  }

  /**
   * Has the program make a change it described. What it would do is read from the answer
   * kept here, never from the page: a change that is blocked is not asked for, and one that
   * replaces something goes on only with the name typed exactly.
   */
  private async run(id: string, typed: string | undefined, again = false): Promise<unknown> {
    const kept = this.waiting.get(id);
    const preview = kept?.preview;
    if (kept === undefined || preview === undefined) {
      throw expired();
    }
    if (preview.blocked !== null) {
      throw Object.assign(new Error(preview.blocked), { data: { reason: 'blocked' } });
    }
    const careful = preview.care === 'danger';
    if (careful && (preview.confirm === null || preview.confirm === '' || typed !== preview.confirm)) {
      throw Object.assign(new Error('Type the name exactly as shown to go on.'), { data: { reason: 'unconfirmed' } });
    }
    if (WRITES_FILES.has(kept.kind) && !(await this.ports.saved([...this.places]))) {
      // Nothing is lost and nothing is used up: the change is still there to be made.
      throw Object.assign(new Error('Nothing was changed.'), { data: { reason: 'unconfirmed' } });
    }
    // Once, whatever comes of it: a second press never does anything twice, also not one that
    // came while the files were being saved.
    if (!this.waiting.delete(id)) {
      throw expired();
    }
    try {
      const done = outcome(await this.call('actions/run', { id, ...(careful ? { confirm: typed } : {}) }, kept.cwd === undefined ? {} : { cwd: kept.cwd }));
      this.note(done);
      return await this.hand(done, preview.tasks ?? [], again);
    } finally {
      // Also when it failed: a change of several steps may have made some of them.
      this.ports.changed();
    }
  }

  /**
   * Opens the chats of a change that makes tasks. Only a task the preview showed word for
   * word is opened: what the user did not read starts nothing.
   */
  private async hand(done: Outcome, shown: readonly Task[], again: boolean): Promise<Ran> {
    const same = (one: Task, other: Task): boolean => one.title === other.title && one.prompt === other.prompt && one.cwd === other.cwd && JSON.stringify(one.attachments ?? []) === JSON.stringify(other.attachments ?? []);
    const { tasks: all, ...rest } = done;
    // Each one that was shown is opened once, however often the answer names it.
    const left = [...shown];
    const tasks = (all ?? []).filter((task) => {
      const at = left.findIndex((candidate) => same(candidate, task));
      return at >= 0 && left.splice(at, 1).length > 0;
    });
    if (tasks.length < (all?.length ?? 0)) {
      this.ports.log('the program answered with a task its preview did not show; no chat was opened for it');
    }
    if (tasks.length === 0) {
      return rest;
    }
    let handed: readonly Handed[];
    try {
      handed = await this.ports.startChats(tasks, again);
    } catch (error) {
      this.ports.log(`the chats could not be opened: ${error instanceof Error ? error.message : String(error)}`);
      handed = [];
    }
    // Whatever was not answered for waits: the page offers the task itself then.
    return { ...rest, tasks, handed: tasks.map((_, index): Handed => handed[index] ?? { state: 'waiting' }) };
  }

  /**
   * Refuses a request that names a folder the program did not: where to look on this machine
   * is never the page's to say.
   */
  private known(params: Record<string, unknown>): void {
    const cwd = this.ports.cwd();
    const named = (folder: unknown): boolean => typeof folder === 'string' && (folder === cwd || this.repositories.has(folder) || this.places.has(folder));
    for (const field of NAMES_FOLDERS) {
      const value = params[field];
      if (value !== undefined && value !== null && !(Array.isArray(value) ? value.every(named) : named(value))) {
        throw Object.assign(new Error('The program did not name this folder, so nothing is done with it.'), { data: { reason: 'invalid_value' } });
      }
    }
  }

  /** Hands a token to the program, for a server the program itself named. It never comes back. */
  private async signIn(host: string, token: string): Promise<unknown> {
    if (!this.hosts.has(host)) {
      throw new Error('This is not the server of this repository, so the token was not sent.');
    }
    const result = await this.call('gitlab/signIn', { host, token: token.trim() });
    this.ports.changed();
    return gitlabStatus(result);
  }

  private async signOut(host: string): Promise<unknown> {
    if (!this.hosts.has(host)) {
      throw new Error('This is not the server of this repository.');
    }
    const sure = await this.ports.confirm(`Sign out of ${visible(host)}?`, 'The token is removed from the credential store of this system. It is not revoked on the server: do that there if it should no longer work at all.', 'Sign Out');
    if (!sure) {
      return { declined: true };
    }
    const result = await this.call('gitlab/signOut', { host });
    this.ports.changed();
    return isRecord(result) ? gitlabStatus(result) : gitlabStatus({ host, signedIn: false });
  }

  /** For a test: how many changes are kept that could still be run. */
  get kept(): number {
    return this.waiting.size;
  }
}
