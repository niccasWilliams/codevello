// The workbench page: a head that says what repository this is, a few parts to choose
// between, and one place where GitLab is signed in to. Each part reads only while it is in
// sight; what changed elsewhere reaches it as "stale", and it looks again when shown.

import type { ActionRequest, GitlabStatus, Outcome, Overview, Place, SyncAnswer, Terraform } from '../../shared/workbench';
import { type Intent, isPart, partOfAction, type ToWorkbench, WORKBENCH_PARTS, type WorkbenchPart, type WorkbenchState } from '../../shared/workbenchMessages';
import { gitlabStatus, overview as readOverview, syncAnswer, terraform as readTerraform } from '../../shared/workbenchRead';
import { CERTAINTY_WORDS, differWords, plural } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set, whenReleased } from '../../webview/dom';
import { status } from '../../webview/parts';
import { BranchesPart } from './branches';
import { closeChange, showChange } from './change';
import { EnvironmentPart } from './environment';
import { Asks, failureOf, keep, kept, post, read, settle } from './host';
import { MapPart } from './map';
import { PipelinePart } from './pipeline';
import { Drawn, findingRow, type Part, type Shell } from './shell';
import { SignIn } from './signin';
import { TemplatePart } from './template';
import { VersionsPart } from './versions';

const PART_NAME: Readonly<Record<WorkbenchPart, readonly [string, IconName]>> = {
  map: ['Map', 'graph'],
  pipeline: ['Pipeline', 'stages'],
  branches: ['Branches', 'branch'],
  versions: ['Versions', 'tag'],
  template: ['Template', 'template'],
  environment: ['Environment', 'globe'],
};

/** The part an intent belongs to, where the host did not say. */
function partOfIntent(intent: Intent): WorkbenchPart {
  switch (intent.kind) {
    case 'change':
      return partOfAction(intent.request.kind);
    case 'changeVersion':
      return 'versions';
    case 'plan':
      return 'pipeline';
    case 'overlay':
    case 'node':
      return 'map';
    case 'startRepository':
      return 'template';
    default:
      return 'branches';
  }
}

const KIND_WORDS: Readonly<Record<Overview['kind'], string>> = {
  application: 'Application',
  library: 'Library',
  component: 'Components',
  infrastructure: 'Infrastructure',
  unknown: '',
};

const INTERNET_WORDS: Readonly<Record<'yes' | 'no' | 'proxy', string>> = { yes: 'Jobs reach the internet', no: 'No internet in jobs', proxy: 'Internet through a proxy' };

/**
 * How long an answer about the server is good for while only files change. Every look asks
 * the server, and a save in the editor is no reason to ask it again at once.
 */
const SYNC_REST = 15_000;

/** Why a read failed, where that means that what was shown before no longer holds. */
const GONE: ReadonlySet<string> = new Set(['unsupported', 'no_git', 'no_repository', 'untrusted', 'stopped']);

class Workbench implements Shell {
  private state: WorkbenchState | undefined;
  private about: Overview | undefined;
  private server: GitlabStatus | undefined;
  private current: WorkbenchPart = isPart(kept()['part']) ? (kept()['part'] as WorkbenchPart) : 'map';
  private visible = true;
  private waiting: { part?: WorkbenchPart; intent?: Intent } | undefined;
  /** What the head asks. Asked again, the read before is called off: its answer would be the older one. */
  private readonly headAsks = new Asks();
  private readonly syncAsks = new Asks();
  private headSeq = 0;
  private headRead: Promise<void> = Promise.resolve();
  /** The Terraform of repositories, by folder; `''` is this one. Forgotten when something changes. */
  private readonly terraforms = new Map<string, Promise<Terraform>>();
  /** How the checkout stands against its server, and when that was asked. */
  private synced: { readonly at: number; readonly read: Promise<SyncAnswer> } | undefined;
  private syncTimer: ReturnType<typeof setTimeout> | undefined;
  /** Names that are not as on the server, as far as the server said so. */
  private differ = 0;
  private parts: Readonly<Record<WorkbenchPart, Part>>;
  /** The repository the page shows, by where it lies. */
  private at: string | undefined;
  // The frame is made once and then only changed where a fact changed: an element that is
  // replaced while the pointer is down on it gets no click, and a refresh can come at any time.
  private readonly name = h('span', {});
  private readonly facts = h('p', { class: 'wb-facts' });
  private readonly chip = button('GitLab', { class: 'wb-gitlab', 'aria-expanded': 'false', hidden: true }, () => {
    if (this.signin.isOpen) {
      this.signin.close();
    } else {
      this.signin.open();
    }
    this.chip.setAttribute('aria-expanded', String(this.signin.isOpen));
  });
  private readonly head = h(
    'header',
    { class: 'wb-head' },
    h('div', { class: 'wb-title' }, h('h1', {}, icon('repo'), this.name), this.facts),
    h('div', { class: 'wb-side' }, this.chip, button('Look again', { class: 'icon-btn', title: 'Read everything again' }, () => this.staleAll(true), icon('refresh'))),
  );
  private readonly notes = h('div', { class: 'wb-notes' });
  private readonly chats = h('div', { class: 'wb-chats' });
  private readonly chatsSaid = h('span', {});
  private readonly chatList = h('ul', { class: 'wb-chat-list', 'aria-label': 'Chats at work on this repository' });
  private readonly chatRows = new Map<string, { readonly item: HTMLElement; readonly press: HTMLElement; readonly sign: HTMLElement; readonly title: HTMLElement; readonly does: HTMLElement; state: string | undefined }>();
  /** Where a change asked for from the notes is shown. It outlives the notes around it. */
  private readonly noteSlot = h('div', { class: 'change-slot' });
  private readonly tabOf = new Map<WorkbenchPart, { readonly tab: HTMLElement; readonly badge: HTMLElement }>();
  private readonly tabs = h('div', { class: 'wb-tabs', role: 'tablist', 'aria-label': 'Parts of the workbench' }, ...WORKBENCH_PARTS.map((part) => this.tab(part)));
  private readonly panel = h('main', { class: 'wb-panel', role: 'tabpanel', id: 'wb-panel', tabindex: '-1' });
  private readonly drawn = { facts: new Drawn(), chip: new Drawn(), notes: new Drawn(), signin: new Drawn() };
  private readonly signin = new SignIn(
    () => this.server,
    (now) => {
      this.server = now;
      this.drawHead();
      this.staleAll(true);
    },
  );
  private readonly root = h('div', { class: 'wb' });

  constructor() {
    this.parts = this.partsAnew();
    set(document.body, this.root);
    this.root.append(status('busy', 'Starting\u2026'));
    // What the host says comes at a moment nobody chose, and most of it ends in something being
    // drawn. While the pointer is down it waits, so that the press ends on what it began on.
    window.addEventListener('message', (event: MessageEvent<ToWorkbench>) => whenReleased(() => this.receive(event.data)));
    post({ type: 'ready' });
  }

  private partsAnew(): Readonly<Record<WorkbenchPart, Part>> {
    return {
      map: new MapPart(this),
      pipeline: new PipelinePart(this),
      branches: new BranchesPart(this),
      versions: new VersionsPart(this),
      template: new TemplatePart(this),
      environment: new EnvironmentPart(this, () => this.state?.path),
    };
  }

  /**
   * Another repository from here on. Nothing of the one before may stay in sight, where it
   * would be taken for this one, or in a form that would then be used for this one.
   */
  private elsewhere(): void {
    closeChange();
    this.signin.close();
    this.parts[this.current].hide();
    this.parts = this.partsAnew();
    this.about = undefined;
    this.server = undefined;
    this.forgetSync();
  }

  // ----- what the parts ask of the shell -----

  change(given: ActionRequest, slot: HTMLElement, done?: (outcome: Outcome) => void, folder?: string): void {
    // What a button says belongs to the button: the program is asked for the action alone.
    const request: ActionRequest = { ...Object.fromEntries(Object.entries(given).filter(([name]) => name !== 'label')), kind: given.kind };
    // A new branch needs a few words first; a hint of the program comes without them.
    if (request.kind === 'git.newBranch' && (typeof request['text'] !== 'string' || request['text'].trim() === '')) {
      const from = request['from'];
      const take = request['takeChanges'];
      return this.go('branches', { kind: 'newBranch', ...(typeof from === 'string' ? { from } : {}), ...(typeof take === 'boolean' ? { takeChanges: take } : {}) });
    }
    showChange(request, slot, this, done ?? (() => undefined), folder);
  }

  follow(request: ActionRequest, slot: HTMLElement, folder?: string): void {
    this.change(request, slot, undefined, folder);
  }

  moved(): void {
    this.staleAll(true);
  }

  open(place: Place): void {
    post({ type: 'open', path: place.path, ...(place.line === undefined ? {} : { line: place.line }) });
  }

  openUrl(url: string): void {
    post({ type: 'openUrl', url });
  }

  askChat(about: string, text: string, title?: string): void {
    post({ type: 'askChat', about, log: text, ...(title === undefined ? {} : { title }) });
  }

  showChat(key: string): void {
    post({ type: 'showChat', key });
  }

  signIn(): void {
    this.signin.open();
  }

  gitlab(): GitlabStatus | undefined {
    return this.server;
  }

  overview(): Overview | undefined {
    return this.about;
  }

  path(): string | undefined {
    return this.state?.path;
  }

  terraform(folder?: string): Promise<Terraform> {
    const key = folder ?? '';
    const known = this.terraforms.get(key);
    if (known !== undefined) {
      return known;
    }
    const asked = read('repo/terraform', {}, folder).then(readTerraform);
    this.terraforms.set(key, asked);
    // What failed is asked again the next time, not remembered as the answer.
    asked.catch(() => {
      if (this.terraforms.get(key) === asked) {
        this.terraforms.delete(key);
      }
    });
    return asked;
  }

  sync(again = false): Promise<SyncAnswer> {
    if (again) {
      this.forgetSync();
    }
    const known = this.synced;
    if (known !== undefined) {
      return known.read;
    }
    const read = this.syncAsks.read('git/sync').then(syncAnswer);
    const asked = { at: Date.now(), read };
    this.synced = asked;
    read.then(
      (answer) => {
        if (this.synced === asked) {
          this.differ = answer.differences;
          this.drawTabs();
        }
      },
      () => {
        // What failed is asked again the next time, not remembered as the answer.
        if (this.synced === asked) {
          this.synced = undefined;
          this.differ = 0;
          this.drawTabs();
        }
      },
    );
    return read;
  }

  /** What was known about the server counts no more. A look that is under way is called off. */
  private forgetSync(): void {
    clearTimeout(this.syncTimer);
    this.syncTimer = undefined;
    this.synced = undefined;
    this.syncAsks.drop();
  }

  go(part: WorkbenchPart, intent?: Intent): void {
    if (this.state?.usable !== true) {
      this.waiting = { part, ...(intent === undefined ? {} : { intent }) };
      return;
    }
    if (part !== this.current || !this.parts[part].element.isConnected) {
      this.parts[this.current].hide();
      this.current = part;
      keep({ part });
      post({ type: 'part', part });
      this.drawTabs();
      set(this.panel, this.parts[part].element);
      this.panel.setAttribute('aria-labelledby', `wb-tab-${part}`);
      if (this.visible) {
        this.parts[part].show();
      }
    }
    if (intent !== undefined) {
      this.parts[part].intent?.(intent);
    }
  }

  // ----- messages of the host -----

  private receive(message: ToWorkbench): void {
    if (settle(message)) {
      return;
    }
    switch (message.type) {
      case 'state':
        return this.take(message.state);
      case 'show': {
        const intent = message.intent;
        if (intent?.kind === 'signIn') {
          if (message.part !== undefined) {
            this.go(message.part);
          }
          return this.signin.open();
        }
        const part = message.part ?? (intent === undefined ? undefined : partOfIntent(intent));
        if (part !== undefined) {
          this.go(part, intent);
        }
        return;
      }
      case 'visible':
        this.visible = message.visible;
        if (this.state?.usable === true) {
          if (message.visible) {
            this.parts[this.current].show();
          } else {
            this.parts[this.current].hide();
          }
        }
        return;
      case 'stale':
        return this.staleAll();
      case 'answer':
        return;
    }
  }

  private take(state: WorkbenchState): void {
    const was = this.state;
    this.state = state;
    if (!state.usable) {
      this.parts[this.current].hide();
      const action = state.whyAction;
      const label: Readonly<Record<NonNullable<WorkbenchState['whyAction']>, string>> = { showLog: 'Show Log', restart: 'Start Again', openFolder: 'Open Folder', manageTrust: 'Manage Trust', openChat: 'Open the Chat' };
      set(this.root, 
        h(
          'div',
          { class: 'wb-unusable' },
          icon('repo'),
          h('h1', {}, 'Workbench'),
          h('p', {}, exact(state.why ?? 'The codevello program is not running.')),
          action !== undefined && h('div', { class: 'form-actions' }, button(label[action], { class: 'primary' }, () => post({ type: 'command', name: action }))),
          h('p', { class: 'muted' }, 'The workbench shows a repository: its pipeline, what it takes from where, its branches and versions.'),
        ),
      );
      return;
    }
    if (was?.usable !== true || was.path !== state.path) {
      if (this.at !== undefined && this.at !== state.path) {
        this.elsewhere();
      }
      this.at = state.path;
      this.terraforms.clear();
      this.forgetSync();
      this.differ = 0;
      // A program that came up anew may know what the one before did not, and what was asked
      // of the one before is answered by nobody: every part reads again when it is shown.
      for (const each of WORKBENCH_PARTS) {
        this.parts[each].stale();
      }
      set(this.root, this.head, this.signin.element, this.chats, this.notes, this.tabs, this.panel);
      this.drawHead();
      this.drawTabs();
      const next = this.waiting;
      this.waiting = undefined;
      const part = next?.part ?? this.current;
      this.current = part;
      set(this.panel, this.parts[part].element);
      this.panel.setAttribute('aria-labelledby', `wb-tab-${part}`);
      // The parts ask for what is known about the repository, so that comes first.
      void this.refresh().then(() => {
        // The program may have gone away again meanwhile: then nothing is asked of it until it is back.
        if (this.visible && this.state?.usable === true) {
          this.parts[this.current].show();
        }
        if (this.state?.usable === true) {
          this.sync().catch(() => undefined);
        }
        if (next?.intent !== undefined) {
          this.go(part, next.intent);
        }
      });
    }
    if (JSON.stringify(was?.chats ?? []) !== JSON.stringify(state.chats ?? []) || was?.usable !== true) {
      this.drawChats();
    }
  }

  /**
   * The chats that are at work on this repository, each a press away. A change made from
   * here meets what they do, so they are named before anything is asked for.
   */
  private drawChats(): void {
    const chats = this.state?.chats ?? [];
    if (chats.length === 0) {
      this.chatRows.clear();
      this.chatList.replaceChildren();
      this.chats.replaceChildren();
      return;
    }
    const waiting = chats.filter((chat) => chat.state === 'waiting').length;
    const said = chats.length === 1 ? 'A chat is at work on this repository' : `${chats.length} chats are at work on this repository`;
    const sentence = waiting === 0 ? said : `${said}, ${waiting === chats.length && waiting > 1 ? 'all' : waiting} of them ${waiting === 1 ? 'waits' : 'wait'} for you`;
    if (this.chatsSaid.textContent !== sentence) {
      this.chatsSaid.textContent = sentence;
    }
    // A chat says what it does every few seconds. Its row stays the one it was, with the focus
    // and a press that is under way: only the words in it change.
    for (const [key, row] of this.chatRows) {
      if (!chats.some((chat) => chat.key === key)) {
        row.item.remove();
        this.chatRows.delete(key);
      }
    }
    for (const chat of chats) {
      const doing = chat.doing !== '' ? chat.doing : chat.commands > 0 ? `${plural(chat.commands, 'command')} in the background` : 'At work';
      let row = this.chatRows.get(chat.key);
      if (row === undefined) {
        const sign = h('span', { class: 'wb-chat-sign' });
        const title = h('span', { class: 'wb-chat-title' });
        const does = h('span', { class: 'wb-chat-doing' });
        const press = button('Show the chat', { class: 'wb-chat', 'data-chat': chat.key }, () => post({ type: 'showChat', key: chat.key }), sign, title, does);
        row = { item: h('li', {}, press), press, sign, title, does, state: undefined };
        this.chatRows.set(chat.key, row);
      }
      const label = `Show the chat ${chat.title}: ${chat.state === 'waiting' ? 'waits for you, ' : ''}${doing}`;
      if (row.press.getAttribute('aria-label') !== label) {
        row.press.setAttribute('aria-label', label);
        row.press.title = label;
      }
      if (row.state !== chat.state) {
        row.state = chat.state;
        row.press.className = `wb-chat ${chat.state}`;
        set(row.sign, icon(chat.state === 'waiting' ? 'problem' : 'chat'));
      }
      const words = `${chat.state === 'waiting' ? 'Waits for you: ' : ''}${doing}`;
      if (row.title.textContent !== chat.title) {
        row.title.textContent = chat.title;
      }
      if (row.does.textContent !== words) {
        row.does.textContent = words;
      }
    }
    // In the order the host names them; a row that is in its place is not moved.
    chats.forEach((chat, at) => {
      const item = this.chatRows.get(chat.key)?.item;
      if (item !== undefined && this.chatList.children[at] !== item) {
        this.chatList.insertBefore(item, this.chatList.children[at] ?? null);
      }
    });
    if (!this.chatsSaid.isConnected) {
      set(this.chats, h('p', { class: 'wb-chats-said' }, icon('chat'), this.chatsSaid), this.chatList);
    }
  }

  /**
   * `sure` says that something changed for certain: a change made from here, a sign-in, or
   * the user asking. Then the server is asked again as well. Otherwise it is left in peace
   * for a moment and asked once that is over.
   */
  private staleAll(sure = false): void {
    if (this.state?.usable !== true) {
      return;
    }
    void this.refresh();
    this.terraforms.clear();
    const rest = this.synced === undefined || sure ? 0 : SYNC_REST - (Date.now() - this.synced.at);
    if (rest <= 0) {
      this.forgetSync();
    } else if (this.syncTimer === undefined) {
      this.syncTimer = setTimeout(() => {
        this.forgetSync();
        this.parts.branches.stale();
        this.sync().catch(() => undefined);
      }, rest);
    }
    for (const part of WORKBENCH_PARTS) {
      this.parts[part].stale();
    }
    // The head says whether something differs, whichever part is in sight.
    this.sync().catch(() => undefined);
  }

  /**
   * Reads what the head shows. Both are quick and neither is needed for the parts to work.
   * The newest read is the one that counts: asked again while one is under way, as after the
   * program was started anew or somebody signed in, the one before is called off and whoever
   * waited for it waits for the newer one.
   */
  private refresh(): Promise<void> {
    const seq = ++this.headSeq;
    this.headAsks.drop();
    this.headRead = this.readHead(seq);
    return this.headRead;
  }

  private async readHead(seq: number): Promise<void> {
    // A read that only took too long keeps what was known; one that says there is nothing to
    // know here, or that the program cannot say, takes the old facts off the page.
    const gone = (error: unknown): null | undefined => (GONE.has(failureOf(error).reason) ? null : undefined);
    const [about, server] = await Promise.all([this.headAsks.read('repo/overview').then(readOverview, gone), this.headAsks.read('gitlab/status').then(gitlabStatus, gone)]);
    if (seq !== this.headSeq) {
      // Asked again meanwhile, for this repository or for another: that answer is the one to show.
      return this.headRead;
    }
    this.about = about === null ? undefined : (about ?? this.about);
    this.server = server === null ? undefined : (server ?? this.server);
    this.drawHead();
    this.drawTabs();
    if (this.drawn.signin.changed(this.server)) {
      this.signin.refresh();
    }
  }

  // ----- the frame -----

  private drawHead(): void {
    const about = this.about;
    const server = this.server;
    const title = about?.project ?? about?.name ?? this.state?.folder ?? '';
    if (this.name.textContent !== title) {
      this.name.textContent = title;
    }
    if (this.drawn.facts.changed(about?.kind, about?.kindCertainty, about?.version, about?.environment.rules.internet, about?.counts.users)) {
      const internet = about?.environment.rules.internet;
      const kind = about === undefined ? '' : KIND_WORDS[about.kind];
      set(
        this.facts,
        kind !== '' && about !== undefined && h('span', { class: `certainty ${about.kindCertainty}`, title: CERTAINTY_WORDS[about.kindCertainty] }, about.kindCertainty === 'guessed' ? `${kind}, a guess` : kind),
        about?.version !== undefined && h('span', { class: 'wb-fact' }, icon('tag'), h('code', {}, exact(about.version))),
        internet !== undefined && h('span', { class: 'wb-fact' }, icon(internet === 'yes' ? 'globe' : 'noEntry'), INTERNET_WORDS[internet]),
        about !== undefined && about.counts.users > 0 && h('span', { class: 'wb-fact' }, icon('user'), `used by ${plural(about.counts.users, 'repository', 'repositories')} here`),
      );
    }
    if (this.drawn.chip.changed(server === undefined, server?.host, server?.signedIn, server?.user)) {
      this.chip.hidden = server === undefined;
      this.chip.setAttribute('aria-label', server?.host === undefined ? 'GitLab: no server' : server.signedIn ? `GitLab: signed in to ${server.host}${server.user === undefined ? '' : ` as ${server.user}`}` : `GitLab: sign in to ${server.host}`);
      this.chip.classList.toggle('in', server?.signedIn === true);
      set(this.chip, icon(server?.signedIn === true ? 'check' : 'key'), h('span', {}, server?.host === undefined ? 'No GitLab server' : server.signedIn ? exact(server.user ?? server.host) : 'Sign in to GitLab'));
    }
    this.chip.setAttribute('aria-expanded', String(this.signin.isOpen));
    this.drawNotes();
  }

  /** What needs a look in the repository as a whole, folded away until asked for. */
  private drawNotes(): void {
    const all = this.about?.findings ?? [];
    if (!this.drawn.notes.changed(all)) {
      return;
    }
    if (all.length === 0) {
      // A change that was begun from a note stays until it is closed, also once the note is gone.
      set(this.notes, this.noteSlot.childElementCount > 0 && this.noteSlot);
      return;
    }
    const open = this.notes.querySelector('details')?.open === true;
    const errors = all.filter((finding) => finding.severity === 'error').length;
    const warnings = all.filter((finding) => finding.severity === 'warning').length;
    const said = errors > 0 ? `${plural(errors, 'thing')} will fail` : warnings > 0 ? `${plural(warnings, 'thing')} worth a look` : `${plural(all.length, 'thing')} good to know`;
    const order = { error: 0, warning: 1, note: 2 } as const;
    const fold = h(
      'details',
      { class: `wb-findings ${errors > 0 ? 'err' : warnings > 0 ? 'warn' : 'info'}` },
      h('summary', {}, icon(errors > 0 ? 'cross' : warnings > 0 ? 'problem' : 'info'), h('span', {}, said), all.length > errors + warnings && (errors > 0 || warnings > 0) && h('span', { class: 'muted' }, `and ${all.length - (errors > 0 ? errors : warnings)} more`), icon('chevron')),
      h('ul', { class: 'findings-list' }, ...[...all].sort((a, b) => order[a.severity] - order[b.severity]).map((finding) => findingRow(this, finding, () => this.noteSlot))),
    );
    fold.open = open;
    // The slot is moved, not made anew: a preview that is open in it stays as it is.
    fold.append(this.noteSlot);
    set(this.notes, fold);
  }

  /** One tab. It is made once; what changes about it is changed in place. */
  private tab(part: WorkbenchPart): HTMLElement {
    const [name, sign] = PART_NAME[part];
    const badge = h('span', { class: 'wb-badge', hidden: true });
    const tab = button(name, { class: 'wb-tab', role: 'tab', id: `wb-tab-${part}`, 'aria-selected': 'false', 'aria-controls': 'wb-panel', tabindex: '-1' }, () => this.go(part), icon(sign), h('span', {}, name), badge);
    tab.addEventListener('keydown', (event) => {
      const at = WORKBENCH_PARTS.indexOf(part);
      const to = event.key === 'ArrowRight' ? at + 1 : event.key === 'ArrowLeft' ? at - 1 : event.key === 'Home' ? 0 : event.key === 'End' ? WORKBENCH_PARTS.length - 1 : undefined;
      const next = to === undefined ? undefined : WORKBENCH_PARTS[(to + WORKBENCH_PARTS.length) % WORKBENCH_PARTS.length];
      if (next !== undefined) {
        event.preventDefault();
        this.go(next);
        this.tabOf.get(next)?.tab.focus();
      }
    });
    this.tabOf.set(part, { tab, badge });
    return tab;
  }

  /** Marks the chosen tab and writes the counts. No element is made or taken away. */
  private drawTabs(): void {
    const counts = this.about?.counts;
    for (const [part, { tab, badge }] of this.tabOf) {
      const chosen = part === this.current;
      if (tab.getAttribute('aria-selected') !== String(chosen)) {
        tab.setAttribute('aria-selected', String(chosen));
        tab.setAttribute('tabindex', chosen ? '0' : '-1');
        if (chosen) {
          // In a narrow tab the row scrolls: the part one is in stays in sight.
          tab.scrollIntoView({ block: 'nearest', inline: 'nearest' });
        }
      }
      const words = part === 'versions' && counts !== undefined && counts.outdated > 0 ? `${counts.outdated} behind` : part === 'branches' ? differWords(this.differ) : '';
      if (badge.textContent !== words) {
        badge.textContent = words;
        badge.hidden = words === '';
        // The name of the tab is what is read out, so what the badge says goes into it.
        const said = part === 'branches' && words !== '' ? `${PART_NAME[part][0]}, ${words} from the server` : PART_NAME[part][0];
        tab.setAttribute('aria-label', said);
        tab.title = said;
      }
    }
  }
}

new Workbench();
