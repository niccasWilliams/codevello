// The workbench page: a head that says what repository this is, a few parts to choose
// between, and one place where GitLab is signed in to. Each part reads only while it is in
// sight; what changed elsewhere reaches it as "stale", and it looks again when shown.

import type { ActionRequest, GitlabStatus, Outcome, Overview, Place } from '../../shared/workbench';
import { type Intent, isPart, type ToWorkbench, WORKBENCH_PARTS, type WorkbenchPart, type WorkbenchState } from '../../shared/workbenchMessages';
import { gitlabStatus, overview as readOverview } from '../../shared/workbenchRead';
import { CERTAINTY_WORDS, plural } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set } from '../../webview/dom';
import { status } from '../../webview/parts';
import { BranchesPart } from './branches';
import { showChange } from './change';
import { EnvironmentPart } from './environment';
import { failureOf, keep, kept, post, read, settle } from './host';
import { MapPart } from './map';
import { PipelinePart } from './pipeline';
import { findingRow, type Part, type Shell } from './shell';
import { SignIn } from './signin';
import { VersionsPart } from './versions';

const PART_NAME: Readonly<Record<WorkbenchPart, readonly [string, IconName]>> = {
  map: ['Map', 'graph'],
  pipeline: ['Pipeline', 'stages'],
  branches: ['Branches', 'branch'],
  versions: ['Versions', 'tag'],
  environment: ['Environment', 'globe'],
};

const KIND_WORDS: Readonly<Record<Overview['kind'], string>> = {
  application: 'Application',
  library: 'Library',
  component: 'Components',
  infrastructure: 'Infrastructure',
  unknown: '',
};

const INTERNET_WORDS: Readonly<Record<'yes' | 'no' | 'proxy', string>> = { yes: 'Jobs reach the internet', no: 'No internet in jobs', proxy: 'Internet through a proxy' };

/** The part a change belongs to, so that it is shown where its result will be seen. */
function partOf(request: ActionRequest): WorkbenchPart {
  if (request.kind === 'repo.changeVersion' || request.kind === 'gitlab.replaceVersion') {
    return 'versions';
  }
  if (request.kind.startsWith('repo.')) {
    return 'environment';
  }
  return request.kind.startsWith('gitlab.') && request.kind !== 'gitlab.createMergeRequest' ? 'pipeline' : 'branches';
}

/** Why a read failed, where that means that what was shown before no longer holds. */
const GONE: ReadonlySet<string> = new Set(['unsupported', 'no_git', 'no_repository', 'untrusted', 'stopped']);

class Workbench implements Shell {
  private state: WorkbenchState | undefined;
  private about: Overview | undefined;
  private server: GitlabStatus | undefined;
  private current: WorkbenchPart = isPart(kept()['part']) ? (kept()['part'] as WorkbenchPart) : 'map';
  private visible = true;
  private waiting: { part?: WorkbenchPart; intent?: Intent } | undefined;
  private refreshing = false;
  private readonly parts: Readonly<Record<WorkbenchPart, Part>>;
  private readonly head = h('header', { class: 'wb-head' });
  private readonly notes = h('div', { class: 'wb-notes' });
  private readonly chats = h('div', { class: 'wb-chats' });
  private readonly tabs = h('div', { class: 'wb-tabs', role: 'tablist', 'aria-label': 'Parts of the workbench' });
  private readonly panel = h('main', { class: 'wb-panel', role: 'tabpanel', id: 'wb-panel', tabindex: '-1' });
  private readonly signin = new SignIn(
    () => this.server,
    (now) => {
      this.server = now;
      this.drawHead();
      this.staleAll();
    },
  );
  private readonly root = h('div', { class: 'wb' });

  constructor() {
    this.parts = {
      map: new MapPart(this),
      pipeline: new PipelinePart(this),
      branches: new BranchesPart(this),
      versions: new VersionsPart(this),
      environment: new EnvironmentPart(this, () => this.state?.path),
    };
    set(document.body, this.root);
    this.root.append(status('busy', 'Starting\u2026'));
    window.addEventListener('message', (event: MessageEvent<ToWorkbench>) => this.receive(event.data));
    post({ type: 'ready' });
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
    this.staleAll();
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

  signIn(): void {
    this.signin.open();
  }

  gitlab(): GitlabStatus | undefined {
    return this.server;
  }

  overview(): Overview | undefined {
    return this.about;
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
        const part = message.part ?? (intent === undefined ? undefined : intent.kind === 'change' ? partOf(intent.request) : intent.kind === 'changeVersion' ? 'versions' : 'branches');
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
        if (this.visible) {
          this.parts[this.current].show();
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
      this.chats.replaceChildren();
      return;
    }
    const held = this.chats.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset['chat'] : undefined;
    const waiting = chats.filter((chat) => chat.state === 'waiting').length;
    const said = chats.length === 1 ? 'A chat is at work on this repository' : `${chats.length} chats are at work on this repository`;
    set(
      this.chats,
      h('p', { class: 'wb-chats-said' }, icon('chat'), h('span', {}, waiting === 0 ? said : `${said}, ${waiting === chats.length && waiting > 1 ? 'all' : waiting} of them ${waiting === 1 ? 'waits' : 'wait'} for you`)),
      h(
        'ul',
        { class: 'wb-chat-list', 'aria-label': 'Chats at work on this repository' },
        ...chats.map((chat) => {
          const doing = chat.doing !== '' ? chat.doing : chat.commands > 0 ? `${plural(chat.commands, 'command')} in the background` : 'At work';
          const row = button(
            `Show the chat ${chat.title}: ${chat.state === 'waiting' ? 'waits for you, ' : ''}${doing}`,
            { class: `wb-chat ${chat.state}`, 'data-chat': chat.key },
            () => post({ type: 'showChat', key: chat.key }),
            icon(chat.state === 'waiting' ? 'problem' : 'chat'),
            h('span', { class: 'wb-chat-title' }, exact(chat.title)),
            h('span', { class: 'wb-chat-doing' }, chat.state === 'waiting' && 'Waits for you: ', exact(doing)),
          );
          return h('li', {}, row);
        }),
      ),
    );
    if (held !== undefined) {
      [...this.chats.querySelectorAll<HTMLElement>('button')].find((entry) => entry.dataset['chat'] === held)?.focus();
    }
  }

  private staleAll(): void {
    if (this.state?.usable !== true) {
      return;
    }
    void this.refresh();
    for (const part of WORKBENCH_PARTS) {
      this.parts[part].stale();
    }
  }

  /** Reads what the head shows. Both are quick and neither is needed for the parts to work. */
  private async refresh(): Promise<void> {
    if (this.refreshing) {
      return;
    }
    this.refreshing = true;
    // A read that only took too long keeps what was known; one that says there is nothing to
    // know here, or that the program cannot say, takes the old facts off the page.
    const gone = (error: unknown): null | undefined => (GONE.has(failureOf(error).reason) ? null : undefined);
    const [about, server] = await Promise.all([read('repo/overview').then(readOverview, gone), read('gitlab/status').then(gitlabStatus, gone)]);
    this.refreshing = false;
    this.about = about === null ? undefined : (about ?? this.about);
    this.server = server === null ? undefined : (server ?? this.server);
    this.drawHead();
    this.drawTabs();
    this.signin.refresh();
  }

  // ----- the frame -----

  private drawHead(): void {
    const about = this.about;
    const server = this.server;
    const internet = about?.environment.rules.internet;
    const kind = about === undefined ? '' : KIND_WORDS[about.kind];
    const chip = button(
      server?.host === undefined ? 'GitLab: no server' : server.signedIn ? `GitLab: signed in to ${server.host}${server.user === undefined ? '' : ` as ${server.user}`}` : `GitLab: sign in to ${server.host}`,
      { class: `wb-gitlab${server?.signedIn === true ? ' in' : ''}`, 'aria-expanded': String(this.signin.isOpen) },
      () => {
        if (this.signin.isOpen) {
          this.signin.close();
        } else {
          this.signin.open();
        }
        chip.setAttribute('aria-expanded', String(this.signin.isOpen));
      },
      icon(server?.signedIn === true ? 'check' : 'key'),
      h('span', {}, server?.host === undefined ? 'No GitLab server' : server.signedIn ? exact(server.user ?? server.host) : 'Sign in to GitLab'),
    );
    set(this.head, 
      h(
        'div',
        { class: 'wb-title' },
        h('h1', {}, icon('repo'), h('span', {}, exact(about?.project ?? about?.name ?? this.state?.folder ?? ''))),
        h(
          'p',
          { class: 'wb-facts' },
          kind !== '' && about !== undefined && h('span', { class: `certainty ${about.kindCertainty}`, title: CERTAINTY_WORDS[about.kindCertainty] }, about.kindCertainty === 'guessed' ? `${kind}, a guess` : kind),
          about?.version !== undefined && h('span', { class: 'wb-fact' }, icon('tag'), h('code', {}, exact(about.version))),
          internet !== undefined && h('span', { class: 'wb-fact' }, icon(internet === 'yes' ? 'globe' : 'noEntry'), INTERNET_WORDS[internet]),
          about !== undefined && about.counts.users > 0 && h('span', { class: 'wb-fact' }, icon('user'), `used by ${plural(about.counts.users, 'repository', 'repositories')} here`),
        ),
      ),
      h('div', { class: 'wb-side' }, server !== undefined && chip, button('Look again', { class: 'icon-btn', title: 'Read everything again' }, () => this.staleAll(), icon('refresh'))),
    );
    this.drawNotes();
  }

  /** What needs a look in the repository as a whole, folded away until asked for. */
  private drawNotes(): void {
    const all = this.about?.findings ?? [];
    if (all.length === 0) {
      this.notes.replaceChildren();
      return;
    }
    const open = this.notes.querySelector('details')?.open === true;
    const errors = all.filter((finding) => finding.severity === 'error').length;
    const warnings = all.filter((finding) => finding.severity === 'warning').length;
    const slot = h('div', { class: 'change-slot' });
    const said = errors > 0 ? `${plural(errors, 'thing')} will fail` : warnings > 0 ? `${plural(warnings, 'thing')} worth a look` : `${plural(all.length, 'thing')} good to know`;
    const order = { error: 0, warning: 1, note: 2 } as const;
    const fold = h(
      'details',
      { class: `wb-findings ${errors > 0 ? 'err' : warnings > 0 ? 'warn' : 'info'}` },
      h('summary', {}, icon(errors > 0 ? 'cross' : warnings > 0 ? 'problem' : 'info'), h('span', {}, said), all.length > errors + warnings && (errors > 0 || warnings > 0) && h('span', { class: 'muted' }, `and ${all.length - (errors > 0 ? errors : warnings)} more`), icon('chevron')),
      h('ul', { class: 'findings-list' }, ...[...all].sort((a, b) => order[a.severity] - order[b.severity]).map((finding) => findingRow(this, finding, () => slot))),
      slot,
    );
    fold.open = open;
    set(this.notes, fold);
  }

  private drawTabs(): void {
    const counts = this.about?.counts;
    const held = this.tabs.contains(document.activeElement);
    set(this.tabs, 
      ...WORKBENCH_PARTS.map((part) => {
        const [name, sign] = PART_NAME[part];
        const chosen = part === this.current;
        const badge = part === 'versions' && counts !== undefined && counts.outdated > 0 ? `${counts.outdated} behind` : undefined;
        const tab = button(name, { class: 'wb-tab', role: 'tab', id: `wb-tab-${part}`, 'aria-selected': String(chosen), 'aria-controls': 'wb-panel', tabindex: chosen ? '0' : '-1' }, () => this.go(part), icon(sign), h('span', {}, name), badge !== undefined && h('span', { class: 'wb-badge' }, badge));
        tab.addEventListener('keydown', (event) => {
          const at = WORKBENCH_PARTS.indexOf(part);
          const to = event.key === 'ArrowRight' ? at + 1 : event.key === 'ArrowLeft' ? at - 1 : event.key === 'Home' ? 0 : event.key === 'End' ? WORKBENCH_PARTS.length - 1 : undefined;
          const next = to === undefined ? undefined : WORKBENCH_PARTS[(to + WORKBENCH_PARTS.length) % WORKBENCH_PARTS.length];
          if (next !== undefined) {
            event.preventDefault();
            this.go(next);
            document.getElementById(`wb-tab-${next}`)?.focus();
          }
        });
        return tab;
      }),
    );
    if (held) {
      document.getElementById(`wb-tab-${this.current}`)?.focus();
    }
  }
}

new Workbench();
