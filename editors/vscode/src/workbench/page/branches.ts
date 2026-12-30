// Branches: the path this repository takes to its main branch, where the branch one is on
// has arrived on it, and the next sensible step. A new branch gets its name from the pattern
// of the repository, and one sees the whole name while typing the part that is one's own.

import { laneOf } from '../../shared/branchLane';
import type { ActionRequest, Branch, GitStatus, MergeRequest, ProtectedRefs, StrategyAnswer, SyncAnswer } from '../../shared/workbench';
import type { Intent } from '../../shared/workbenchMessages';
import { branches as readBranches, gitStatus, mergeRequests as readRequests, protectedRefs, strategyAnswer } from '../../shared/workbenchRead';
import { apartWords, branchName, nameParts, namePiece, ORIGIN_WORDS, planProgress, plural, since } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, worded, set } from '../../webview/dom';
import { field, input, segmented, status as statusLine, toggle } from '../../webview/parts';
import { Asks, calledOff, failureOf } from './host';
import { laneLegend, laneOfBranch } from './lane';
import { Planner } from './plan';
import { Drawn, nothing, type Part, reading, runState, type Shell, tag, unread } from './shell';
import { SyncView } from './sync';

type Form = 'branch' | 'request' | 'tag';

type Tone = 'ok' | 'warn' | 'err' | 'info';

/** The sign of a state and what a screen reader says for it, as in the other parts. */
const TONE: Readonly<Record<Tone, readonly [IconName, string]>> = {
  ok: ['check', 'All right'],
  warn: ['problem', 'Worth a look'],
  err: ['cross', 'Needs you'],
  info: ['info', 'Good to know'],
};

const ABOUT = 'Where your work stands, and how it gets from your branch to the main branch.';

type Child = Node | string | false | undefined;

/** A group of the part: a heading one can find, and a number where one helps. */
function group(title: string, amount: number | undefined, ...children: Child[]): HTMLElement {
  return h('section', { class: 'block tab-group' }, h('h3', {}, title, amount !== undefined && h('span', { class: 'tab-count' }, String(amount))), ...children);
}

/** The newest versions stand here. All of them are in the part of their own. */
const SHOWN_VERSIONS = 5;

const FIELD_LABEL: Readonly<Record<string, string>> = {
  text: 'What it is about',
  ticket: 'Ticket',
  kind: 'Kind',
};

const STATION: Readonly<Record<GitStatus['stages'][number]['state'], readonly [IconName | undefined, string]>> = {
  arrived: ['check', 'Everything of this branch is here'],
  partly: [undefined, 'Partly here'],
  missing: [undefined, 'Not here yet'],
  noBranch: ['cross', 'This branch does not exist'],
};

/** What protection means for somebody about to push or merge, in a sentence. */
export function lockWords(branch: ProtectedRefs['branches'][number]): string {
  const nobody = (who: string): boolean => /^no ?(one|body)$/i.test(who);
  const push = branch.push === undefined ? '' : nobody(branch.push) ? 'Nobody pushes here directly.' : `Pushing: ${branch.push}.`;
  const merge = branch.merge === undefined ? '' : nobody(branch.merge) ? 'Nobody merges into it.' : `Merging: ${branch.merge}.`;
  return ['Protected.', push, merge, branch.forcePush ? '' : 'Its history cannot be rewritten.'].filter((part) => part !== '').join(' ');
}

/** The same at a glance: the one rule that decides how work gets onto the branch. */
export function lockShort(branch: ProtectedRefs['branches'][number]): string {
  if (branch.push === undefined) {
    return 'Protected';
  }
  return /^no ?(one|body)$/i.test(branch.push) ? 'Protected: by merge request only' : `Protected: ${branch.push} push`;
}

/** The version after `latest`, one step up in the place asked for. Empty where that cannot be told. */
export function nextVersion(latest: string | undefined, step: 'patch' | 'minor' | 'major'): string {
  if (latest === undefined || latest === '') {
    return '0.1.0';
  }
  const found = /^(\D*)(\d+)\.(\d+)\.(\d+)$/.exec(latest);
  if (found === null) {
    return '';
  }
  const [prefix, major, minor, patch] = [found[1] ?? '', Number(found[2]), Number(found[3]), Number(found[4])];
  return step === 'major' ? `${prefix}${major + 1}.0.0` : step === 'minor' ? `${prefix}${major}.${minor + 1}.0` : `${prefix}${major}.${minor}.${patch + 1}`;
}

export class BranchesPart implements Part {
  readonly element = h('div', { class: 'part branches-part' });
  private status: GitStatus | undefined;
  private strategy: StrategyAnswer | undefined;
  private branches: readonly Branch[] = [];
  private refs: ProtectedRefs | undefined;
  private requests: readonly MergeRequest[] | undefined;
  /** Whether this repository has Terraform: its merge requests then lead to what they would change. */
  private hasTerraform = false;
  private form: Form | undefined;
  /** What a hint of the program asked for, when it opened the form for a new branch. */
  private asked: { from?: string; takeChanges?: boolean } = {};
  private old = true;
  private visible = false;
  private seq = 0;
  private readonly drawn = new Drawn();
  private wanted: Intent | undefined;
  private readonly forms = h('div', { class: 'branch-forms' });
  private readonly slot = h('div', { class: 'change-slot' });
  private readonly body = h('div', { class: 'branch-body' });

  private readonly asks = new Asks();
  /** What is not the same here and on the server. It asks and draws by itself, and holds nothing up. */
  private readonly sync: SyncView;
  /** The same comparison, for the pictures of the branches. They are drawn without it and again with it. */
  private synced: SyncAnswer | undefined;
  private readonly syncDrawn = new Drawn();
  /** The plan for another way of working: a page of its own within this part. */
  private readonly planner: Planner;
  private planOpen = false;

  constructor(private readonly shell: Shell) {
    this.sync = new SyncView(shell, (request, slot) => this.shell.change(request, slot));
    this.planner = new Planner(
      shell,
      () => {
        if (!this.planOpen && this.status !== undefined) {
          this.draw(false);
        }
      },
      () => this.showPlan(false),
    );
  }

  show(): void {
    this.visible = true;
    if (this.status === undefined || this.old) {
      void this.load();
    } else {
      this.planner.refresh();
    }
  }

  hide(): void {
    this.visible = false;
    this.leave();
    this.planner.leave();
  }

  private showPlan(open: boolean): void {
    this.planOpen = open;
    if (open) {
      this.planner.draw();
      this.planner.refresh();
    }
    this.draw(true);
    if (open) {
      this.planner.element.querySelector<HTMLElement>('.plan-back')?.focus();
      // The plan is a page of its own: it starts at its top, wherever the button was.
      this.element.closest('.wb-panel')?.scrollTo(0, 0);
    } else {
      this.body.querySelector<HTMLElement>('[data-plan="open"]')?.focus();
    }
  }

  /** Nobody looks any more: what is still asked is called off, and asked again when shown. */
  private leave(): void {
    if (this.asks.size > 0) {
      this.seq += 1;
      this.old = true;
      this.asks.drop();
    }
  }

  stale(): void {
    this.old = true;
    this.planner.stale();
    if (this.visible) {
      void this.load();
    }
  }

  intent(intent: Intent): void {
    this.wanted = intent;
    if (this.status !== undefined) {
      this.follow();
    }
  }

  private follow(): void {
    const intent = this.wanted;
    this.wanted = undefined;
    if (intent === undefined) {
      return;
    }
    // What is asked for from outside is shown on the page of the branches, not behind the plan.
    if (this.planOpen) {
      this.showPlan(false);
    }
    if (intent.kind === 'newBranch') {
      this.asked = { ...(intent.from === undefined ? {} : { from: intent.from }), ...(intent.takeChanges === undefined ? {} : { takeChanges: intent.takeChanges }) };
      this.openForm('branch');
    } else if (intent.kind === 'mergeRequest') {
      this.openForm('request');
    } else if (intent.kind === 'newTag') {
      this.openForm('tag');
    } else if (intent.kind === 'change') {
      this.shell.change(intent.request, this.slot);
    }
  }

  /**
   * The head, built as in the parts Template and Environment: the name nobody can miss, one
   * line about the part, the state in one sentence, and at most one thing to do. Without a
   * status only the name stands: nothing is said that was not read.
   */
  private head(status?: GitStatus): HTMLElement {
    return h(
      'header',
      { class: 'tab-head' },
      h('div', { class: 'tab-name' }, h('h2', {}, 'Branches'), h('p', { class: 'muted' }, ABOUT)),
      status !== undefined && this.said(status),
      h('div', { class: 'tab-main' }, ...(status === undefined ? [] : this.main(status))),
    );
  }

  /** Where one is, in one sentence, and how the files stand. A screen reader says it when it changes. */
  private said(status: GitStatus): HTMLElement {
    const { staged, unstaged, untracked, conflicted } = status.changes;
    const changed = staged + unstaged;
    const open = [changed > 0 ? plural(changed, 'changed file') : '', untracked > 0 ? plural(untracked, 'new file') : ''].filter((part) => part !== '');
    const tone: Tone = conflicted > 0 ? 'err' : status.underway !== undefined ? 'warn' : status.next.length === 0 ? 'ok' : 'info';
    const files = open.length === 0 ? 'No file is changed since your last commit.' : `${open.join(' and ')} not committed yet.`;
    return h(
      'div',
      { class: `tab-said ${tone}`, role: 'status' },
      icon(TONE[tone][0]),
      h(
        'p',
        {},
        h('span', { class: 'visually-hidden' }, `${TONE[tone][1]}: `),
        h('strong', {}, ...(status.branch === undefined ? ['You are on no branch: a single commit is checked out.'] : ['You are on ', h('code', { title: status.branch }, exact(status.branch)), '.'])),
        h('span', { class: 'tab-said-more' }, ' ', status.next.length === 0 && conflicted === 0 && status.underway === undefined ? `${files} Nothing is waiting to be done here.` : files),
      ),
    );
  }

  /**
   * The one thing to do next, with the only button of the part that stands out. What was
   * begun and not ended comes before it, because nothing else goes on until that is settled.
   */
  private main(status: GitStatus): (HTMLElement | false)[] {
    const underway: Readonly<Record<NonNullable<GitStatus['underway']>, string>> = { merge: 'A merge', rebase: 'An update of this branch', cherryPick: 'Taking over a single commit', revert: 'Undoing a commit', bisect: 'A search for a commit' };
    const first = status.next[0];
    return [
      status.underway !== undefined && h('div', { class: 'working-line' }, statusLine('warn', `${underway[status.underway]} was begun and not ended.`), button('Go Back to Before', { class: 'secondary small' }, () => this.change({ kind: 'git.abort' }))),
      status.changes.conflicted > 0 && statusLine('err', `${plural(status.changes.conflicted, 'file')} with conflicts to resolve in the editor.`),
      first !== undefined &&
        h('div', { class: 'branch-next' }, button(first.label, { class: 'primary' }, () => this.change(first.action)), h('p', { class: 'muted' }, h('span', { class: 'branch-next-what' }, ...worded(first.text)), first.why !== '' && ' ', ...(first.why === '' ? [] : worded(first.why)))),
    ];
  }

  /** What can be begun from here. None of it stands out: the next step is above. */
  private starts(): HTMLElement {
    const act = (label: string, form: Form, sign: IconName): HTMLButtonElement =>
      button(
        label,
        { class: 'secondary with-icon', 'aria-expanded': String(this.form === form) },
        () => {
          this.asked = {};
          this.openForm(this.form === form ? undefined : form);
        },
        icon(sign),
        label,
      );
    return h('div', { class: 'branch-starts', role: 'group', 'aria-label': 'Begin something new' }, h('span', { class: 'muted' }, 'Begin:'), act('New Branch', 'branch', 'branch'), act('Merge Request', 'request', 'merge'), act('New Version', 'tag', 'tag'));
  }

  private async load(): Promise<void> {
    const seq = ++this.seq;
    this.old = false;
    // The plan is read beside the rest and holds nothing up: it says by itself when it is there.
    this.planner.refresh();
    this.sync.refresh();
    this.shell.sync().then(
      (sync) => this.compared(seq, sync),
      () => this.compared(seq, undefined),
    );
    if (this.status === undefined && !this.planOpen) {
      set(this.element, this.head(), reading('the branches'));
    }
    try {
      const status = gitStatus(await this.asks.read('git/status'));
      // What the server adds is welcome and never needed: without it the rest is shown.
      const [strategy, list, refs, requests, hasTerraform] = await Promise.all([
        this.asks.read('git/strategy').then(strategyAnswer, () => undefined),
        this.asks.read('git/branches').then(readBranches, () => []),
        this.asks.read('gitlab/refs').then(protectedRefs, () => undefined),
        this.asks.read('gitlab/mergeRequests').then(readRequests, () => undefined),
        this.shell.terraform().then((terraform) => terraform.modules.length > 0, () => false),
      ]);
      if (seq !== this.seq) {
        return;
      }
      // The same facts again: every row and button stays the one it was.
      if (this.drawn.changed(status, strategy, list, refs, requests, hasTerraform, this.shell.gitlab())) {
        [this.status, this.strategy, this.branches, this.refs, this.requests] = [status, strategy, list, refs, requests];
        this.hasTerraform = hasTerraform;
        // A form that is being filled in is left alone: only what is around it is drawn anew.
        this.draw(this.form === undefined);
      }
      this.follow();
    } catch (error) {
      if (calledOff(error)) {
        // Called off, by leaving or by the editor: nothing is said, and it is asked again when shown.
        this.old = true;
      } else if (seq === this.seq) {
        this.status = undefined;
        this.planOpen = false;
        this.drawn.forget();
        set(this.element, this.head(), unread(this.shell, failureOf(error), () => void this.load(), 'branches'));
      }
    }
  }

  /** What the server has came in, or did not: the pictures of the branches are drawn with it. */
  private compared(seq: number, sync: SyncAnswer | undefined): void {
    if (seq !== this.seq || !this.syncDrawn.changed(sync)) {
      return;
    }
    this.synced = sync;
    if (this.status !== undefined && !this.planOpen) {
      this.draw(false);
    }
  }

  private openForm(form: Form | undefined): void {
    this.form = form;
    this.draw(true);
    if (form !== undefined) {
      this.forms.querySelector<HTMLElement>('input, [role="radio"][aria-checked="true"]')?.focus();
      this.forms.scrollIntoView({ block: 'nearest' });
    }
  }

  private lock(name: string): ProtectedRefs['branches'][number] | undefined {
    return this.refs?.branches.find((branch) => branch.name === name && branch.protected);
  }

  private change(request: ActionRequest): void {
    // The form a change was asked from has done its part once the change is made.
    this.shell.change(request, this.slot, () => {
      if (this.form !== undefined) {
        this.form = undefined;
        set(this.forms);
      }
    });
  }

  // ----- where the branch stands -----

  private path(status: GitStatus): HTMLElement {
    const base = status.base;
    const upstream = status.upstream;
    const onStage = status.stages.some((stage) => stage.branch === status.branch);
    const toPush = upstream === undefined ? '' : [upstream.ahead > 0 ? `${plural(upstream.ahead, 'commit')} not on the server yet` : '', upstream.behind > 0 ? `${plural(upstream.behind, 'commit')} on the server that are not here` : ''].filter((part) => part !== '').join(', ');
    const you = h(
      'li',
      { class: 'path-you' },
      h('span', { class: 'path-dot you' }),
      h(
        'div',
        { class: 'path-text' },
        h('span', { class: 'path-kicker' }, 'You are here'),
        h('code', { class: 'path-name', title: status.branch ?? '' }, exact(status.branch ?? 'No branch: a single commit is checked out')),
        base !== undefined && h('span', { class: 'muted' }, apartWords(base.ahead, base.behind, base.name)),
        base?.conflicts === 'likely' && h('span', { class: 'state warn' }, icon('problem'), h('span', {}, `Merging into ${base.name} would conflict`)),
        upstream === undefined
          ? status.branch !== undefined && h('span', { class: 'muted' }, 'Only on this machine so far')
          : upstream.gone
            ? h('span', { class: 'state warn' }, icon('problem'), h('span', {}, 'Its branch on the server is gone'))
            : toPush !== '' && h('span', { class: 'muted' }, toPush),
      ),
    );
    const stations = status.stages.map((stage) => {
      const [sign, words] = STATION[stage.state];
      const lock = this.lock(stage.branch);
      const here = stage.branch === status.branch;
      const said = here ? 'You are here' : stage.missing > 0 && stage.state !== 'noBranch' ? `${plural(stage.missing, 'commit')} of yours not here yet` : words;
      return h(
        'li',
        { class: `station ${stage.state}${here ? ' current' : ''}` },
        h('span', { class: `path-dot ${here ? 'you' : stage.state}` }, !here && sign !== undefined && icon(sign)),
        h(
          'div',
          { class: 'path-text' },
          h('span', { class: 'station-name' }, h('code', {}, exact(stage.branch)), stage.branch === status.defaultBranch && tag('default')),
          h('span', { class: 'muted' }, said),
          // The whole rule is a pointer away, and is read out in full.
          lock !== undefined && h('span', { class: 'lock-words', title: lockWords(lock) }, icon('lock'), h('span', { 'aria-hidden': 'true' }, lockShort(lock)), h('span', { class: 'visually-hidden' }, lockWords(lock))),
        ),
      );
    });
    return h('ol', { class: 'path', 'aria-label': 'The way to the main branch' }, ...(onStage ? [] : [you]), ...stations);
  }

  /** What comes after the next step. None of it stands out: one thing at a time. */
  private then(status: GitStatus): HTMLElement | false {
    const later = status.next.slice(1);
    if (later.length === 0) {
      return false;
    }
    return h(
      'ol',
      { class: 'next-steps then-steps', 'aria-label': 'What comes after that' },
      ...later.map((step) => h('li', {}, h('div', { class: 'next-text' }, h('span', {}, h('span', { class: 'muted' }, 'Then: '), ...worded(step.text)), step.why !== '' && h('span', { class: 'muted' }, ...worded(step.why))), button(step.label, { class: 'secondary small' }, () => this.change(step.action)))),
    );
  }

  /** When this machine last heard from the server, and the way to ask it now. */
  private fetched(status: GitStatus): HTMLElement {
    const about = 'Fetching asks the server for what is new. It changes none of your files and none of your branches.';
    return h(
      'div',
      { class: 'working-line muted fetched' },
      h('span', {}, status.lastFetch === undefined ? 'Nothing was fetched from the server yet.' : `Last fetched from the server ${since(status.lastFetch, Date.now())}.`),
      button('Fetch', { class: 'link', title: about }, () => this.change({ kind: 'git.fetch' })),
      h('span', { class: 'visually-hidden' }, about),
    );
  }

  // ----- the forms -----

  private branchForm(status: GitStatus, strategy: StrategyAnswer | undefined): HTMLElement {
    const names = strategy?.strategy.names ?? [];
    const start = strategy?.strategy.startFrom;
    const from = this.asked.from ?? (start === undefined || start === '' ? (status.defaultBranch ?? 'main') : start);
    const taken = this.branches.map((branch) => branch.name);
    const { staged, unstaged, untracked } = status.changes;
    const uncommitted = staged + unstaged + untracked;
    let take = this.asked.takeChanges ?? true;
    let chosen = names[0];
    const values: Record<string, string> = {};
    const fields = h('div', { class: 'fields' });
    const shown = h('code', { class: 'name-preview', 'aria-live': 'polite' });
    const problem = h('p', { class: 'muted name-problem', id: 'new-branch-problem' });
    const template = (): string => chosen?.template ?? '{text}';
    const built = (): ReturnType<typeof branchName> => branchName(template(), values, taken, ['user']);
    const go = button('Create Branch', { class: 'primary', 'aria-describedby': 'new-branch-problem' }, () => {
      if (built().problem !== '') {
        return;
      }
      const { text = '', ...others } = values;
      // The program makes the name itself, from the same words: what is shown here is a look ahead.
      this.change({ kind: 'git.newBranch', text, ...(chosen === undefined ? {} : { template: chosen.template }), from, ...(Object.keys(others).length > 0 ? { values: others } : {}), ...(uncommitted > 0 ? { takeChanges: take } : {}) });
    });
    const update = (): void => {
      const now = built();
      set(shown, 
        ...nameParts(template()).map((part) => {
          if ('fixed' in part) {
            return h('span', { class: 'fixed' }, part.fixed);
          }
          const typed = namePiece(values[part.field] ?? '');
          return typed === '' ? h('span', { class: 'open' }, part.field === 'user' ? 'your name' : part.field) : h('span', { class: 'typed' }, typed);
        }),
      );
      problem.textContent = now.problem;
      go.disabled = now.problem !== '';
    };
    const drawFields = (): void => {
      set(fields, 
        ...nameParts(template())
          .filter((part): part is { field: string } => 'field' in part && part.field !== 'user')
          .map((part) => {
            const control = input(values[part.field] ?? '', { placeholder: part.field === 'ticket' ? 'SHOP-431' : part.field === 'text' ? 'retry failed payments' : '' });
            control.addEventListener('input', () => {
              values[part.field] = control.value;
              update();
            });
            control.addEventListener('keydown', (event) => {
              if (event.key === 'Enter' && !go.disabled) {
                go.click();
              }
            });
            return field(FIELD_LABEL[part.field] ?? part.field.replace(/^./, (first) => first.toUpperCase()), control);
          }),
      );
      update();
    };
    drawFields();
    return h(
      'section',
      { class: 'branch-form', 'aria-label': 'New branch' },
      h('h3', {}, 'New branch'),
      names.length > 1 &&
        field(
          'Kind',
          segmented('Kind of branch', names.map((name) => ({ value: name.template, name: name.label })), template(), (value) => {
            chosen = names.find((name) => name.template === value) ?? chosen;
            drawFields();
          }),
        ),
      fields,
      h('div', { class: 'name-line' }, h('span', { class: 'field-label' }, 'It will be called'), shown),
      template().includes('{user}') && h('p', { class: 'muted' }, 'Your name comes from what Git knows about you.'),
      h('p', { class: 'muted' }, 'Starts ', ...(from === 'HEAD' ? ['from where you stand now'] : ['from ', h('code', {}, exact(from))]), names.length === 0 ? '.' : ', named the way this repository names its branches.'),
      uncommitted > 0 &&
        field(
          `Take your ${plural(uncommitted, 'uncommitted file')} along`,
          toggle(take, 'Take uncommitted changes along', (on) => {
            take = on;
          }),
          'Switched off, they are put into the stash and stay there until you take them out.',
        ),
      problem,
      h('div', { class: 'form-actions' }, go, button('Cancel', { class: 'quiet' }, () => this.openForm(undefined))),
    );
  }

  /** Through the server where the token may, in the browser otherwise. One button, never both. */
  private requestKind(): 'gitlab.createMergeRequest' | 'git.openMergeRequest' {
    const gitlab = this.shell.gitlab();
    const may = gitlab?.signedIn === true && gitlab.features.some((feature) => feature.id === 'createMergeRequest' && feature.available);
    return may ? 'gitlab.createMergeRequest' : 'git.openMergeRequest';
  }

  private requestForm(status: GitStatus, strategy: StrategyAnswer | undefined): HTMLElement {
    const stages = strategy?.strategy.stages ?? [];
    const targets = [...new Set([status.base?.name, ...stages, status.defaultBranch].filter((name): name is string => name !== undefined && name !== status.branch))];
    let to = targets[0] ?? '';
    const from = status.branch ?? '';
    const kind = this.requestKind();
    const open = this.requests?.find((request) => request.from === from);
    const note = h('p', { class: 'muted request-note' });
    const say = (): void => {
      const found = this.lock(to);
      set(note, 'From ', h('code', {}, exact(from)), ' into ', h('code', {}, exact(to)), '. ', ...(found === undefined ? [] : [h('span', { class: 'lock-words' }, icon('lock'), h('span', {}, lockWords(found)))]));
    };
    say();
    return h(
      'section',
      { class: 'branch-form', 'aria-label': 'Merge request' },
      h('h3', {}, 'Merge request'),
      open !== undefined &&
        h('div', { class: 'working-line' }, statusLine('info', `This branch already has one: !${open.number} into ${open.to}.`), open.url !== '' && button('Open in GitLab', { class: 'link with-icon' }, () => this.shell.openUrl(open.url), 'Open in GitLab', icon('external'))),
      targets.length === 0
        ? statusLine('info', 'There is no other branch to merge into yet.')
        : field(
            'Into',
            segmented('Target branch', targets.map((name) => ({ value: name, name })), to, (value) => {
              to = value;
              say();
            }),
            'The first one is where this branch goes next on the way of this repository.',
          ),
      note,
      kind === 'git.openMergeRequest' && h('p', { class: 'muted' }, 'Opens the page of the server with both branches filled in. Signed in with a token that may act, it is created from here.'),
      h('div', { class: 'form-actions' }, button(kind === 'git.openMergeRequest' ? 'Open the Page for It' : 'Create Merge Request', { class: 'primary', disabled: targets.length === 0 || from === '' }, () => this.change({ kind, from, to })), button('Cancel', { class: 'quiet' }, () => this.openForm(undefined))),
    );
  }

  private tagForm(strategy: StrategyAnswer | undefined): HTMLElement {
    const latest = this.refs?.tags[0]?.name ?? this.shell.overview()?.version;
    const on = strategy?.strategy.versions.branch ?? this.status?.defaultBranch ?? 'main';
    const name = input(nextVersion(latest, 'patch'), { 'aria-label': 'Version' });
    const go = button('Create Version', { class: 'primary' }, () => this.change({ kind: 'git.newTag', name: name.value.trim(), on }));
    const check = (): void => {
      go.disabled = name.value.trim() === '';
    };
    name.addEventListener('input', check);
    check();
    const steps = [
      { value: 'patch', name: 'A fix', description: 'Nothing new, nothing breaks' },
      { value: 'minor', name: 'Something new', description: 'What worked before still does' },
      { value: 'major', name: 'Something breaks', description: 'Who uses it has to change something' },
    ];
    return h(
      'section',
      { class: 'branch-form', 'aria-label': 'New version' },
      h('h3', {}, 'New version'),
      strategy?.strategy.versions.from === 'none' && statusLine('info', 'Nothing in this repository is published from a tag, as far as Codevello can tell. A tag is still a name for a commit.'),
      latest !== undefined &&
        nextVersion(latest, 'patch') !== '' &&
        field(
          'How big is the change',
          segmented('Step', steps, 'patch', (value) => {
            name.value = nextVersion(latest, value === 'major' ? 'major' : value === 'minor' ? 'minor' : 'patch');
            check();
          }),
          `The newest version is ${latest}.`,
        ),
      field('Version', name, ['A tag on ', h('code', {}, exact(on)), '. If the pipeline publishes from tags, this starts it.']),
      h('div', { class: 'form-actions' }, go, button('Cancel', { class: 'quiet' }, () => this.openForm(undefined))),
    );
  }

  // ----- the lists -----

  private branchRow(branch: Branch, status: GitStatus, onWay: boolean): HTMLElement {
    const lock = this.lock(branch.name);
    const ways: HTMLElement[] = [];
    const way = (label: string, said: string, about: string, request: ActionRequest): HTMLElement => {
      const made = button(said, { class: 'link' }, () => this.change(request), label);
      // The name of the button says what it is for, the pointer what it does.
      made.title = about;
      return made;
    };
    if (branch.current) {
      if (branch.behind > 0) {
        ways.push(way('Update', `Update ${branch.name}`, `Takes what is new in ${branch.against ?? 'the branch it started from'} into this branch. Shown first.`, { kind: 'git.updateBranch' }));
      }
      if (!branch.remote || (status.upstream?.ahead ?? 0) > 0) {
        ways.push(way('Push', `Push ${branch.name}`, 'Sends your commits to the server. Shown first.', { kind: 'git.push' }));
      }
    } else {
      ways.push(way('Switch', `Switch to ${branch.name}`, 'Work on this branch from now on: your files become what it has. Shown first.', { kind: 'git.switchBranch', name: branch.name }));
      if (branch.merged && branch.local && lock === undefined) {
        ways.push(way('Delete', `Delete ${branch.name} on this machine`, 'Deletes the branch on this machine. A copy is kept. Shown first.', { kind: 'git.deleteBranch', name: branch.name }));
      }
    }
    const facts = [branch.lastCommit === '' ? '' : since(branch.lastCommit, Date.now()), branch.author ?? ''].filter((part) => part !== '');
    return h(
      'li',
      { class: `row branch-row${branch.current ? ' current' : ''}` },
      h(
        'div',
        { class: 'row-main' },
        h('div', { class: 'row-title' }, icon('branch'), h('code', { class: 'row-name', title: branch.name }, exact(branch.name)), branch.current && tag('you are here', 'check'), branch.merged && !branch.current && branch.against !== branch.name && tag('merged'), lock !== undefined && onWay && tag('protected', 'lock')),
        h('div', { class: 'row-facts muted' }, facts.join(' \u00b7 ')),
        // A stage has its rule written out on the way above; here the word is enough.
        lock !== undefined && !onWay && h('div', { class: 'lock-words' }, icon('lock'), h('span', {}, lockWords(lock))),
      ),
      laneOfBranch(laneOf(branch, this.synced)),
      h('div', { class: 'row-ways' }, ...ways),
    );
  }

  /** The words of this part, for somebody who does not use them every day. Folded away. */
  private glossary(): HTMLElement {
    const word = (name: string, means: string): HTMLElement => h('div', {}, h('dt', {}, name), h('dd', {}, means));
    return h(
      'details',
      { class: 'glossary' },
      h('summary', {}, icon('chevron'), h('span', {}, 'What the words here mean')),
      h(
        'dl',
        {},
        word('Commit', 'A saved step of your work, with a line that says what it was.'),
        word('Push', 'Sends your commits to the server, where others can get them.'),
        word('Fetch', 'Asks the server what is new. Your files and branches stay as they are.'),
        word('Update', 'Takes the new commits of another branch into yours.'),
        word('Merge request', 'Asks on the server to take your branch into another one, so that others can look first.'),
        word('Protected', 'The server decides who may change this branch or tag.'),
        word('Tag', 'A lasting name for one commit, such as a version number.'),
      ),
    );
  }

  private draw(forms: boolean): void {
    const status = this.status;
    if (status === undefined) {
      return;
    }
    const strategy = this.strategy;
    if (forms) {
      set(this.forms, ...(this.form === 'branch' ? [this.branchForm(status, strategy)] : this.form === 'request' ? [this.requestForm(status, strategy)] : this.form === 'tag' ? [this.tagForm(strategy)] : []));
    }
    const requests = this.requests;
    const refs = this.refs;
    const tags = refs?.tags ?? [];
    const guessed = strategy?.origin === 'guessed';
    const against = this.branches.find((branch) => branch.against !== undefined)?.against;
    const signedIn = this.shell.gitlab()?.signedIn === true;
    if (this.planOpen) {
      // The plan draws itself. It is put in place once and then left alone, so that the keys
      // and what is being read stay where they are when something else on the page changes.
      if (this.planner.element.parentElement !== this.element || this.element.childElementCount !== 1) {
        set(this.element, this.planner.element);
      }
      return;
    }
    // Another way of working is offered in passing, and only by a program that can plan one.
    const plan = this.planner.known;
    const kept = plan?.savedAt === undefined ? '' : since(plan.savedAt, Date.now());
    const planning =
      this.planner.offered &&
      h(
        'div',
        { class: 'plan-entry' },
        plan?.savedAt !== undefined && h('p', { class: 'muted' }, `You kept a plan for another way${kept === '' ? '' : ` ${kept}`}. ${planProgress(plan)}`),
        button(plan?.savedAt === undefined ? 'Plan Another Way\u2026' : 'Go On With the Plan', { class: 'quiet with-icon', 'data-plan': 'open', title: 'Looks at other ways of working, step by step. Looking changes nothing.' }, () => this.showPlan(true), icon('stages'), plan?.savedAt === undefined ? 'Plan Another Way\u2026' : 'Go On With the Plan'),
      );
    // The picture comes right after the head: the way to the main branch, and where one is on it.
    const way = h('div', { class: 'branch-way' }, status.stages.length > 0 || status.branch !== undefined ? this.path(status) : false, this.then(status), this.starts());
    set(
      this.body,
      this.sync.element,
      group(
        'All branches',
        this.branches.length,
        this.branches.length === 0
          ? nothing('branch', 'No branches could be read.', h('div', { class: 'form-actions' }, button('Read Again', { class: 'secondary' }, () => void this.load())))
          : h(
              'div',
              { class: 'lanes' },
              against !== undefined && h('p', { class: 'lanes-lead' }, 'Each branch against ', h('code', {}, exact(against)), ', where new work starts: what it has of its own, and what ', h('code', {}, exact(against)), ' got since.'),
              laneLegend(this.synced?.basis === 'server'),
              h('ul', { class: 'rows' }, ...this.branches.map((branch) => this.branchRow(branch, status, status.stages.some((stage) => stage.branch === branch.name)))),
            ),
        refs?.unknown !== undefined && h('p', { class: 'muted' }, ...worded(refs.unknown)),
        this.fetched(status),
      ),
      group(
        'Versions',
        undefined,
        tags.length === 0
          ? nothing('tag', refs === undefined ? (signedIn ? 'The versions could not be read from the server just now.' : 'Versions are read from the server. Sign in to GitLab to see them.') : 'No version has been tagged yet.', refs === undefined && !signedIn && h('div', { class: 'form-actions' }, button('Sign In', { class: 'secondary' }, () => this.shell.signIn())))
          : h(
              'ul',
              { class: 'rows' },
              ...tags.slice(0, SHOWN_VERSIONS).map((entry) =>
                h(
                  'li',
                  { class: 'row' },
                  h(
                    'div',
                    { class: 'row-main' },
                    h('div', { class: 'row-title' }, icon('tag'), h('code', { class: 'row-name' }, exact(entry.name)), entry.release && tag('released'), entry.inCatalog === true && tag('in the catalogue'), entry.protected && h('span', { class: 'lock-words' }, icon('lock'), h('span', {}, 'Protected'))),
                    h('div', { class: 'row-facts muted' }, [entry.commit.slice(0, 8), entry.created === undefined ? '' : since(entry.created, Date.now())].filter((part) => part !== '').join(' \u00b7 ')),
                  ),
                ),
              ),
              tags.length > SHOWN_VERSIONS && h('li', { class: 'row older' }, h('span', { class: 'muted' }, `and ${plural(tags.length - SHOWN_VERSIONS, 'older one')}`), button('See all versions', { class: 'link' }, () => this.shell.go('versions'), 'All Versions')),
            ),
      ),
      requests !== undefined &&
        group(
          'Merge requests',
          requests.length,
          requests.length === 0
            ? nothing('merge', 'No merge request is open.', status.branch !== undefined && h('div', { class: 'form-actions' }, button('Open One\u2026', { class: 'secondary' }, () => this.openForm('request'))))
            : h(
                'ul',
                { class: 'rows' },
                ...requests.map((request) =>
                  h(
                    'li',
                    { class: 'row' },
                    h(
                      'div',
                      { class: 'row-main' },
                      h('div', { class: 'row-title' }, icon('merge'), h('span', { class: 'row-name words' }, `!${request.number} `, exact(request.title)), request.mine && tag('yours'), request.draft && tag('draft'), request.conflicts && h('span', { class: 'state warn' }, icon('problem'), h('span', {}, 'Conflicts'))),
                      h('div', { class: 'row-facts muted' }, h('code', {}, exact(request.from)), ' into ', h('code', {}, exact(request.to))),
                    ),
                    h('div', { class: 'row-ways' }, request.pipeline !== undefined && runState(request.pipeline), request.pipeline !== undefined && this.hasTerraform && button(`What Terraform would change by !${request.number}`, { class: 'link' }, () => this.shell.go('pipeline', { kind: 'plan', of: { mergeRequest: request.number } }), 'What would change?'), request.url !== '' && button(`Open !${request.number} in GitLab`, { class: 'link with-icon' }, () => this.shell.openUrl(request.url), 'Open', icon('external'))),
                  ),
                ),
              ),
        ),
      strategy !== undefined &&
        group(
          'How this repository works',
          undefined,
          h('p', {}, ...worded(strategy.strategy.summary)),
          h('p', { class: `certainty ${guessed ? 'guessed' : 'stated'}` }, icon(guessed ? 'question' : 'check'), h('span', {}, guessed ? 'Recognised from the history, not confirmed by you:' : ORIGIN_WORDS[strategy.origin])),
          guessed && strategy.evidence.length > 0 && h('ul', { class: 'evidence' }, ...strategy.evidence.map((line) => h('li', {}, exact(line)))),
          h(
            'div',
            { class: 'form-actions' },
            guessed && button('That Is Right, Keep It', { class: 'secondary' }, () => this.change({ kind: 'git.saveStrategy', strategy: strategy.strategy, origin: 'private' })),
            strategy.origin === 'private' && button('Forget My Choice', { class: 'quiet' }, () => this.change({ kind: 'git.saveStrategy', strategy: null, origin: 'private' })),
          ),
          planning,
        ),
      strategy === undefined && planning !== false && group('How this repository works', undefined, planning),
      this.glossary(),
    );
    set(this.element, this.head(status), way, this.forms, this.slot, this.body);
  }
}
