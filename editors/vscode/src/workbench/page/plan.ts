// A plan for how changes travel in this repository: what holds today and how that is known,
// a few questions, the ways there are with "change nothing" as one of them, and then a path
// of small steps. Nothing on this page hurries: no counter runs, nothing is marked as late,
// and every step that changes something is shown first, as everywhere else.

import type { Certainty, PlanOption, PlanQuestion, PlanStep, StrategyPlan } from '../../shared/workbench';
import type { Failure } from '../../shared/workbenchMessages';
import { planAnswers, strategyPlan } from '../../shared/workbenchRead';
import { plural, since } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set, worded } from '../../webview/dom';
import { segmented, status } from '../../webview/parts';
import { Asks, calledOff, failureOf } from './host';
import { block, nothing, partHead, reading, type Shell, tag, unread } from './shell';

const STEP_SIGN: Readonly<Record<PlanStep['state'], readonly [IconName | undefined, string]>> = {
  done: ['check', 'Done'],
  todo: [undefined, 'For you'],
  others: ['user', 'For somebody with more rights'],
};

/** How a fact or a step is known. What was seen needs no remark beside a fact with its evidence. */
const KNOWN: Readonly<Record<Certainty, readonly [IconName, string]>> = {
  stated: ['user', 'As you said'],
  read: ['check', 'Seen'],
  guessed: ['question', 'A guess'],
};

function known(certainty: Certainty): HTMLElement {
  const [sign, words] = KNOWN[certainty];
  return h('span', { class: `certainty ${certainty}` }, icon(sign), h('span', {}, words));
}

/** How far a plan is, in words that count nothing down. */
export function planProgress(plan: StrategyPlan): string {
  const all = plan.steps.length;
  const done = plan.steps.filter((step) => step.state === 'done').length;
  if (all === 0) {
    return 'Nothing to do on this way.';
  }
  return done === all ? `All ${plural(all, 'step')} are done.` : `${done} of ${plural(all, 'step')} ${done === 1 ? 'is' : 'are'} done.`;
}

/** The step to look at next: the first one that is open and waits for nothing. */
export function nextStep(plan: StrategyPlan): PlanStep | undefined {
  const open = (id: string): boolean => plan.steps.some((step) => step.id === id && step.state !== 'done');
  const waiting = plan.steps.filter((step) => step.state !== 'done');
  return waiting.find((step) => !(step.after ?? []).some(open)) ?? waiting[0];
}

export class Planner {
  readonly element = h('div', { class: 'plan' });
  private plan: StrategyPlan | undefined;
  private failure: Failure | undefined;
  /** What the user said on this page and has not kept yet. */
  private answers: Record<string, string> = {};
  private choice: string | undefined;
  private done: string[] | undefined;
  private touched = false;
  private seq = 0;
  private old = true;
  /** Steps the user opened or closed by hand; the others follow the plan. */
  private readonly folds = new Map<string, boolean>();
  private readonly slots = new Map<string, HTMLElement>();
  private readonly keepSlot = h('div', { class: 'change-slot' });
  private readonly asks = new Asks();

  constructor(
    private readonly shell: Shell,
    /** Told when what is known about the plan changes, and when the user wants to leave it. */
    private readonly changed: () => void,
    private readonly back: () => void,
  ) {}

  /** The plan as far as it is known: undefined before the first answer and where there is none. */
  get known(): StrategyPlan | undefined {
    return this.plan;
  }

  /** Whether this program plans at all. An older one does not, and then nothing is offered. */
  get offered(): boolean {
    return this.failure?.reason !== 'unsupported';
  }

  stale(): void {
    this.old = true;
  }

  /** Nobody looks any more: what is still asked is called off, and asked again when shown. */
  leave(): void {
    if (this.asks.size > 0) {
      this.seq += 1;
      this.old = true;
      this.asks.drop();
    }
  }

  /** Reads the plan if what is here may be old. What the user said on this page is kept. */
  refresh(): void {
    if (this.old) {
      void this.load();
    }
  }

  private async load(): Promise<void> {
    const seq = ++this.seq;
    this.old = false;
    this.asks.drop();
    this.element.classList.add('loading');
    try {
      const answer = strategyPlan(await this.asks.read('git/strategy/plan', this.said()));
      if (seq !== this.seq) {
        return;
      }
      // A plan that cannot be read is said to be so; the one from before stays in sight.
      this.failure = answer === undefined ? { reason: 'other', message: 'The program sent a plan that could not be read.' } : undefined;
      this.plan = answer ?? this.plan;
    } catch (error) {
      if (seq !== this.seq || calledOff(error)) {
        return;
      }
      this.failure = failureOf(error);
    }
    this.element.classList.remove('loading');
    this.draw();
    this.changed();
  }

  /** What is sent with the question: nothing while the user said nothing, so what was kept holds. */
  private said(): Record<string, unknown> {
    const plan = this.plan;
    if (!this.touched || plan === undefined) {
      return {};
    }
    return { answers: planAnswers(plan, this.answers), choice: this.choice ?? plan.choice, done: this.done ?? plan.done };
  }

  private say(change: () => void): void {
    change();
    this.touched = true;
    void this.load();
  }

  /** Draws the plan anew and leaves the keys where they were, so answering by keyboard goes on. */
  draw(): void {
    const held = document.activeElement instanceof HTMLElement && this.element.contains(document.activeElement) ? document.activeElement : undefined;
    const group = held?.closest<HTMLElement>('[data-question], [data-option], [data-step]');
    const where =
      group?.dataset['question'] !== undefined
        ? `[data-question="${CSS.escape(group.dataset['question'])}"] [aria-checked="true"]`
        : group?.dataset['option'] !== undefined
          ? `[data-option="${CSS.escape(group.dataset['option'])}"]`
          : group?.dataset['step'] !== undefined
            ? `li[data-step="${CSS.escape(group.dataset['step'])}"] summary`
            : undefined;
    this.paint();
    if (held?.isConnected === true) {
      held.focus();
    } else if (where !== undefined) {
      this.element.querySelector<HTMLElement>(where)?.focus();
    }
  }

  private paint(): void {
    const plan = this.plan;
    const leave = button('Back to Branches', { class: 'quiet with-icon plan-back' }, () => this.back(), icon('back'), 'Back to Branches');
    const head = partHead('A plan for how changes travel', 'Small steps, one at a time and in your own time. Each one is shown before it happens, and you can stop after any of them.', leave);
    if (plan === undefined) {
      const failure = this.failure;
      return set(this.element, head, failure === undefined ? reading('the plan') : unread(this.shell, failure, () => void this.load(), 'plan'));
    }
    const chosen = plan.options.find((option) => option.id === plan.choice);
    set(
      this.element,
      head,
      this.failure !== undefined && status('warn', 'The plan could not be read again, so this is how it was before. ', button('Try Again', { class: 'link' }, () => void this.load())),
      plan.savedAt !== undefined && this.kept(plan, plan.savedAt),
      block('What holds today', h('ul', { class: 'plan-now' }, ...plan.now.map((fact) => this.fact(fact)))),
      plan.questions.length > 0 && block(plural(plan.questions.length, 'question'), h('div', { class: 'plan-questions' }, ...plan.questions.map((question) => this.question(question)))),
      block('Ways to go', h('div', { class: 'plan-options', role: 'radiogroup', 'aria-label': 'Ways to go' }, ...plan.options.map((option) => this.option(option, plan)))),
      block(
        chosen === undefined || chosen.strategy === null ? 'The path' : `The path to: ${chosen.name}`,
        plan.steps.length === 0
          ? nothing('check', 'Nothing to do on this way. Come back whenever something starts to hurt: the plan is made from what is there then.')
          : h('p', { class: 'muted plan-progress' }, planProgress(plan)),
        plan.steps.length > 0 && this.path(plan),
      ),
      plan.unseen.length > 0 &&
        block(
          'What cannot be seen from here',
          h('ul', { class: 'plan-unseen' }, ...plan.unseen.map((line) => h('li', {}, icon('eye'), h('span', {}, ...worded(line))))),
          this.shell.gitlab()?.signedIn === false && h('div', { class: 'form-actions' }, button('Sign In', { class: 'secondary' }, () => this.shell.signIn())),
        ),
      this.foot(plan),
      this.keepSlot,
    );
  }

  private kept(plan: StrategyPlan, savedAt: string): HTMLElement {
    const ago = since(savedAt, Date.now());
    return h(
      'div',
      { class: 'plan-kept' },
      h('p', {}, icon('pin'), h('span', {}, `You kept this plan${ago === '' ? '' : ` ${ago}`}.`, plan.since.length > 0 ? ' Since then:' : '')),
      plan.since.length > 0 && h('ul', { class: 'plan-since' }, ...plan.since.map((line) => h('li', {}, ...worded(line)))),
    );
  }

  private fact(fact: StrategyPlan['now'][number]): HTMLElement {
    const evidence = fact.evidence ?? [];
    return h(
      'li',
      { class: 'plan-fact' },
      h('div', { class: 'plan-fact-line' }, h('span', { class: 'words' }, ...worded(fact.text)), known(fact.certainty)),
      evidence.length > 0 && h('ul', { class: 'evidence' }, ...evidence.map((line) => h('li', {}, ...worded(line)))),
    );
  }

  private question(question: PlanQuestion): HTMLElement {
    const answer = this.answers[question.id] ?? question.answer;
    const now = answer ?? question.suggested;
    const means = question.options.find((option) => option.value === now)?.means ?? '';
    const pick = segmented(
      question.text,
      question.options.map((option) => ({ value: option.value, name: option.label, description: option.means })),
      now,
      (value) => {
        this.say(() => {
          this.answers[question.id] = value;
        });
      },
    );
    return h(
      'div',
      { class: 'plan-question', 'data-question': question.id },
      h('p', { class: 'plan-question-text' }, ...worded(question.text)),
      h('div', { class: 'plan-answer' }, pick, answer === undefined && h('span', { class: 'muted plan-assumed' }, 'Assumed from what is seen')),
      h('p', { class: 'muted plan-means' }, ...worded(means), means !== '' && question.why !== '' ? ' ' : '', ...worded(question.why)),
    );
  }

  private option(option: PlanOption, plan: StrategyPlan): HTMLElement {
    const chosen = option.id === plan.choice;
    const card = h(
      'button',
      { type: 'button', class: 'plan-option', role: 'radio', 'aria-checked': String(chosen), tabindex: chosen ? '0' : '-1', 'data-option': option.id },
      h('span', { class: 'plan-option-head' }, h('span', { class: 'plan-radio', 'aria-hidden': 'true' }), h('span', { class: 'plan-option-name' }, exact(option.name)), option.suggested && tag('fits your answers', undefined, 'quiet-tag')),
      h('span', { class: 'plan-option-why' }, ...worded(option.why)),
      option.costs.length > 0 &&
        h('span', { class: 'plan-costs' }, ...option.costs.map((cost) => h('span', { class: 'plan-cost' }, h('span', { class: 'plan-cost-who' }, exact(cost.who)), h('span', {}, ...worded(cost.what))))),
    );
    card.addEventListener('click', () => {
      if (!chosen) {
        this.say(() => {
          this.choice = option.id;
        });
      }
    });
    card.addEventListener('keydown', (event) => {
      const step = event.key === 'ArrowRight' || event.key === 'ArrowDown' ? 1 : event.key === 'ArrowLeft' || event.key === 'ArrowUp' ? -1 : 0;
      const all = [...(card.parentElement?.querySelectorAll<HTMLButtonElement>('.plan-option') ?? [])];
      if (step !== 0 && all.length > 0) {
        event.preventDefault();
        // The arrows only move: a way is chosen with Enter or Space, since choosing redraws the path.
        all[(all.indexOf(card) + step + all.length) % all.length]?.focus();
      }
    });
    return card;
  }

  private slot(id: string): HTMLElement {
    const slot = this.slots.get(id) ?? h('div', { class: 'change-slot' });
    this.slots.set(id, slot);
    return slot;
  }

  private path(plan: StrategyPlan): HTMLElement {
    const next = nextStep(plan);
    const number = new Map(plan.steps.map((step, index) => [step.id, index + 1]));
    return h(
      'ol',
      { class: 'plan-path' },
      ...plan.steps.map((step) => {
        const slot = this.slot(step.id);
        const [sign, words] = STEP_SIGN[step.state];
        const open = this.folds.get(step.id) ?? (step === next || slot.childElementCount > 0);
        const waits = (step.after ?? []).filter((id) => plan.steps.some((other) => other.id === id && other.state !== 'done'));
        const byHand = plan.done.includes(step.id);
        const action = step.action;
        const url = step.url;
        const details = h(
          'details',
          { class: 'plan-step-fold', open },
          h(
            'summary',
            {},
            h('span', { class: 'plan-step-text words' }, ...worded(step.text)),
            h('span', { class: 'plan-step-state muted' }, step.state === 'done' ? (byHand ? 'Done, as you said' : 'Done') : step.state === 'others' ? words : step === next ? 'Next, when you like' : ''),
            icon('chevron'),
          ),
          h(
            'div',
            { class: 'plan-step-body' },
            step.detail !== undefined && h('p', { class: 'plan-step-detail' }, ...worded(step.detail)),
            h(
              'dl',
              { class: 'plan-step-facts' },
              step.who !== undefined && step.state !== 'done' && h('div', {}, h('dt', {}, 'Who can do it'), h('dd', {}, ...worded(step.who))),
              step.affects !== '' && h('div', {}, h('dt', {}, 'Who notices'), h('dd', {}, ...worded(step.affects))),
              step.undo !== '' && h('div', {}, h('dt', {}, 'Way back'), h('dd', {}, ...worded(step.undo))),
              step.state !== 'done' && step.certainty !== 'read' && h('div', {}, h('dt', {}, 'How sure'), h('dd', {}, known(step.certainty))),
              waits.length > 0 && h('div', {}, h('dt', {}, 'Best after'), h('dd', {}, waits.map((id) => `step ${number.get(id) ?? ''}`).join(', '))),
            ),
            (step.state !== 'done' || byHand) &&
              h(
                'div',
                { class: 'form-actions' },
                action !== undefined && step.state !== 'done' && button(action.label, { class: 'secondary', 'data-step': step.id }, () => this.act(step)),
                url !== undefined && step.state !== 'done' && button('Open the page in GitLab', { class: 'link with-icon' }, () => this.shell.openUrl(url), 'Open the Page in GitLab', icon('external')),
                step.ask && step.state !== 'done' && button('I Have Done This', { class: 'quiet', 'data-done': step.id }, () => this.mark(plan, step.id, true)),
                byHand && button('Not Done After All', { class: 'quiet', 'data-undone': step.id }, () => this.mark(plan, step.id, false)),
              ),
            slot,
          ),
        );
        // Only what the user folds by hand is remembered; the click comes before the fold moves.
        details.querySelector('summary')?.addEventListener('click', () => {
          this.folds.set(step.id, !details.open);
        });
        return h('li', { class: `plan-step ${step.state}${step === next ? ' next' : ''}`, 'data-step': step.id }, h('span', { class: 'plan-dot', title: words }, sign !== undefined && icon(sign)), details);
      }),
    );
  }

  private act(step: PlanStep): void {
    const action = step.action;
    if (action !== undefined) {
      this.folds.set(step.id, true);
      this.shell.change(action, this.slot(step.id), undefined, step.in);
    }
  }

  private mark(plan: StrategyPlan, id: string, done: boolean): void {
    this.say(() => {
      const before = this.done ?? plan.done;
      this.done = done ? [...before.filter((other) => other !== id), id] : before.filter((other) => other !== id);
      this.folds.delete(id);
    });
  }

  private foot(plan: StrategyPlan): HTMLElement {
    const saved = plan.savedAt !== undefined;
    const keep = (): void => {
      this.shell.change({ kind: 'git.savePlan', answers: planAnswers(plan, this.answers), choice: plan.choice, done: plan.done }, this.keepSlot, () => this.settled());
    };
    const forget = (): void => {
      this.shell.change({ kind: 'git.savePlan', forget: true }, this.keepSlot, () => this.settled(true));
    };
    return h(
      'div',
      { class: 'plan-foot' },
      h('p', { class: 'muted' }, saved && !this.touched ? 'Nothing here has a date. The plan is kept for you and can be gone on with at any time.' : 'Nothing here has a date. Keep the plan to go on with it another day: it is saved in your own settings, not in the repository.'),
      h(
        'div',
        { class: 'form-actions' },
        (!saved || this.touched) && button(saved ? 'Keep These Changes' : 'Keep This Plan', { class: 'secondary', 'data-plan': 'keep' }, keep),
        saved && button('Forget the Plan', { class: 'quiet', 'data-plan': 'forget' }, forget),
      ),
    );
  }

  /** The plan was kept or forgotten: what the program holds now is what counts. */
  private settled(forgotten = false): void {
    this.touched = false;
    this.answers = {};
    this.choice = undefined;
    this.done = undefined;
    if (forgotten) {
      this.folds.clear();
    }
    void this.load();
  }
}
