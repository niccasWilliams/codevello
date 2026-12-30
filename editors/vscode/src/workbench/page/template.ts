// The template: the repository that others of its kind are modelled on, and how this one
// stands to it. First one sentence, then the way from the template to this repository as a
// picture: what is the same, what is not here yet, what is done differently, and what differs on
// purpose. Below it every difference is a short row with the one thing to do about it; what
// stands on both sides is behind a fold. A difference is settled, or declared as meant; both go
// through the look at what would happen, and bringing in line is a task an agent gets.

import type { Difference, Distance, NamedTemplate, TemplateAnswer, TemplateName } from '../../shared/workbench';
import type { Failure, Intent } from '../../shared/workbenchMessages';
import { distance as readDistance, templateAnswer } from '../../shared/workbenchRead';
import { KIND_PLURAL, type Lane, LANE_WORDS, type Lanes, LANES, lanes as lanesOf, openLanes, templateSaid } from '../../shared/tabWords';
import { CERTAINTY_WORDS, ORIGIN_WORDS, plural } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set, worded } from '../../webview/dom';
import { openMenu, picker } from '../../webview/menu';
import { field, input, status } from '../../webview/parts';
import { Asks, calledOff, failureOf } from './host';
import { Drawn, type Part, placeLink, reading, type Shell, tag, unread } from './shell';
import { folded, group, guess, reveal, tabHead } from './tabs';

const KIND_WORD = KIND_PLURAL;
const ABOUT = 'A template is the repository that others of its kind are modelled on. Here is how this one stands to it.';

const STATE: Readonly<Record<Difference['state'], readonly [IconName, string]>> = {
  missing: ['minus', 'Missing here'],
  older: ['clock', 'Older here'],
  changed: ['diff', 'Different here'],
};

const USE: Readonly<Record<Difference['use'], string>> = { high: 'Helps a lot', medium: 'Helps', low: 'Helps a little' };

const LANE_SIGN: Readonly<Record<Lane, IconName>> = { new: 'plus', differs: 'diff', purpose: 'pin', same: 'check' };

/** What a difference is about, as a word above it. A name the page does not know yet is shown as it is. */
function aspectWord(aspect: string): string {
  return aspect === '' ? '' : `${aspect.charAt(0).toUpperCase()}${aspect.slice(1)}`;
}

/** The last piece of a folder's path: what it is called. */
function folderName(path: string): string {
  return path.split(/[\\/]/).filter((piece) => piece !== '').pop() ?? path;
}

export class TemplatePart implements Part {
  readonly element = h('div', { class: 'part template-part' });
  private answer: TemplateAnswer | undefined;
  private distance: Distance | undefined;
  /** Why the distance is not known, where the template itself is. */
  private distanceFailure: Failure | undefined;
  /** A repository to compare with that is not named as the template: looking before choosing. */
  private trial: { readonly folder: string; readonly label: string; readonly name: TemplateName } | undefined;
  /** The differences chosen to bring in line. */
  private readonly chosen = new Set<string>();
  /** Whether the ticks were set from a distance yet. Where no template was named there was nothing to tick. */
  private ticked = false;
  private form: 'start' | 'name' | undefined;
  private naming: { name: TemplateName; label: string } | undefined;
  private loaded = false;
  private old = true;
  private seq = 0;
  private readonly drawn = new Drawn();
  private readonly slot = h('div', { class: 'change-slot' });
  private readonly forms = h('div', { class: 'template-forms' });
  private readonly align = h('div', { class: 'template-align' });
  private readonly asks = new Asks();

  constructor(private readonly shell: Shell) {}

  show(): void {
    if (!this.loaded || this.old) {
      void this.load();
    }
  }

  hide(): void {
    if (this.asks.size > 0) {
      this.seq += 1;
      this.old = true;
      this.asks.drop();
    }
  }

  stale(): void {
    this.old = true;
    if (this.element.isConnected) {
      void this.load();
    }
  }

  intent(intent: Intent): void {
    if (intent.kind === 'startRepository') {
      this.form = 'start';
      this.draw();
    } else if (intent.kind === 'change') {
      this.shell.change(intent.request, this.slot, () => void this.load());
    }
  }

  private head(): HTMLElement {
    return tabHead('Template', ABOUT, undefined);
  }

  private async load(): Promise<void> {
    const seq = ++this.seq;
    this.asks.drop();
    this.old = false;
    if (!this.loaded) {
      this.drawn.forget();
      set(this.element, this.head(), reading('the template'));
    }
    try {
      const trial = this.trial;
      const answer = templateAnswer(await this.asks.read('repo/template', trial === undefined ? {} : { with: trial.folder }));
      if (seq !== this.seq) {
        return;
      }
      let distance: Distance | undefined;
      let distanceFailure: Failure | undefined;
      const template = answer.template;
      // The distance is only asked for where there is something to measure it to.
      if (trial !== undefined || (template !== undefined && !template.own && template.folder !== undefined && answer.problem === undefined)) {
        try {
          const read = readDistance(await this.asks.read('repo/distance', trial === undefined ? {} : { with: trial.folder }));
          if (seq !== this.seq) {
            return;
          }
          distance = read;
          if (read === undefined) {
            distanceFailure = { reason: 'other', message: 'The program did not say how far this repository is from its template.' };
          }
        } catch (error) {
          if (calledOff(error)) {
            this.old = true;
            return;
          }
          if (seq !== this.seq) {
            return;
          }
          distanceFailure = failureOf(error);
        }
      }
      // The same facts again: every row, tick and button stays the one it was.
      if (!this.drawn.changed(answer, distance, distanceFailure, trial)) {
        return;
      }
      [this.answer, this.distance, this.distanceFailure] = [answer, distance, distanceFailure];
      const known = new Set((this.distance?.differences ?? []).map((difference) => difference.id));
      if (!this.loaded || !this.ticked || [...this.chosen].some((id) => !known.has(id))) {
        // What the template calls optional is not asked for unless somebody ticks it.
        this.chosen.clear();
        for (const difference of this.distance?.differences ?? []) {
          if (!difference.optional) {
            this.chosen.add(difference.id);
          }
        }
        // A template that is named later starts with its ticks set, as one that was there from the start.
        this.ticked = this.distance !== undefined;
      }
      this.loaded = true;
      this.draw();
    } catch (error) {
      if (calledOff(error)) {
        this.old = true;
      } else if (seq === this.seq) {
        this.loaded = false;
        this.drawn.forget();
        set(this.element, this.head(), unread(this.shell, failureOf(error), () => void this.load(), 'the template'));
      }
    }
  }

  private change(request: Parameters<Shell['change']>[0]): void {
    this.shell.change(request, this.slot, () => {
      this.form = undefined;
      this.naming = undefined;
      void this.load();
    });
  }

  // ----- naming one -----

  /** Where a named template holds: the layer that names one already, or else the outermost folder. */
  private where(answer: TemplateAnswer): string | undefined {
    const naming = answer.layers.find((layer) => layer.templates[answer.kind] !== undefined);
    return (naming ?? answer.layers[0])?.folder ?? this.shell.path();
  }

  private nameForm(answer: TemplateAnswer): HTMLElement | false {
    const naming = this.naming;
    if (naming === undefined) {
      return false;
    }
    let folder = this.where(answer);
    const layers = answer.layers;
    const holds = picker(
      'Holds for',
      folder === undefined ? 'this repository' : `everything in ${folderName(folder)}`,
      icon('folder'),
      (anchor) =>
        openMenu({
          label: 'Where the template holds',
          anchor,
          groups: [{ name: 'It holds for every repository of this kind in', entries: layers.map((layer, index) => ({ value: layer.folder, name: folderName(layer.folder), description: layer.folder, ...(index === layers.length - 1 ? { meta: 'this repository only' } : {}) })) }],
          ...(folder === undefined ? {} : { current: folder }),
          onPick: (value) => {
            folder = value;
            const label = holds.querySelector('.picker-label');
            if (label !== null) {
              label.textContent = `everything in ${folderName(value)}`;
            }
          },
        }),
      'field-like',
    );
    return h(
      'section',
      { class: 'branch-form template-form', 'aria-label': 'Name the template' },
      h('h3', {}, 'Use ', h('code', {}, exact(naming.label)), ` as the template for ${KIND_WORD[answer.kind]}`),
      layers.length > 1 && field('Holds for', holds, 'Kept in a file in that folder, so it holds for every repository of this kind below it.'),
      h(
        'div',
        { class: 'form-actions' },
        button('Look at What Would Happen', { class: 'primary' }, () => this.change({ kind: 'repo.saveTemplate', ...(folder === undefined ? {} : { folder }), for: answer.kind, template: naming.name })),
        button('Cancel', { class: 'quiet' }, () => {
          this.naming = undefined;
          this.form = undefined;
          this.draw();
        }),
      ),
    );
  }

  private candidates(answer: TemplateAnswer, title: string, open: boolean): HTMLElement | false {
    const current = answer.template;
    const others = answer.candidates.filter((candidate) => candidate.folder !== current?.folder);
    if (others.length === 0) {
      return false;
    }
    const rows = h(
      'ul',
      { class: 'rows' },
      ...others.map((candidate) =>
        h(
          'li',
          { class: 'row' },
          h('div', { class: 'row-main' }, h('div', { class: 'row-title' }, icon('repo'), h('span', { class: 'row-name' }, exact(candidate.label)), candidate.version !== undefined && h('code', {}, exact(candidate.version))), h('div', { class: 'row-facts muted' }, h('span', {}, ...worded(candidate.why)))),
          h(
            'div',
            { class: 'row-ways' },
            button(
              `Compare with ${candidate.label}`,
              { class: 'link', title: 'Shows what differs. Nothing is named by it.' },
              () => {
                this.trial = { folder: candidate.folder, label: candidate.label, name: candidate.name };
                this.loaded = false;
                void this.load();
              },
              'Compare',
            ),
            button(
              `Use ${candidate.label} as the template`,
              { class: 'secondary small' },
              () => {
                this.naming = { name: candidate.name, label: candidate.label };
                this.form = 'name';
                this.draw();
                this.forms.querySelector<HTMLElement>('button, input')?.focus();
              },
              'Use as Template\u2026',
            ),
          ),
        ),
      ),
    );
    const about = h('span', {}, guess('Guesses'), ' Found on this machine. Nothing holds until you name one.');
    return open ? group('template-candidates', title, others.length, about, rows) : folded('template-candidates', title, others.length, about, false, rows);
  }

  // ----- a new repository from it -----

  private startForm(template: NamedTemplate | undefined, answer: TemplateAnswer): HTMLElement {
    const own = this.shell.path();
    const parent = own === undefined ? '' : own.slice(0, Math.max(own.lastIndexOf('/'), own.lastIndexOf('\\')) + 1);
    const where = input(parent, { placeholder: `${parent}new-service`, 'aria-required': 'true' });
    const go = button('Look at What Would Happen', { class: 'primary', disabled: true }, () => this.change({ kind: 'repo.startFromTemplate', folder: where.value.trim(), for: answer.kind, ...(this.trial === undefined ? {} : { with: this.trial.folder }) }));
    where.addEventListener('input', () => {
      const typed = where.value.trim();
      go.disabled = typed === '' || typed === parent || /[\\/]$/.test(typed);
    });
    where.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' && !go.disabled) {
        event.preventDefault();
        go.click();
      }
    });
    return h(
      'section',
      { class: 'branch-form template-form', 'aria-label': 'Start a new repository from the template' },
      h('h3', {}, 'Start a new repository from ', h('code', {}, exact(this.trial?.label ?? template?.label ?? 'the template'))),
      field('Its folder', where, 'A folder that does not exist yet. An agent builds the repository there from the template, in a chat of its own. You read every word it is told first.', { wide: true }),
      h(
        'div',
        { class: 'form-actions' },
        go,
        button('Cancel', { class: 'quiet' }, () => {
          this.form = undefined;
          this.draw();
        }),
      ),
    );
  }

  // ----- the way from the template to here -----

  /** One of the two ends of the way: the template, or this repository. */
  private station(side: 'from' | 'to', above: string, name: string, ...more: (Node | string | false | undefined)[]): HTMLElement {
    return h('div', { class: `route-station route-${side}` }, h('span', { class: 'eyebrow' }, above), h('strong', { class: 'route-name' }, exact(name)), ...more);
  }

  /** Forgets which repository is the template. Not offered for one that is only a guess: there is nothing to forget. */
  private stop(template: NamedTemplate, answer: TemplateAnswer): HTMLElement | false {
    return template.origin !== 'guessed' && button('Stop Using It\u2026', { class: 'link', title: `Forgets the choice: ${KIND_WORD[answer.kind]} have no template then.` }, () => this.change({ kind: 'repo.saveTemplate', folder: this.where(answer), for: answer.kind, template: null }));
  }

  /**
   * The picture: the template on the left, this repository on the right, and between them one
   * lane for every way a part can stand. A lane leads to its rows. Without `all` there is
   * nothing to compare, and the lanes say why.
   */
  private way(template: NamedTemplate, answer: TemplateAnswer, all: Lanes | undefined, without = ''): HTMLElement {
    const folder = template.folder;
    const trial = this.trial;
    const from = this.station(
      'from',
      trial !== undefined ? 'Compared with' : 'Template',
      template.label,
      template.version !== undefined && h('code', {}, exact(template.version)),
      h('span', { class: 'muted route-sub' }, trial !== undefined ? 'not named as the template' : `${ORIGIN_WORDS[template.origin]}, for ${KIND_WORD[answer.kind]}`),
      h(
        'span',
        { class: 'route-ways' },
        folder !== undefined && !template.own && button('Open the template in a new window', { class: 'link' }, () => this.shell.open({ path: folder }), 'Open'),
        trial !== undefined &&
          button('Use as Template\u2026', { class: 'link' }, () => {
            this.naming = { name: trial.name, label: trial.label };
            this.form = 'name';
            this.draw();
          }),
        trial !== undefined &&
          button('Stop Comparing', { class: 'link' }, () => {
            this.trial = undefined;
            this.loaded = false;
            void this.load();
          }),
        trial === undefined && this.stop(template, answer),
      ),
    );
    const path = this.shell.path();
    const to = this.station('to', 'This repository', path === undefined ? 'this repository' : folderName(path), h('span', { class: 'muted route-sub' }, `one of the ${KIND_WORD[answer.kind]}${answer.kindCertainty === 'guessed' ? ', by a guess' : ''}`));
    const tracks =
      all === undefined
        ? h('p', { class: 'route-lanes route-none muted' }, h('span', {}, without))
        : h(
            'ul',
            { class: 'route-lanes' },
            ...LANES.map((lane) => {
              const amount = all[lane].length;
              const words = LANE_WORDS[lane];
              return h(
                'li',
                {},
                button(
                  `${amount} ${words.short}. ${words.about}${amount === 0 ? '' : ' Show them.'}`,
                  { class: `route-lane lane-${lane}`, disabled: amount === 0, 'data-lane': lane },
                  () => reveal(this.element, `lane-${lane}`),
                  h('span', { class: 'lane-track', 'aria-hidden': 'true' }),
                  h('span', { class: 'lane-label' }, icon(LANE_SIGN[lane]), h('strong', {}, String(amount)), h('span', {}, words.short)),
                ),
              );
            }),
          );
    return h('div', { class: all === undefined ? 'route alone' : 'route', role: 'group', 'aria-label': trial !== undefined ? 'From the repository compared with to this one' : 'From the template to this repository' }, from, tracks, to);
  }

  // ----- the differences -----

  private row(difference: Difference): HTMLElement {
    const [sign, word] = STATE[difference.state];
    const evidence = (title: string, side: Difference['there']): HTMLElement =>
      h('div', { class: 'evidence-side' }, h('span', { class: 'eyebrow' }, title), h('span', { class: side.text === '' ? 'muted' : 'evidence-text' }, ...(side.text === '' ? ['Nothing'] : worded(side.text))), side.place !== undefined && placeLink(this.shell, side.place));
    const reason = input('', { placeholder: 'Why it is meant to differ (optional)', 'aria-label': 'Why it is meant to differ' });
    const keepForm = h(
      'div',
      { class: 'keep-form', hidden: true },
      reason,
      button('Keep It Different', { class: 'secondary small' }, () => this.change({ kind: 'repo.keepDifference', difference: difference.id, ...(reason.value.trim() === '' ? {} : { reason: reason.value.trim() }) })),
    );
    const keep = button('Keep It Different\u2026', { class: 'link', 'aria-expanded': 'false', title: 'Says that it is meant to differ. It is no longer counted, here or in the chat.' }, () => {
      keepForm.hidden = !keepForm.hidden;
      keep.setAttribute('aria-expanded', String(!keepForm.hidden));
      if (!keepForm.hidden) {
        reason.focus();
      }
    });
    const fix = difference.fix;
    const settle =
      fix !== undefined
        ? button(fix.label, { class: 'secondary small', title: 'One exact change to a file. You see it before it is made.' }, () => this.change(fix))
        : button(`${difference.text}: hand to an agent`, { class: 'secondary small', title: 'An agent makes the change in a chat of its own. You read the whole task first.' }, () => this.change({ kind: 'repo.align', differences: [difference.id], ...(this.trial === undefined ? {} : { with: this.trial.folder }) }), 'Hand to an Agent\u2026');
    const box = button(
      `${difference.text}: choose for the agent`,
      { class: 'tick-row bare', role: 'checkbox', 'aria-checked': String(this.chosen.has(difference.id)) },
      () => {
        if (this.chosen.has(difference.id)) {
          this.chosen.delete(difference.id);
        } else {
          this.chosen.add(difference.id);
        }
        box.setAttribute('aria-checked', String(this.chosen.has(difference.id)));
        this.drawAlign();
      },
      h('span', { class: 'tick-box' }, icon('check')),
    );
    return h(
      'li',
      { class: `difference ${difference.state} use-${difference.use}`, 'data-id': difference.id },
      box,
      h(
        'div',
        { class: 'difference-main' },
        h(
          'div',
          { class: 'difference-title' },
          h('span', { class: 'difference-text' }, ...worded(difference.text)),
          h('span', { class: `use use-${difference.use}`, title: 'How much settling it helps' }, h('span', { class: 'use-bars', 'aria-hidden': 'true' }, h('i', {}), h('i', {}), h('i', {})), USE[difference.use]),
        ),
        h(
          'p',
          { class: 'muted difference-why' },
          h('span', { class: `diff-state ${difference.state}` }, icon(sign), h('span', {}, word)),
          h('span', {}, ...worded(difference.why)),
          difference.optional && tag('optional in the template'),
          difference.certainty === 'guessed' && guess('A guess', CERTAINTY_WORDS.guessed),
        ),
        h('div', { class: 'difference-ways' }, settle, keep),
        keepForm,
        h(
          'details',
          { class: 'fold-part both-sides' },
          h('summary', {}, icon('chevron'), h('span', {}, 'What stands on both sides')),
          h('div', { class: 'fold-body' }, h('div', { class: 'evidence-pair' }, evidence('In the template', difference.there), evidence('Here', difference.here)), difference.comment !== undefined && h('p', { class: 'difference-comment' }, icon('chat'), h('span', {}, 'The comment above it here: ', h('q', {}, exact(difference.comment))))),
        ),
      ),
    );
  }

  /** The one thing to do on this page: hand what is ticked to an agent. */
  private drawAlign(): void {
    const all = this.distance?.differences ?? [];
    const chosen = all.filter((difference) => this.chosen.has(difference.id));
    if (all.length === 0 || this.distanceFailure !== undefined) {
      this.align.replaceChildren();
      return;
    }
    const every = chosen.length === all.length;
    set(
      this.align,
      button(chosen.length === 0 ? 'Hand to an Agent\u2026' : `Hand ${every ? `All ${chosen.length}` : chosen.length} to an Agent\u2026`, { class: 'primary', disabled: chosen.length === 0, 'aria-describedby': 'align-how' }, () =>
        this.change({ kind: 'repo.align', ...(every ? {} : { differences: chosen.map((difference) => difference.id) }), ...(this.trial === undefined ? {} : { with: this.trial.folder }) }),
      ),
      h('span', { class: 'muted', id: 'align-how' }, chosen.length === 0 ? 'Tick what an agent should bring in line with the template.' : 'An agent brings what is ticked in line with the template, in a chat of its own. You read the whole task first.'),
    );
  }

  private standard(template: NamedTemplate): HTMLElement | false {
    const standard = template.standard;
    if (standard === undefined) {
      return false;
    }
    const part = (title: string, patterns: readonly string[]): HTMLElement | false => patterns.length > 0 && h('p', {}, h('span', { class: 'muted' }, `${title} `), ...patterns.flatMap((pattern, index) => [index > 0 && ' ', h('code', {}, exact(pattern))]));
    return folded('template-standard', 'What the template says about itself', undefined, undefined, false, standard.notes !== undefined && h('p', {}, ...worded(standard.notes)), part('Only these are compared:', standard.parts), part('Meant to differ everywhere:', standard.differs), part('Optional:', standard.optional));
  }

  /** Starting a new repository from the template: not what one comes here for, so it stands last. */
  private startOffer(): HTMLElement {
    return h(
      'div',
      { class: 'template-more' },
      button('Start a New Repository from It\u2026', { class: 'secondary' }, () => {
        this.form = this.form === 'start' ? undefined : 'start';
        this.draw();
        this.forms.scrollIntoView({ block: 'nearest' });
        this.forms.querySelector<HTMLElement>('input')?.focus();
      }),
      h('span', { class: 'muted' }, 'An agent builds it in a folder of its own. You read the whole task first.'),
    );
  }

  private draw(): void {
    const answer = this.answer;
    if (answer === undefined) {
      return;
    }
    const template = this.distance?.template ?? answer.template;
    const usable = template !== undefined && (this.trial !== undefined || (template.folder !== undefined && answer.problem === undefined));
    set(this.forms, this.form === 'start' && this.startForm(template, answer), this.form === 'name' && this.nameForm(answer));
    const body: (Node | false)[] = [];
    if (template === undefined) {
      body.push(this.candidates(answer, 'Repositories that could be the template', true));
    } else if (template.own && this.trial === undefined) {
      // The template and this repository are one: a way between them would show the same thing twice.
      body.push(h('p', { class: 'template-own muted' }, `${ORIGIN_WORDS[template.origin]}. `, this.stop(template, answer)), this.standard(template), this.startOffer());
    } else if (!usable) {
      body.push(this.way(template, answer, undefined, 'Not on this machine: nothing to compare.'), this.candidates(answer, 'Others that could be the template', true));
    } else {
      body.push(...this.distanceBody(template, answer), this.standard(template), this.trial === undefined && this.candidates(answer, 'Others that could be the template', false), this.startOffer());
    }
    const said = templateSaid(answer, this.distanceFailure === undefined ? this.distance : undefined, this.trial?.label);
    set(this.element, tabHead('Template', ABOUT, said, this.align), this.forms, this.slot, ...body);
    this.drawAlign();
  }

  private laneRows(lane: 'new' | 'differs', differences: readonly Difference[]): HTMLElement {
    const words = LANE_WORDS[lane];
    return group(`lane-${lane}`, words.title, differences.length, words.about, h('ol', { class: 'differences', 'aria-label': `${words.title}, the most useful first` }, ...differences.map((difference) => this.row(difference))));
  }

  private distanceBody(template: NamedTemplate, answer: TemplateAnswer): (Node | false)[] {
    const failure = this.distanceFailure;
    if (failure !== undefined) {
      return [this.way(template, answer, undefined, 'Could not be compared.'), failure.reason === 'blocked' ? h('div', { class: 'notice' }, status('info', ...worded(failure.message))) : unread(this.shell, failure, () => void this.load(), 'the differences from the template')];
    }
    const distance = this.distance;
    if (distance === undefined) {
      return [reading('the differences')];
    }
    const all = lanesOf(distance);
    return [
      this.way(template, answer, all),
      distance.unseen.length > 0 && h('div', { class: 'notice distance-unseen' }, status('warn', `${plural(distance.unseen.length, 'thing')} could not be compared, so there may be more:`), h('ul', {}, ...distance.unseen.map((line) => h('li', {}, ...worded(line))))),
      ...openLanes(all).map((lane) => this.laneRows(lane, all[lane])),
      all.purpose.length > 0 &&
        folded(
          'lane-purpose',
          LANE_WORDS.purpose.title,
          all.purpose.length,
          LANE_WORDS.purpose.about,
          false,
          h(
            'ul',
            { class: 'rows' },
            ...all.purpose.map((difference) =>
              h(
                'li',
                { class: 'row' },
                h('div', { class: 'row-main' }, h('div', { class: 'row-title' }, icon(STATE[difference.state][0]), h('span', { class: 'row-name words' }, ...worded(difference.text))), h('div', { class: 'row-facts muted' }, h('span', {}, ORIGIN_WORDS[difference.origin]), difference.reason !== undefined && h('q', {}, exact(difference.reason)), difference.here.place !== undefined && placeLink(this.shell, difference.here.place))),
                h('div', { class: 'row-ways' }, button('Count It Again\u2026', { class: 'link', title: 'Takes back that it is meant to differ.' }, () => this.change({ kind: 'repo.keepDifference', difference: difference.id, keep: false }))),
              ),
            ),
          ),
        ),
      all.same.length > 0 && folded('lane-same', LANE_WORDS.same.title, all.same.length, LANE_WORDS.same.about, false, h('ul', { class: 'alike' }, ...all.same.map((one) => h('li', {}, icon('check'), h('span', { class: 'eyebrow' }, aspectWord(one.aspect)), h('span', {}, ...worded(one.text)), one.place !== undefined && placeLink(this.shell, one.place))))),
    ];
  }
}
