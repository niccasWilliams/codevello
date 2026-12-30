// Versions: what this repository takes from elsewhere, how firmly each is held, said in
// words ("moves with every merge", "stays at 1.4.0"), and what is newer. A version is changed
// by picking one. Below it: who uses this repository, and the guided way to replace a version
// that is already out, which first offers the way that breaks nobody.

import type { GitStatus, ProtectedRefs, SyncAnswer, Versions, VersionUse } from '../../shared/workbench';
import type { Intent } from '../../shared/workbenchMessages';
import { gitStatus, protectedRefs, versions as readVersions } from '../../shared/workbenchRead';
import { inVariable, moves, pinWords, plural, tagNote, useStateWords } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set } from '../../webview/dom';
import { openMenu } from '../../webview/menu';
import { field, input, segmented, status } from '../../webview/parts';
import { nextVersion } from './branches';
import { Asks, calledOff, failureOf, keep, kept } from './host';
import { block, Drawn, nothing, type Part, partHead, placeLink, reading, type Shell, tag, unread } from './shell';

const KIND: Readonly<Record<VersionUse['kind'], readonly [string, IconName]>> = {
  component: ['Components', 'blocks'],
  include: ['Included files', 'file'],
  image: ['Images', 'layers'],
  package: ['Packages', 'box'],
  module: ['Terraform modules', 'blocks'],
  provider: ['Terraform providers', 'plug'],
};

/** What the two kinds of Terraform are, for somebody who never used it. */
const ABOUT: Readonly<Partial<Record<VersionUse['kind'], string>>> = {
  module: 'Building blocks that the stacks here call. A call without a version takes the newest at every init.',
  provider: 'The plug-ins Terraform talks to a cloud with. What the lock file holds is what runs, whatever range is written.',
};

const STATE: Readonly<Record<VersionUse['state'], readonly [IconName, string]>> = {
  current: ['check', 'ok'],
  outdated: ['clock', 'warn'],
  moving: ['cycle', 'warn'],
  missing: ['cross', 'err'],
  unknown: ['minus', 'none'],
};

/** Whether a use is worth a look: something is newer, missing, or changes by itself. */
export function needsLook(use: VersionUse): boolean {
  return use.state === 'outdated' || use.state === 'missing' || use.state === 'moving';
}

export class VersionsPart implements Part {
  readonly element = h('div', { class: 'part versions-part' });
  private data: Versions | undefined;
  private refs: ProtectedRefs | undefined;
  private git: GitStatus | undefined;
  /** How the tags here stand against the server: said next to a version one is about to choose. */
  private sync: SyncAnswer | undefined;
  private only: 'all' | 'look' = kept()['versionsOnly'] === 'look' ? 'look' : 'all';
  private replacing = false;
  private old = true;
  private visible = false;
  private seq = 0;
  private readonly drawn = new Drawn();
  private wanted: string | undefined;
  private readonly slot = h('div', { class: 'change-slot' });
  private readonly rescue = h('div', { class: 'change-slot' });

  private readonly asks = new Asks();

  constructor(private readonly shell: Shell) {}

  show(): void {
    this.visible = true;
    if (this.data === undefined || this.old) {
      void this.load();
    }
  }

  hide(): void {
    this.visible = false;
    this.leave();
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
    if (this.visible) {
      void this.load();
    }
  }

  intent(intent: Intent): void {
    if (intent.kind === 'changeVersion') {
      this.wanted = intent.use;
      if (this.data !== undefined) {
        this.follow();
      }
    } else if (intent.kind === 'change') {
      this.shell.change(intent.request, this.slot);
    }
  }

  /** Brings the use somebody asked about into sight, and opens the choice for it. */
  private follow(): void {
    const id = this.wanted;
    this.wanted = undefined;
    if (id === undefined) {
      return;
    }
    const row = [...this.element.querySelectorAll<HTMLElement>('.use')].find((entry) => entry.dataset['id'] === id);
    row?.scrollIntoView({ block: 'center' });
    row?.classList.add('asked');
    row?.querySelector<HTMLButtonElement>('.use-change')?.focus();
  }

  private head(): HTMLElement {
    return partHead('Versions', 'What this repository takes from elsewhere, how firmly each is held, and what is newer.');
  }

  private async load(): Promise<void> {
    const seq = ++this.seq;
    this.old = false;
    if (this.data === undefined) {
      set(this.element, this.head(), reading('the versions'));
    }
    try {
      const data = readVersions(await this.asks.read('repo/versions'));
      const [refs, git] = await Promise.all([this.asks.read('gitlab/refs').then(protectedRefs, () => undefined), this.asks.read('git/status').then(gitStatus, () => undefined)]);
      if (seq !== this.seq) {
        return;
      }
      // Nothing waits for the comparison with the server: it is read when a version is chosen.
      this.shell.sync().then(
        (sync) => {
          if (seq === this.seq) {
            this.sync = sync;
          }
        },
        () => undefined,
      );
      // The same facts again: every row and button stays the one it was.
      if (this.drawn.changed(data, refs, git, this.shell.gitlab())) {
        [this.data, this.refs, this.git] = [data, refs, git];
        this.draw();
      }
      this.follow();
    } catch (error) {
      if (calledOff(error)) {
        // Called off, by leaving or by the editor: nothing is said, and it is asked again when shown.
        this.old = true;
      } else if (seq === this.seq) {
        this.data = undefined;
        this.drawn.forget();
        set(this.element, this.head(), unread(this.shell, failureOf(error), () => void this.load(), 'versions'));
      }
    }
  }

  private pick(use: VersionUse, anchor: HTMLElement): void {
    const choices = use.available.filter((version) => version !== use.written);
    openMenu({
      label: `Version of ${use.name}`,
      anchor,
      search: use.available.length > 8 || use.kind === 'image',
      searchLabel: use.kind === 'image' ? 'A tag, or another image' : 'A version',
      // What is not in the list can be typed: a tag the list does not know yet.
      ownValue: (typed) => (typed.trim() === '' ? undefined : typed.trim()),
      groups: [
        {
          name: choices.length === 0 ? 'No other versions are known. Type one.' : 'Pinned: stays until you change it',
          entries: choices.slice(0, 60).map((version) => ({ value: version, name: version, ...(version === use.newest ? { meta: 'newest' } : {}) })),
        },
      ],
      ...(use.written === undefined ? {} : { current: use.written }),
      onPick: (value) => {
        // For an image, something with a slash or a colon is another image altogether.
        const whole = use.kind === 'image' && /[/:]/.test(value);
        this.shell.change({ kind: 'repo.changeVersion', use: use.id, ...(whole ? { image: value } : { to: value }) }, this.slot);
      },
    });
  }

  private row(use: VersionUse): HTMLElement {
    const [sign, tone] = STATE[use.state];
    const moving = moves(use) && !inVariable(use);
    const newest = use.newest;
    const quick = use.state === 'outdated' && newest !== undefined;
    return h(
      'li',
      { class: `row use ${use.state}`, 'data-id': use.id },
      h(
        'div',
        { class: 'row-main' },
        h('div', { class: 'row-title' }, h('code', { class: 'row-name', title: use.name }, exact(use.name)), use.written !== undefined && h('code', { class: 'use-written' }, exact(use.written))),
        h(
          'div',
          { class: 'row-facts' },
          h('span', { class: `pin ${moving ? 'moving' : 'fixed'}` }, icon(inVariable(use) ? 'sliders' : moving ? 'cycle' : 'pin'), h('span', {}, pinWords(use))),
          // What moves says so in how it is held: the same words twice would only be longer.
          use.state !== 'moving' && h('span', { class: `state ${tone}` }, icon(sign), h('span', {}, useStateWords(use))),
          placeLink(this.shell, use.place),
        ),
      ),
      h(
        'div',
        { class: 'row-ways' },
        quick && button(`Take ${newest}`, { class: 'secondary small', 'aria-label': `Change ${use.name} to ${newest}` }, () => this.shell.change({ kind: 'repo.changeVersion', use: use.id, to: newest }, this.slot)),
        !inVariable(use) && button(`Change the version of ${use.name}`, { class: 'picker use-change', 'aria-haspopup': 'listbox' }, (event) => this.pick(use, event.currentTarget as HTMLElement), h('span', { class: 'picker-label' }, moving ? 'Pin it' : 'Change'), icon('down')),
      ),
    );
  }

  /**
   * Replacing a version that is out. The way that breaks nobody stands first and looks the
   * same as the other: a new version with the fix. Only below it, the replacement itself.
   */
  private emergency(): HTMLElement {
    const tags = this.refs?.tags ?? [];
    const latest = tags[0]?.name;
    const patch = nextVersion(latest, 'patch');
    const head = this.git?.head ?? '';
    let chosen = latest ?? '';
    const commit = input(head, { 'aria-label': 'Commit the version should be', spellcheck: 'false' });
    const pickTag = button('Version to replace', { class: 'picker', 'aria-haspopup': 'listbox' }, (event) => {
      openMenu({
        label: 'Version to replace',
        anchor: event.currentTarget as HTMLElement,
        search: tags.length > 8,
        groups: [
          {
            name: 'Published versions',
            entries: tags.slice(0, 80).map((entry) => {
              // A version that is another commit on this machine is said so where it is chosen.
              const meta = [entry.protected ? 'protected' : '', tagNote(this.sync, entry.name)].filter((part) => part !== '').join(', ');
              return { value: entry.name, name: entry.name, ...(meta === '' ? {} : { meta }) };
            }),
          },
        ],
        current: chosen,
        onPick: (value) => {
          chosen = value;
          label.textContent = value;
        },
      });
    });
    const label = h('span', { class: 'picker-label' }, chosen);
    set(pickTag, label, icon('down'));
    const signedIn = this.shell.gitlab()?.signedIn === true;
    if (!this.replacing) {
      return block(
        'When a published version is broken',
        h('p', { class: 'muted' }, 'A version that is out is used by others exactly as it is. There are two ways to mend it, and one of them breaks nobody.'),
        h('div', { class: 'form-actions' }, button('Show Both Ways', { class: 'secondary' }, () => {
          this.replacing = true;
          this.draw();
          this.element.querySelector<HTMLElement>('.ways')?.scrollIntoView({ block: 'nearest' });
        })),
      );
    }
    return block(
      'When a published version is broken',
      h(
        'ol',
        { class: 'ways' },
        h(
          'li',
          { class: 'way' },
          h('h4', {}, tag('safer', 'shield', 'ok'), 'Publish the fix as a new version'),
          h('p', {}, patch === '' || latest === undefined ? 'The broken version stays as it is. Whoever uses it takes the new one when they are ready.' : `${latest} stays as it is, and ${patch} carries the fix. Whoever uses ${latest} takes the new one when they are ready, and nothing changes under a pipeline that runs right now.`),
          h('div', { class: 'form-actions' }, button(patch === '' ? 'New Version' : `New Version ${patch}`, { class: 'primary' }, () => (patch === '' ? this.shell.go('branches', { kind: 'newTag' }) : this.shell.change({ kind: 'git.newTag', name: patch }, this.rescue)))),
        ),
        h(
          'li',
          { class: 'way' },
          h('h4', {}, tag('replaces', 'problem', 'warn'), 'Put another commit under the same version'),
          h('p', {}, 'The name stays and what is behind it changes, for everybody at once and without a sign. Caches may keep the old one for a while. Right only when the version must not be used as it is, and a new number is not possible.'),
          !signedIn
            ? h('div', { class: 'working-line' }, status('info', 'This is done on the server, so it needs GitLab.'), button('Sign In', { class: 'secondary small' }, () => this.shell.signIn()))
            : tags.length === 0
              ? status('info', 'No version has been published from this repository yet.')
              : h(
                  'div',
                  { class: 'fields' },
                  field('Version', pickTag),
                  field('Commit it should be', commit, head === '' ? 'The full id of the commit.' : 'Filled in with the commit you are on. Paste another full id to use that.'),
                  h(
                    'div',
                    { class: 'form-actions' },
                    button('Look at What It Would Do', { class: 'secondary' }, () => {
                      if (chosen !== '' && commit.value.trim() !== '') {
                        this.shell.change({ kind: 'gitlab.replaceVersion', tag: chosen, commit: commit.value.trim() }, this.rescue);
                      }
                    }),
                  ),
                ),
        ),
      ),
      this.rescue,
      h('div', { class: 'form-actions' }, button('Put This Away', { class: 'quiet' }, () => {
        this.replacing = false;
        this.draw();
      })),
    );
  }

  private draw(): void {
    const data = this.data;
    if (data === undefined) {
      return;
    }
    const look = data.uses.filter(needsLook);
    const shown = this.only === 'look' ? look : data.uses;
    const outdated = data.uses.filter((use) => use.state === 'outdated' || use.state === 'missing').length;
    const moving = data.uses.filter((use) => use.state === 'moving').length;
    const kinds = (Object.keys(KIND) as VersionUse['kind'][]).map((kind) => ({ kind, uses: shown.filter((use) => use.kind === kind) })).filter((group) => group.uses.length > 0);
    const summary = h(
      'div',
      { class: 'versions-bar' },
      h('span', {}, plural(data.uses.length, 'thing', 'things'), ' taken from elsewhere'),
      outdated > 0 && h('span', { class: 'state warn' }, icon('clock'), h('span', {}, `${outdated} behind`)),
      moving > 0 && h('span', { class: 'state warn' }, icon('cycle'), h('span', {}, `${moving} not pinned`)),
      data.uses.length > 0 && look.length === 0 && h('span', { class: 'state ok' }, icon('check'), h('span', {}, 'All pinned and up to date')),
      h('span', { class: 'spacer' }),
      look.length > 0 &&
        segmented('Which to show', [{ value: 'all', name: `All (${data.uses.length})` }, { value: 'look', name: `Worth a look (${look.length})` }], this.only, (value) => {
          this.only = value === 'look' ? 'look' : 'all';
          keep({ versionsOnly: this.only });
          this.draw();
        }),
    );
    const users = data.users;
    set(this.element, 
      this.head(),
      data.uses.length === 0 ? nothing('box', 'This repository takes nothing from elsewhere that has a version.', h('p', { class: 'muted' }, 'Components, included files, images and packages named in the pipeline appear here.')) : summary,
      this.slot,
      ...kinds.map(({ kind, uses }) =>
        h(
          'section',
          { class: 'block', 'data-kind': kind },
          h('h3', {}, icon(KIND[kind][1]), KIND[kind][0], h('span', { class: 'muted' }, String(uses.length))),
          ABOUT[kind] !== undefined && h('p', { class: 'muted block-about' }, ABOUT[kind], ' ', button('Show the stacks on the map', { class: 'link' }, () => this.shell.go('map'), 'See them on the map')),
          h('ul', { class: 'rows' }, ...uses.map((use) => this.row(use))),
        ),
      ),
      block(
        `Who uses this repository (${users.length})`,
        users.length === 0
          ? nothing('user', 'No repository on this machine uses this one.')
          : h(
              'ul',
              { class: 'rows' },
              ...users.map((user) =>
                h(
                  'li',
                  { class: 'row' },
                  h(
                    'div',
                    { class: 'row-main' },
                    h('div', { class: 'row-title' }, icon('repo'), h('code', { class: 'row-name' }, exact(user.project)), user.use.written !== undefined && h('code', { class: 'use-written' }, exact(user.use.written))),
                    h('div', { class: 'row-facts' }, h('span', { class: `pin ${moves(user.use) ? 'moving' : 'fixed'}` }, icon(moves(user.use) ? 'cycle' : 'pin'), h('span', {}, pinWords(user.use))), placeLink(this.shell, user.use.place)),
                  ),
                  h('div', { class: 'row-ways' }, button(`Open ${user.project} in a new window`, { class: 'link' }, () => this.shell.open({ path: user.folder }), 'Open')),
                ),
              ),
            ),
        h('p', { class: 'muted' }, 'Only repositories on this machine are looked at. Others on the server may use it too.'),
      ),
      this.emergency(),
    );
  }
}
