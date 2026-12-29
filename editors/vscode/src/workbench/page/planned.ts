// What Terraform would change, as the jobs of a pipeline planned it: first one sentence with
// the numbers, then what would lose data, then the rest by where it is. Nothing here plans or
// applies, and no value of an attribute is ever shown: the program does not send any.

import { ACTION_WORDS, attributeCount, byGroup, CHANGING, commitWords, countsShort, noPlanWords, planCaveats, planSentence, planTone, SOURCE_WORDS, tally, tallyWords, whyWords } from '../../shared/planWords';
import type { PipelinePlan, PlanAnswer, PlannedAction, PlannedChange } from '../../shared/workbench';
import type { Failure, PlanOf } from '../../shared/workbenchMessages';
import { gitStatus, planAnswer } from '../../shared/workbenchRead';
import { plural } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set, worded } from '../../webview/dom';
import { status } from '../../webview/parts';
import { Asks, calledOff, failureOf } from './host';
import { reading, runState, type Shell, tag, unread } from './shell';

/** More changes than this in the rest of a plan are folded by group until asked for. */
const MANY = 24;

const GROUP_WORD: Readonly<Record<PlannedChange['group']['kind'], string>> = {
  resourceGroup: 'Resource group',
  project: 'Project',
  namespace: 'Namespace',
  service: '',
};

const TONE_SIGN: Readonly<Record<ReturnType<typeof planTone>, IconName>> = { err: 'problem', warn: 'problem', ok: 'check', info: 'info' };

/** The sign of an action: a mark and its word, never a colour alone. */
export function actionMark(action: PlannedAction, withWord = false): HTMLElement {
  const words = ACTION_WORDS[action];
  return h('span', { class: `act act-${action}`, title: `${words.word}: ${words.means}` }, h('span', { class: 'act-sign', 'aria-hidden': 'true' }, words.sign), h('span', { class: withWord ? 'act-word' : 'visually-hidden' }, words.word));
}

/** The numbers of a plan as a row of marks with their words. */
export function countRow(counts: Readonly<Record<PlannedAction, number>>, unchanged = true): HTMLElement {
  const shown = (['create', 'update', 'replace', 'delete', 'forget'] as const).filter((action) => counts[action] > 0);
  return h(
    'ul',
    { class: 'plan-counts' },
    ...shown.map((action) => h('li', { class: `act act-${action}`, title: ACTION_WORDS[action].means }, h('span', { class: 'act-sign', 'aria-hidden': 'true' }, ACTION_WORDS[action].sign), h('strong', {}, String(counts[action])), h('span', {}, ACTION_WORDS[action].word.toLowerCase()))),
    unchanged && counts.none > 0 && h('li', { class: 'act act-none' }, h('strong', {}, String(counts.none)), h('span', {}, 'unchanged')),
  );
}

/** One change: a line that says what and why, and its attributes when asked. */
export function changeRow(change: PlannedChange, open = false): HTMLElement {
  const why = whyWords(change);
  const many = attributeCount(change);
  const row = h(
    'details',
    { class: `plan-change act-${change.action}${change.danger === undefined ? '' : ' danger'}` },
    h(
      'summary',
      {},
      icon('chevron'),
      actionMark(change.action),
      h('span', { class: 'plan-what' }, h('code', { class: 'plan-address' }, exact(change.address)), h('span', { class: 'plan-type' }, exact(change.typeName))),
      why !== '' && h('span', { class: 'plan-why' }, ...worded(why)),
      many > 0 && h('span', { class: 'muted plan-attrs-count' }, plural(many, 'setting')),
    ),
    h(
      'div',
      { class: 'plan-more' },
      change.danger !== undefined && h('p', { class: 'plan-danger' }, icon('problem'), h('span', {}, ...worded(change.danger))),
      h('p', { class: 'muted' }, `${ACTION_WORDS[change.action].word}: ${ACTION_WORDS[change.action].means}`),
      change.movedFrom !== undefined && h('p', { class: 'muted' }, 'Called ', h('code', {}, exact(change.movedFrom)), ' so far. Only its name in Terraform changes by that.'),
      change.imported && h('p', { class: 'muted' }, 'It exists already. Terraform begins to look after it.'),
      change.reason !== undefined && why !== change.reason && h('p', { class: 'muted' }, ...worded(change.reason)),
      change.attributes.length > 0 &&
        h(
          'ul',
          { class: 'plan-attrs', 'aria-label': 'Settings that change' },
          // What forces the replacement is what one came to see.
          ...[...change.attributes]
            .sort((a, b) => Number(b.forcesReplacement) - Number(a.forcesReplacement))
            .map((attribute) =>
              h(
                'li',
                { class: attribute.forcesReplacement ? 'forces' : '' },
                h('code', {}, exact(attribute.name)),
                attribute.forcesReplacement && h('span', { class: 'attr-note forces' }, icon('problem'), 'forces the replacement'),
                attribute.sensitive && h('span', { class: 'attr-note' }, icon('lock'), 'secret'),
                !attribute.known && h('span', { class: 'attr-note' }, icon('clock'), 'known only after the change'),
              ),
            ),
        ),
      change.moreAttributes > 0 && h('p', { class: 'muted' }, `${plural(change.moreAttributes, 'more setting')} ${change.moreAttributes === 1 ? 'changes' : 'change'}.`),
      h('p', { class: 'muted plan-facts' }, h('code', {}, exact(change.type)), change.module !== undefined && h('span', {}, 'in ', h('code', {}, exact(change.module))), 'Values are never shown.'),
    ),
  );
  row.open = open;
  return row;
}

export interface PlanWays {
  /** Lays a plan over the map. Absent where the plan is on the map already. */
  readonly onMap?: (plan: PipelinePlan) => void;
}

/** One job's plan. */
export function planCard(shell: Shell, plan: PipelinePlan, ways: PlanWays = {}): HTMLElement {
  const tone = planTone(plan);
  const environment = plan.environment;
  const dangers = plan.changes.filter((change) => change.danger !== undefined);
  const rest = plan.changes.filter((change) => change.danger === undefined);
  const groups = byGroup(rest);
  const folded = rest.length > MANY;
  const source = SOURCE_WORDS[plan.source];
  return h(
    'article',
    { class: `plan-card ${tone}`, 'data-plan': plan.id, 'data-source': plan.source },
    h(
      'header',
      { class: 'plan-card-head' },
      h('h4', {}, exact(plan.job.name)),
      plan.project !== undefined && h('span', { class: 'muted' }, 'in ', h('code', {}, exact(plan.project))),
      environment !== undefined && tag(environment.production ? `${environment.name}, production by its name` : `${environment.name}, by its name`, environment.production ? 'problem' : 'globe', environment.production ? 'warn env' : 'env'),
      h('span', { class: `tag source source-${plan.source}`, title: source.means }, icon(plan.source === 'json' ? 'file' : plan.source === 'log' ? 'lines' : 'gauge'), source.name),
      runState(plan.job.state),
      h('span', { class: 'spacer' }),
      plan.job.url !== '' && button('Open the job in GitLab', { class: 'link with-icon' }, () => shell.openUrl(plan.job.url), 'Job', icon('external')),
    ),
    h('p', { class: `plan-sentence ${tone}` }, icon(TONE_SIGN[tone]), h('span', {}, planSentence(plan))),
    ...planCaveats(plan).map((caveat, index) => h('p', { class: index === 0 && plan.dangers > 0 ? 'plan-caveat err' : 'plan-caveat' }, caveat)),
    countRow(plan.counts),
    dangers.length > 0 && h('section', { class: 'plan-dangers', 'aria-label': 'Data would be lost' }, h('h5', {}, icon('problem'), 'Data would be lost'), ...dangers.map((change) => changeRow(change, true))),
    plan.dangers > dangers.length && h('p', { class: 'plan-caveat err' }, `${plural(plan.dangers - dangers.length, 'more change')} would lose data and could not be read in full.`),
    ...groups.map((group) => {
      const title = [GROUP_WORD[group.kind], group.name].filter((part) => part !== '').join(' ');
      const counts = tally(group.changes);
      const rows = [...group.changes].sort((a, b) => CHANGING.indexOf(a.action as (typeof CHANGING)[number]) - CHANGING.indexOf(b.action as (typeof CHANGING)[number])).map((change) => changeRow(change));
      const head = [h('span', { class: 'plan-group-name' }, exact(title)), h('span', { class: 'muted', 'aria-label': tallyWords(counts) }, countsShort(counts))];
      if (!folded) {
        return h('section', { class: 'plan-group' }, h('h5', {}, ...head), ...rows);
      }
      return h('details', { class: 'plan-group' }, h('summary', {}, icon('chevron'), ...head), ...rows);
    }),
    plan.outputs.length > 0 && h('p', { class: 'muted plan-outputs' }, `${plural(plan.outputs.length, 'output changes', 'outputs change')}: `, ...plan.outputs.slice(0, 12).flatMap((name, index) => [index > 0 && ', ', h('code', {}, exact(name))]), plan.outputs.length > 12 && ` and ${plan.outputs.length - 12} more`, '. Stacks that read them get the new values.'),
    ways.onMap !== undefined && plan.source !== 'counts' && plan.changes.length > 0 && h('div', { class: 'form-actions' }, button('Show on the Map', { class: 'secondary with-icon' }, () => ways.onMap?.(plan), icon('graph'), 'Show on the Map')),
  );
}

/** Everything a pipeline planned, the most dangerous first, and why something could not be read. */
export function plannedView(shell: Shell, answer: PlanAnswer, ways: PlanWays = {}, head?: string): HTMLElement {
  const commit = answer.plans.length === 0 ? undefined : commitWords(answer.commit, head);
  return h(
    'div',
    { class: 'planned-body' },
    commit !== undefined && h('p', { class: commit.other ? 'plan-commit state warn' : 'plan-commit muted' }, commit.other && icon('problem'), h('span', {}, ...worded(commit.text))),
    answer.plans.length === 0 && h('div', { class: 'notice plan-none' }, status(answer.notes.length > 0 ? 'warn' : 'info', noPlanWords(answer)), answer.notes.length > 0 && h('p', { class: 'muted' }, 'That is not the same as "nothing changes": look at the job itself before anything is applied.')),
    ...answer.plans.map((plan) => planCard(shell, plan, ways)),
    answer.notes.length > 0 && h('ul', { class: 'planned-notes' }, ...answer.notes.map((note) => h('li', {}, icon('info'), h('span', {}, ...worded(note))))),
  );
}

/** A place that reads the plans of one pipeline and shows them, or says why it cannot. */
export class PlanPanel {
  readonly element = h('section', { class: 'planned', tabindex: '-1', 'aria-label': 'What Terraform would change' });
  private readonly asks = new Asks();
  private seq = 0;
  private asked: PlanOf | undefined;
  answer: PlanAnswer | undefined;

  constructor(
    private readonly shell: Shell,
    private readonly ways: PlanWays & { readonly closed: () => void },
  ) {
    this.element.hidden = true;
  }

  get of(): PlanOf | undefined {
    return this.asked;
  }

  close(): void {
    this.seq += 1;
    this.asks.drop();
    this.asked = undefined;
    this.answer = undefined;
    this.element.hidden = true;
    this.element.replaceChildren();
  }

  private head(): HTMLElement {
    const of = this.asked;
    const from = of === undefined ? '' : 'pipeline' in of ? `Pipeline #${of.pipeline}` : 'mergeRequest' in of ? `Merge request !${of.mergeRequest}, its newest pipeline` : 'One job';
    return h(
      'header',
      { class: 'planned-head' },
      icon('layers'),
      h('div', {}, h('h3', {}, 'What Terraform would change'), h('p', { class: 'muted' }, `${from}. Read from what its jobs planned. Codevello never applies anything.`)),
      button('Close', { class: 'icon-btn' }, () => {
        this.close();
        this.ways.closed();
      }, icon('cross')),
    );
  }

  /** Reads what a pipeline planned. Asked again for the same one, it reads again. */
  async load(of: PlanOf, focus = true): Promise<void> {
    const seq = ++this.seq;
    this.asks.drop();
    this.asked = of;
    this.answer = undefined;
    this.element.hidden = false;
    set(this.element, this.head(), reading('the plans'));
    if (focus) {
      this.element.scrollIntoView({ block: 'nearest' });
      this.element.focus({ preventScroll: true });
    }
    try {
      // The commit checked out here is asked for beside it: a plan of another one must say so.
      const [answer, head] = await Promise.all([this.asks.read('gitlab/plan', { ...of }).then(planAnswer), this.asks.read('git/status').then((status) => gitStatus(status).head, () => undefined)]);
      if (seq !== this.seq) {
        return;
      }
      this.answer = answer;
      set(this.element, this.head(), plannedView(this.shell, answer, this.ways, head));
    } catch (error) {
      if (seq === this.seq && !calledOff(error)) {
        this.failed(failureOf(error), of);
      }
    }
  }

  private failed(failure: Failure, of: PlanOf): void {
    set(this.element, this.head(), unread(this.shell, failure, () => void this.load(of, false), 'what Terraform would change'));
  }

  /** Out of sight: what is still asked is called off. Says whether something was. */
  leave(): boolean {
    if (this.asks.size === 0) {
      return false;
    }
    this.seq += 1;
    this.asks.drop();
    return true;
  }
}
