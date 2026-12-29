// The repository in a few facts, above the chat: the branch and how far it is from where it
// goes next, the stages on the way with where it has arrived, the last pipeline, the version
// and the one sensible next step. Three short lines; everything in it opens the workbench at
// the part that says more.

import type { WorkbenchPart } from '../shared/workbenchMessages';
import type { Strip } from '../shared/workbenchMessages';
import { RUN_WORDS } from '../shared/workbenchWords';
import { send } from './api';
import { button, exact, h, icon, type IconName, set, whenReleased } from './dom';

type Stage = Strip['stages'][number];

const ARRIVAL: Readonly<Record<Stage['state'], string>> = {
  arrived: 'arrived',
  partly: 'partly there',
  missing: 'not there yet',
  noBranch: 'does not exist',
};

const RUN_SIGN: Readonly<Record<string, IconName>> = { success: 'check', failed: 'cross', canceled: 'noEntry', skipped: 'minus', manual: 'play' };

export class OverviewStrip {
  readonly element = h('section', { class: 'glance', 'aria-label': 'This repository', hidden: true });
  private shown = '';

  /** Shows the facts, once no press is under way that a new button would swallow. */
  show(strip: Strip | null): void {
    whenReleased(() => this.draw(strip));
  }

  private draw(strip: Strip | null): void {
    // The strip is sent again whenever something may have changed. With the same facts every
    // button stays the one it was: one that is replaced under a pointer that is down gets no click.
    const facts = JSON.stringify(strip);
    if (facts === this.shown) {
      return;
    }
    this.shown = facts;
    this.element.hidden = strip === null;
    if (strip === null) {
      this.element.replaceChildren();
      return;
    }
    const open = (part?: WorkbenchPart): void => send({ type: 'workbench', ...(part === undefined ? {} : { part }) });
    const close = button('Hide this overview', { class: 'icon-btn glance-close' }, () => send({ type: 'workbench', act: 'close' }), icon('cross'));
    const empty = strip.empty;
    if (empty !== undefined) {
      set(this.element, h('div', { class: 'glance-row' }, h('span', { class: 'glance-empty muted' }, empty.reason === 'starting' && h('span', { class: 'spin' }), exact(empty.text)), close));
      return;
    }
    const base = strip.base;
    // In words for whoever hears it or rests the pointer on it; as the editor's own status bar
    // writes it for whoever sees it: there are 260 px here.
    const words = base === undefined ? '' : base.ahead === 0 && base.behind === 0 ? `level with ${base.name}` : `${[base.ahead > 0 ? `${base.ahead} ahead of` : '', base.behind > 0 ? `${base.behind} behind` : ''].filter((part) => part !== '').join(', ')} ${base.name}`;
    const short = base === undefined ? '' : base.ahead === 0 && base.behind === 0 ? `= ${base.name}` : `${[base.ahead > 0 ? `${base.ahead}\u2191` : '', base.behind > 0 ? `${base.behind}\u2193` : ''].filter((part) => part !== '').join(' ')} ${base.name}`;
    const pipeline = strip.pipeline;
    const run =
      pipeline === undefined
        ? false
        : 'ref' in pipeline
          ? button(`Pipeline: ${RUN_WORDS[pipeline.state]}. Open it`, { class: `glance-chip run-state ${pipeline.state}` }, () => open('pipeline'), RUN_SIGN[pipeline.state] === undefined ? h('span', { class: pipeline.state === 'running' ? 'spin' : 'dot-wait' }) : icon(RUN_SIGN[pipeline.state] ?? 'clock'), h('span', {}, RUN_WORDS[pipeline.state]))
          : pipeline.state === 'signedOut'
            ? button('Sign in to GitLab to see pipelines', { class: 'glance-chip muted' }, () => open('pipeline'), icon('key'), h('span', {}, 'Sign in'))
            : pipeline.state === 'offline'
              ? button('The server cannot be reached', { class: 'glance-chip muted' }, () => open('pipeline'), icon('problem'), h('span', {}, 'Offline'))
              : h('span', { class: 'glance-chip muted' }, 'No pipeline yet');
    // A long name gives way in the middle: its end says what the branch is for.
    const branch = strip.branch ?? 'No branch';
    const name = branch.length > 22 ? h('span', { class: 'glance-name' }, h('span', { class: 'glance-head' }, exact(branch.slice(0, -12))), h('span', { class: 'glance-tail' }, exact(branch.slice(-12)))) : h('span', { class: 'glance-name' }, h('span', { class: 'glance-head' }, exact(branch)));
    const next = strip.next;
    set(this.element, 
      h(
        'div',
        { class: 'glance-row' },
        button(`Branch ${strip.branch ?? 'none'}${words === '' ? '' : `, ${words}`}. Open the branches`, { class: 'glance-branch', title: `${strip.branch ?? 'No branch'}${words === '' ? '' : `: ${words}`}` }, () => open('branches'), icon('branch'), name, short !== '' && h('span', { class: 'glance-distance muted' }, exact(short))),
        close,
      ),
      strip.stages.length > 0 &&
        h(
          'ol',
          { class: 'glance-path', 'aria-label': 'Where this branch has arrived' },
          ...strip.stages.map((stage) => h('li', { class: stage.state, title: `${stage.branch}: ${ARRIVAL[stage.state]}` }, h('span', { class: 'glance-dot' }, stage.state === 'arrived' && icon('check')), h('span', { class: 'glance-stage' }, exact(stage.branch)), h('span', { class: 'visually-hidden' }, `: ${ARRIVAL[stage.state]}`))),
        ),
      h(
        'div',
        { class: 'glance-row glance-facts' },
        run,
        strip.version !== undefined && button(`Version ${strip.version}. Open the versions`, { class: 'glance-chip' }, () => open('versions'), icon('tag'), h('span', {}, exact(strip.version))),
        strip.problems > 0 && button(`${strip.problems} to look at. Open the workbench`, { class: 'glance-chip state warn' }, () => open(), icon('problem'), h('span', {}, String(strip.problems))),
        button('Open the workbench', { class: 'glance-open', title: 'Open the workbench: map, pipeline, branches, versions' }, () => open(), h('span', {}, 'Workbench'), icon('chevron')),
      ),
      next !== undefined && h('div', { class: 'glance-row glance-next' }, button(next.label, { class: 'secondary small', title: next.why }, () => send({ type: 'workbench', act: 'next' })), h('span', { class: 'muted glance-why' }, exact(next.why))),
    );
  }
}
