// The repository in a few facts, above the chat: the branch and how far it is from where it
// goes next, the stages on the way with where it has arrived, the last pipeline, the version
// and the one sensible next step. Three short lines; everything in it opens the workbench at
// the part that says more.

import type { WorkbenchPart } from '../shared/workbenchMessages';
import type { Strip } from '../shared/workbenchMessages';
import { RUN_WORDS } from '../shared/workbenchWords';
import { send } from './api';
import { button, exact, h, icon, type IconName, set } from './dom';

type Stage = Strip['stages'][number];

const ARRIVAL: Readonly<Record<Stage['state'], string>> = {
  arrived: 'arrived',
  partly: 'partly there',
  missing: 'not there yet',
  noBranch: 'does not exist',
};

const RUN_SIGN: Readonly<Record<string, IconName>> = { success: 'check', failed: 'cross', canceled: 'noEntry', skipped: 'minus', manual: 'play' };

export class OverviewStrip {
  readonly element = h('section', { class: 'strip', 'aria-label': 'This repository', hidden: true });

  show(strip: Strip | null): void {
    this.element.hidden = strip === null;
    if (strip === null) {
      this.element.replaceChildren();
      return;
    }
    const open = (part?: WorkbenchPart): void => send({ type: 'workbench', ...(part === undefined ? {} : { part }) });
    const close = button('Hide this overview', { class: 'icon-btn strip-close' }, () => send({ type: 'workbench', act: 'close' }), icon('cross'));
    const empty = strip.empty;
    if (empty !== undefined) {
      set(this.element, h('div', { class: 'strip-row' }, h('span', { class: 'strip-empty muted' }, empty.reason === 'starting' && h('span', { class: 'spin' }), exact(empty.text)), close));
      return;
    }
    const base = strip.base;
    const distance = base === undefined ? '' : base.ahead === 0 && base.behind === 0 ? `level with ${base.name}` : [base.ahead > 0 ? `${base.ahead} ahead` : '', base.behind > 0 ? `${base.behind} behind` : ''].filter((part) => part !== '').join(', ') + ` of ${base.name}`;
    const pipeline = strip.pipeline;
    const run =
      pipeline === undefined
        ? false
        : 'ref' in pipeline
          ? button(`Pipeline: ${RUN_WORDS[pipeline.state]}. Open it`, { class: `strip-chip run-state ${pipeline.state}` }, () => open('pipeline'), RUN_SIGN[pipeline.state] === undefined ? h('span', { class: pipeline.state === 'running' ? 'spin' : 'dot-wait' }) : icon(RUN_SIGN[pipeline.state] ?? 'clock'), h('span', {}, RUN_WORDS[pipeline.state]))
          : pipeline.state === 'signedOut'
            ? button('Sign in to GitLab to see pipelines', { class: 'strip-chip muted' }, () => open('pipeline'), icon('key'), h('span', {}, 'Sign in for pipelines'))
            : pipeline.state === 'offline'
              ? button('The server cannot be reached', { class: 'strip-chip muted' }, () => open('pipeline'), icon('problem'), h('span', {}, 'Server not reachable'))
              : h('span', { class: 'strip-chip muted' }, 'No pipeline yet');
    const next = strip.next;
    set(this.element, 
      h(
        'div',
        { class: 'strip-row' },
        button(`Branch ${strip.branch ?? 'none'}. Open the branches`, { class: 'strip-branch', title: strip.branch ?? '' }, () => open('branches'), icon('branch'), h('span', { class: 'strip-name' }, exact(strip.branch ?? 'No branch')), distance !== '' && h('span', { class: 'strip-distance muted' }, distance)),
        close,
      ),
      strip.stages.length > 0 &&
        h(
          'ol',
          { class: 'strip-path', 'aria-label': 'Where this branch has arrived' },
          ...strip.stages.map((stage) => h('li', { class: stage.state, title: `${stage.branch}: ${ARRIVAL[stage.state]}` }, h('span', { class: 'strip-dot' }, stage.state === 'arrived' && icon('check')), h('span', { class: 'strip-stage' }, exact(stage.branch)), h('span', { class: 'visually-hidden' }, `: ${ARRIVAL[stage.state]}`))),
        ),
      h(
        'div',
        { class: 'strip-row strip-facts' },
        run,
        strip.version !== undefined && button(`Version ${strip.version}. Open the versions`, { class: 'strip-chip' }, () => open('versions'), icon('tag'), h('span', {}, exact(strip.version))),
        strip.problems > 0 && button(`${strip.problems} to look at. Open the workbench`, { class: 'strip-chip state warn' }, () => open(), icon('problem'), h('span', {}, String(strip.problems))),
        h('span', { class: 'spacer' }),
        button('Open the workbench', { class: 'icon-btn', title: 'Open the workbench' }, () => open(), icon('external')),
      ),
      next !== undefined && h('div', { class: 'strip-row strip-next' }, button(next.label, { class: 'secondary small', title: next.why }, () => send({ type: 'workbench', act: 'next' })), h('span', { class: 'muted strip-why' }, exact(next.why))),
    );
  }
}
