// The template: the repository that shows how others of its kind should look, and how far
// this one is from it. Few differences, the most useful first, each with what stands on both
// sides and a way to the place. A difference is settled, or declared as meant to be so; both
// go through the look at what would happen, and bringing in line is a task an agent gets.

import type { Difference, Distance, NamedTemplate, Overview, TemplateAnswer, TemplateName } from '../../shared/workbench';
import type { Failure, Intent } from '../../shared/workbenchMessages';
import { distance as readDistance, templateAnswer } from '../../shared/workbenchRead';
import { CERTAINTY_WORDS, ORIGIN_WORDS, plural } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set, worded } from '../../webview/dom';
import { openMenu, picker } from '../../webview/menu';
import { field, fold, input, status } from '../../webview/parts';
import { Asks, calledOff, failureOf } from './host';
import { Drawn, nothing, type Part, partHead, placeLink, reading, type Shell, tag, unread } from './shell';

const KIND_WORD: Readonly<Record<Overview['kind'], string>> = {
  application: 'applications',
  library: 'libraries',
  component: 'component repositories',
  infrastructure: 'infrastructure repositories',
  unknown: 'repositories of an unknown kind',
};

const STATE: Readonly<Record<Difference['state'], readonly [IconName, string]>> = {
  missing: ['minus', 'Missing here'],
  older: ['clock', 'Older here'],
  changed: ['diff', 'Different here'],
};

const USE: Readonly<Record<Difference['use'], string>> = { high: 'Helps a lot', medium: 'Helps', low: 'Helps a little' };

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

  private head(...actions: (Node | false)[]): HTMLElement {
    return partHead('Template', 'The repository that shows how others of its kind should look, and how far this one is from it.', ...actions);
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
      if (!this.loaded || [...this.chosen].some((id) => !known.has(id))) {
        // What the template calls optional is not asked for unless somebody ticks it.
        this.chosen.clear();
        for (const difference of this.distance?.differences ?? []) {
          if (!difference.optional) {
            this.chosen.add(difference.id);
          }
        }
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
      h('h3', {}, 'Take ', h('code', {}, exact(naming.label)), ` as the template for ${KIND_WORD[answer.kind]}`),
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

  private candidates(answer: TemplateAnswer, title: string): HTMLElement | false {
    const current = answer.template;
    const others = answer.candidates.filter((candidate) => candidate.folder !== current?.folder);
    if (others.length === 0) {
      return false;
    }
    return h(
      'section',
      { class: 'block template-candidates' },
      h('h3', {}, title),
      h('p', { class: 'muted' }, 'Found on this machine. A guess at what could be one, not a choice: nothing holds until you name it.'),
      h(
        'ul',
        { class: 'rows' },
        ...others.map((candidate) =>
          h(
            'li',
            { class: 'row' },
            h('div', { class: 'row-main' }, h('div', { class: 'row-title' }, icon('repo'), h('span', { class: 'row-name' }, exact(candidate.label)), candidate.version !== undefined && h('code', {}, exact(candidate.version))), h('div', { class: 'row-facts muted' }, h('span', { class: 'certainty guessed' }, icon('question'), h('span', {}, ...worded(candidate.why))))),
            h(
              'div',
              { class: 'row-ways' },
              button(
                `Compare with ${candidate.label}`,
                { class: 'link' },
                () => {
                  this.trial = { folder: candidate.folder, label: candidate.label, name: candidate.name };
                  this.loaded = false;
                  void this.load();
                },
                'Compare',
              ),
              button(
                `Take ${candidate.label} as the template`,
                { class: 'secondary small' },
                () => {
                  this.naming = { name: candidate.name, label: candidate.label };
                  this.form = 'name';
                  this.draw();
                  this.forms.querySelector<HTMLElement>('button, input')?.focus();
                },
                'Take as Template\u2026',
              ),
            ),
          ),
        ),
      ),
    );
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

  // ----- the distance -----

  private row(difference: Difference): HTMLElement {
    const [sign, word] = STATE[difference.state];
    const guessed = difference.certainty === 'guessed';
    const evidence = (title: string, side: Difference['there']): HTMLElement =>
      h('div', { class: 'evidence-side' }, h('span', { class: 'eyebrow' }, title), h('span', { class: side.text === '' ? 'muted' : 'evidence-text' }, ...(side.text === '' ? ['Nothing'] : worded(side.text))), side.place !== undefined && placeLink(this.shell, side.place));
    const reason = input('', { placeholder: 'Why it is meant to differ (optional)', 'aria-label': 'Why it is meant to differ' });
    const keepForm = h(
      'div',
      { class: 'keep-form', hidden: true },
      reason,
      button('Declare as Meant to Be So', { class: 'secondary small' }, () => this.change({ kind: 'repo.keepDifference', difference: difference.id, ...(reason.value.trim() === '' ? {} : { reason: reason.value.trim() }) })),
    );
    const keep = button('Meant to Be So\u2026', { class: 'link', 'aria-expanded': 'false', title: 'Declares it as intended: it is no longer counted, here or in the chat.' }, () => {
      keepForm.hidden = !keepForm.hidden;
      keep.setAttribute('aria-expanded', String(!keepForm.hidden));
      if (!keepForm.hidden) {
        reason.focus();
      }
    });
    const fix = difference.fix;
    const box = button(
      `${difference.text}: bring in line`,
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
          h('span', { class: `diff-state ${difference.state}` }, icon(sign), h('span', {}, word)),
          h('span', { class: 'difference-text' }, ...worded(difference.text)),
          h('span', { class: `use use-${difference.use}`, title: 'What one has from settling it' }, h('span', { class: 'use-bars', 'aria-hidden': 'true' }, h('i', {}), h('i', {}), h('i', {})), USE[difference.use]),
          difference.optional && tag('optional in the template'),
          guessed && h('span', { class: 'certainty guessed', title: CERTAINTY_WORDS.guessed }, icon('question'), h('span', {}, 'A guess')),
        ),
        h('p', { class: 'muted difference-why' }, h('span', { class: 'eyebrow' }, aspectWord(difference.aspect)), ' ', ...worded(difference.why)),
        h('div', { class: 'evidence-pair' }, evidence('In the template', difference.there), evidence('Here', difference.here)),
        difference.comment !== undefined && h('p', { class: 'difference-comment' }, icon('chat'), h('span', {}, 'The comment above it here: ', h('q', {}, exact(difference.comment)))),
        h('div', { class: 'difference-ways' }, fix !== undefined && button(fix.label, { class: 'secondary small', title: 'One exact change to a file, without an agent. Shown first.' }, () => this.change(fix)), keep),
        keepForm,
      ),
    );
  }

  private drawAlign(): void {
    const all = this.distance?.differences ?? [];
    const chosen = all.filter((difference) => this.chosen.has(difference.id));
    if (all.length === 0) {
      this.align.replaceChildren();
      return;
    }
    const every = chosen.length === all.length;
    set(
      this.align,
      button(chosen.length === 0 ? 'Bring in Line\u2026' : `Bring ${every ? `All ${chosen.length}` : chosen.length} in Line\u2026`, { class: 'primary', disabled: chosen.length === 0, 'aria-describedby': 'align-how' }, () =>
        this.change({ kind: 'repo.align', ...(every ? {} : { differences: chosen.map((difference) => difference.id) }), ...(this.trial === undefined ? {} : { with: this.trial.folder }) }),
      ),
      h('span', { class: 'muted', id: 'align-how' }, chosen.length === 0 ? 'Tick the differences to settle.' : 'An agent does it in a chat of its own. You read every word it is told first.'),
    );
  }

  private templateLine(template: NamedTemplate, answer: TemplateAnswer): HTMLElement {
    const folder = template.folder;
    return h(
      'div',
      { class: 'template-line' },
      icon('template'),
      h('div', { class: 'template-name' }, h('strong', {}, exact(template.label)), template.version !== undefined && h('code', {}, exact(template.version)), h('span', { class: 'muted' }, this.trial !== undefined ? 'compared with, not named as the template' : `${ORIGIN_WORDS[template.origin]} \u00b7 the template for ${KIND_WORD[answer.kind]}${answer.kindCertainty === 'guessed' ? ', which this is by a guess' : ''}`)),
      h('span', { class: 'spacer' }),
      folder !== undefined && button('Open the template in a new window', { class: 'link' }, () => this.shell.open({ path: folder }), 'Open'),
      this.trial !== undefined &&
        button('Take as Template\u2026', { class: 'secondary small' }, () => {
          const trial = this.trial;
          if (trial !== undefined) {
            this.naming = { name: trial.name, label: trial.label };
            this.form = 'name';
            this.draw();
          }
        }),
      this.trial !== undefined &&
        button('Stop Comparing', { class: 'quiet small' }, () => {
          this.trial = undefined;
          this.loaded = false;
          void this.load();
        }),
      this.trial === undefined && template.origin !== 'guessed' && button('Forget\u2026', { class: 'quiet small', title: 'This kind of repository has no template then.' }, () => this.change({ kind: 'repo.saveTemplate', folder: this.where(answer), for: answer.kind, template: null })),
    );
  }

  private standard(template: NamedTemplate): HTMLElement | false {
    const standard = template.standard;
    if (standard === undefined) {
      return false;
    }
    const part = (title: string, patterns: readonly string[]): HTMLElement | false => patterns.length > 0 && h('p', {}, h('span', { class: 'muted' }, `${title} `), ...patterns.flatMap((pattern, index) => [index > 0 && ' ', h('code', {}, exact(pattern))]));
    return fold('What the template says about itself', standard.notes !== undefined && h('p', {}, ...worded(standard.notes)), part('Only these count:', standard.parts), part('Meant to differ everywhere:', standard.differs), part('Optional:', standard.optional));
  }

  private draw(): void {
    const answer = this.answer;
    if (answer === undefined) {
      return;
    }
    const template = this.distance?.template ?? answer.template;
    const usable = template !== undefined && (this.trial !== undefined || (template.folder !== undefined && answer.problem === undefined));
    const start =
      usable &&
      button('Start a New Repository from It\u2026', { class: 'secondary' }, () => {
        this.form = this.form === 'start' ? undefined : 'start';
        this.draw();
        this.forms.querySelector<HTMLElement>('input')?.focus();
      });
    set(this.forms, this.form === 'start' && this.startForm(template, answer), this.form === 'name' && this.nameForm(answer));
    const body: (Node | false)[] = [];
    if (template === undefined) {
      body.push(
        nothing('template', `No template is named for ${KIND_WORD[answer.kind]} here.`, h('p', { class: 'muted' }, 'A template is a repository that shows how others of its kind should look: its checks, its pipeline, its releases. Once one is named, this page shows how far this repository is from it.')),
        this.candidates(answer, 'Repositories that could be one'),
        answer.candidates.length === 0 && h('p', { class: 'muted' }, 'None was found on this machine. Check one out next to this repository and it appears here.'),
      );
    } else if (template.own && this.trial === undefined) {
      body.push(this.templateLine(template, answer), h('div', { class: 'notice' }, status('ok', `This repository is the template for ${KIND_WORD[answer.kind]} itself.`), h('p', { class: 'muted' }, 'Others are compared with it. What it calls optional, or meant to differ, is read from its file ', h('code', {}, '.codevello/repository.json'), '.')), this.standard(template));
    } else if (!usable) {
      body.push(this.templateLine(template, answer), h('div', { class: 'notice' }, status('warn', ...worded(answer.problem ?? 'The template is not on this machine, so there is nothing to compare with.')), h('p', { class: 'muted' }, 'Check it out on this machine, or name another one.')), this.candidates(answer, 'Others that could be one'));
    } else {
      body.push(this.templateLine(template, answer), ...this.distanceBody(), this.standard(template), this.trial === undefined && this.candidates(answer, 'Others that could be one'));
    }
    set(this.element, this.head(start), this.forms, this.slot, ...body);
    this.drawAlign();
  }

  private distanceBody(): (Node | false)[] {
    const failure = this.distanceFailure;
    if (failure !== undefined) {
      return [failure.reason === 'blocked' ? h('div', { class: 'notice' }, status('info', ...worded(failure.message))) : unread(this.shell, failure, () => void this.load(), 'the distance to the template')];
    }
    const distance = this.distance;
    if (distance === undefined) {
      return [reading('the distance')];
    }
    const differences = distance.differences;
    const high = differences.filter((difference) => difference.use === 'high').length;
    const sentence = differences.length === 0 ? 'Nothing differs from the template.' : `${plural(differences.length, 'difference')}${high > 0 ? `, ${high} of them ${high === 1 ? 'helps' : 'help'} a lot to settle` : ''}.`;
    return [
      h(
        'div',
        { class: 'distance-head' },
        h('p', { class: `distance-sentence${differences.length === 0 ? ' ok' : ''}` }, differences.length === 0 && icon('check'), h('strong', {}, sentence), h('span', { class: 'muted' }, [distance.alike.length > 0 ? `${distance.alike.length} alike` : '', distance.intended.length > 0 ? `${distance.intended.length} meant to be different` : ''].filter((part) => part !== '').join(' \u00b7 '))),
        this.align,
      ),
      differences.length > 0 && h('ol', { class: 'differences', 'aria-label': 'Differences, the most useful first' }, ...differences.map((difference) => this.row(difference))),
      distance.unseen.length > 0 && h('div', { class: 'notice distance-unseen' }, status('warn', `${plural(distance.unseen.length, 'thing')} could not be compared, so there may be more:`), h('ul', {}, ...distance.unseen.map((line) => h('li', {}, ...worded(line))))),
      distance.intended.length > 0 &&
        fold(
          `${plural(distance.intended.length, 'difference')} meant to be so`,
          h(
            'ul',
            { class: 'rows' },
            ...distance.intended.map((difference) =>
              h(
                'li',
                { class: 'row' },
                h('div', { class: 'row-main' }, h('div', { class: 'row-title' }, icon(STATE[difference.state][0]), h('span', { class: 'row-name words' }, ...worded(difference.text))), h('div', { class: 'row-facts muted' }, h('span', {}, ORIGIN_WORDS[difference.origin]), difference.reason !== undefined && h('q', {}, exact(difference.reason)), difference.here.place !== undefined && placeLink(this.shell, difference.here.place))),
                h('div', { class: 'row-ways' }, button('Count It Again\u2026', { class: 'link', title: 'Takes back that it is meant to be so.' }, () => this.change({ kind: 'repo.keepDifference', difference: difference.id, keep: false }))),
              ),
            ),
          ),
        ),
      distance.alike.length > 0 &&
        fold(`${plural(distance.alike.length, 'thing')} as in the template`, h('ul', { class: 'alike' }, ...distance.alike.map((one) => h('li', {}, icon('check'), h('span', { class: 'eyebrow' }, aspectWord(one.aspect)), h('span', {}, ...worded(one.text)), one.place !== undefined && placeLink(this.shell, one.place))))),
    ];
  }
}
