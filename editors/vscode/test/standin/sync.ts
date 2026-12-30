// The stand-in's checkout against its server: a tag that is only here, one that names another
// commit, a branch that is behind, one whose counterpart was deleted. Each way that is offered
// can be taken, and the picture is another one afterwards.

import type { ActionRequest, Outcome, Preview, SyncAnswer, SyncEntry, SyncGroup, SyncSide, SyncState, SyncWay } from '../../src/shared/workbench';

/** What the stand-in is like right now, as far as the comparison needs it. */
export interface SyncScene {
  readonly host: string;
  /** The branch one is on, and how many of its commits are not pushed. */
  readonly branch: string;
  readonly unpushed: number;
  /** The versions the server has, newest first. */
  readonly tags: readonly string[];
  /** Branches made here and not pushed. */
  readonly extraBranches: readonly string[];
  readonly empty: boolean;
  /** Why the server cannot be asked, if it cannot. */
  readonly unseen?: { readonly reason: string; readonly message: string };
  /** Whether the token may replace a version on the server. */
  readonly acts: boolean;
}

const FEATURE = 'feature/SHOP-412-retry-payments';
const MERGED = 'fix/SHOP-398-rounding';
const LONG = 'feature/SHOP-377-a-very-long-name-for-a-branch-that-somebody-typed-in-a-hurry-and-never-shortened';
const LAST_FETCH = '2031-03-04T09:12:00Z';

const id = (short: string): string => short.padEnd(40, '0');
const side = (short: string, subject: string, date: string): SyncSide => ({ commit: id(short), subject, date });

/** A state in a word or two, as the program writes it. */
const LABELS: Readonly<Record<SyncState, string>> = {
  same: 'The same',
  onlyHere: 'Only here',
  onlyThere: 'Only on the server',
  differs: 'Another commit',
  ahead: 'Not pushed yet',
  behind: 'Server is newer',
  diverged: 'Both sides changed',
  unfetched: 'Newer, not fetched',
  gone: 'Deleted on server',
  unknown: 'Not compared',
};

/** The sentence about a group, as the program writes it. */
function said(kind: 'tag' | 'branch', state: SyncState, amount: number, asked: boolean): string {
  const one = amount === 1;
  const names = `${amount} ${kind}${one ? '' : kind === 'branch' ? 'es' : 's'}`;
  const was = one ? 'was' : 'were';
  const is = asked ? (one ? 'is' : 'are') : was;
  const old = asked ? '' : ' when last fetched';
  switch (state) {
    case 'same':
      return asked ? `${names} ${is} the same here and on the server` : `${names} ${was} the same when last fetched`;
    case 'onlyHere':
      return `${names} ${is} only here${old}`;
    case 'onlyThere':
      return `${names} ${is} only on the server${old}`;
    case 'differs':
      return `${names} ${one ? 'names' : 'name'} another commit on the server`;
    case 'ahead':
      return `${names} ${is} ahead of the server${old}`;
    case 'behind':
      return `${names} ${is} behind the server${old}`;
    case 'gone':
      return `${names} ${was} deleted on the server`;
    default:
      return `${names} could not be compared`;
  }
}

export class StandInSync {
  /** Tags of this machine that the server does not have, and the one that names another commit here. */
  private onlyHere = ['2.9.0'];
  private moved = ['2.7.2'];
  private notFetched = ['2.8.1'];
  private mainBehind = 4;
  private mergedHere = true;
  private readonly fetched = new Set<string>();
  private readonly pushed = new Set<string>();

  /** A branch was deleted on this machine. */
  deleted(name: string): void {
    if (name === MERGED) {
      this.mergedHere = false;
    }
  }

  answer(scene: SyncScene): SyncAnswer {
    if (scene.empty) {
      const main: SyncEntry = { name: 'main', here: { commit: id('5d0f3aa') }, there: { commit: id('5d0f3aa') }, ahead: 0, behind: 0, current: true, ways: [] };
      return { remote: 'origin', basis: 'server', tags: [], branches: [this.group('branch', 'same', [main], true)], differences: 0, notes: [] };
    }
    const asked = scene.unseen === undefined;
    const way = (label: string, about: string, action: ActionRequest): SyncWay[] => (asked ? [{ label, about, action }] : []);
    const push = (name: string): SyncWay[] => way('Push', `Push ${name} to the server`, name === scene.branch ? { kind: 'git.push' } : { kind: 'git.pushBranch', name });
    const same = (name: string, short: string): SyncEntry => ({ name, here: { commit: id(short) }, there: { commit: id(short) }, ahead: 0, behind: 0, current: name === scene.branch, ways: [] });

    const feature: SyncEntry = {
      name: FEATURE,
      here: side('a81c0de', 'Retry a payment that timed out', '2031-03-04T08:41:00Z'),
      there: side('77e0b1f', 'Add the retry policy', '2031-03-03T16:02:00Z'),
      ahead: scene.unpushed,
      behind: 0,
      current: scene.branch === FEATURE,
      ways: scene.branch === FEATURE ? push(FEATURE) : way('Push', `Push ${FEATURE} to the server`, { kind: 'git.pushBranch', name: FEATURE }),
    };
    const main: SyncEntry = {
      name: 'main',
      here: side('31ab0c2', 'Release 2.7.3', '2031-02-20T10:02:00Z'),
      there: side('5d0f3aa', 'Release 2.8.0', '2031-02-27T10:02:00Z'),
      ahead: 0,
      behind: this.mainBehind,
      current: scene.branch === 'main',
      protected: 'Protected on the server. Who may push: No one.',
      ways: way('Catch Up', 'Move main forward to where the server is', { kind: 'git.forwardBranch', name: 'main', to: id('5d0f3aa') }),
    };
    const merged: SyncEntry = {
      name: MERGED,
      here: side('9c1e77b', 'Round a price to the cent', '2031-02-20T13:30:00Z'),
      ahead: 0,
      behind: 0,
      current: false,
      ways: way('Delete Here', `Delete ${MERGED} on this machine`, { kind: 'git.deleteBranch', name: MERGED }),
    };
    const extra = scene.extraBranches.map((name): SyncEntry => (this.pushed.has(name) ? same(name, 'c0ffee1') : { name, here: side('c0ffee1', 'Start the branch', '2031-03-04T09:20:00Z'), ahead: 0, behind: 0, current: name === scene.branch, ways: push(name) }));
    const theirs = ['test', LONG].filter((name) => !this.fetched.has(name)).map((name): SyncEntry => ({ name, there: { commit: id(name === 'test' ? 'e4f5a6b' : '0b5e55e') }, ahead: 0, behind: 0, current: false, ways: way('Fetch', `Fetch ${name} from the server`, { kind: 'git.fetchBranch', name }) }));
    const sameBranches = [same('dev', '77aa01c'), ...[...this.fetched].map((name) => same(name, 'e4f5a6b')), ...extra.filter((entry) => entry.there !== undefined), ...(this.mainBehind === 0 ? [same('main', '5d0f3aa')] : []), ...(scene.unpushed === 0 ? [{ ...same(FEATURE, 'a81c0de'), current: scene.branch === FEATURE }] : [])];
    const branches = [
      this.group('branch', 'ahead', scene.unpushed > 0 ? [feature] : [], asked),
      this.group('branch', 'behind', this.mainBehind > 0 ? [main] : [], asked),
      this.group('branch', 'onlyHere', extra.filter((entry) => entry.there === undefined), asked),
      this.group('branch', 'gone', asked && this.mergedHere ? [merged] : [], asked),
      this.group('branch', 'onlyThere', asked ? theirs : [], asked),
      this.group('branch', 'same', asked || !this.mergedHere ? sameBranches : [...sameBranches, { ...merged, there: merged.here as SyncSide, ways: [] }], asked),
    ].filter((group) => group.entries.length > 0);

    const replace = (name: string, commit: string): SyncWay[] => (scene.acts ? [{ label: 'Replace on the Server\u2026', about: `Replace ${name} on the server with the one here`, action: { kind: 'gitlab.replaceVersion', tag: name, commit } }] : []);
    const tags = asked
      ? [
          this.group(
            'tag',
            'differs',
            this.moved.map((name): SyncEntry => ({
              name,
              here: side('0d1ffe2', 'Fix the rounding of a refund', '2031-01-29T11:12:00Z'),
              there: side('31ab0c2', 'Release 2.7.2', '2031-01-27T10:02:00Z'),
              ahead: 0,
              behind: 0,
              current: false,
              protected: 'Protected on the server. Who may create it: Maintainers.',
              ways: [{ label: "Use the Server's", about: `Replace ${name} here with the one of the server`, action: { kind: 'git.fetchTag', name, commit: id('31ab0c2'), replace: true } }, ...replace(name, id('0d1ffe2'))],
            })),
            true,
          ),
          this.group(
            'tag',
            'onlyHere',
            this.onlyHere.map((name): SyncEntry => ({
              name,
              here: side('a81c0de', 'Retry a payment that timed out', '2031-03-04T08:41:00Z'),
              ahead: 0,
              behind: 0,
              current: false,
              protected: 'Protected on the server. Who may create it: Maintainers.',
              ways: [
                { label: 'Push', about: `Push the tag ${name} to the server`, action: { kind: 'git.pushTag', name, protection: 'Protected on the server. Who may create it: Maintainers.' } },
                { label: 'Delete Here', about: `Delete the tag ${name} on this machine`, action: { kind: 'git.deleteTag', name } },
              ],
            })),
            true,
          ),
          this.group(
            'tag',
            'onlyThere',
            this.notFetched.map((name): SyncEntry => ({ name, there: side('b7d4e90', 'Release 2.8.1', '2031-03-03T17:40:00Z'), ahead: 0, behind: 0, current: false, ways: [{ label: 'Fetch', about: `Fetch the tag ${name} from the server`, action: { kind: 'git.fetchTag', name, commit: id('b7d4e90') } }] })),
            true,
          ),
          this.group(
            'tag',
            'same',
            scene.tags.filter((name) => !this.moved.includes(name)).map((name, index) => same(name, ['5d0f3aa', '9c1e77b', '31ab0c2', 'e4f5a6b'][index] ?? '0a0a0a0')),
            true,
          ),
        ].filter((group) => group.entries.length > 0)
      : [];
    const loud = [...branches, ...tags].filter((group) => !group.quiet);
    return {
      remote: 'origin',
      basis: asked ? 'server' : 'lastFetch',
      ...(scene.unseen === undefined ? {} : { unseen: scene.unseen }),
      lastFetch: LAST_FETCH,
      tags,
      branches,
      differences: asked ? loud.reduce((sum, group) => sum + group.entries.length, 0) : 0,
      notes: asked ? [] : ['Tags are compared only once the server was asked.'],
    };
  }

  private group(kind: 'tag' | 'branch', state: SyncState, entries: SyncEntry[], asked: boolean): SyncGroup {
    const quiet = state === 'same' || (kind === 'branch' && state === 'onlyThere');
    return { state, text: said(kind, state, entries.length, asked), label: LABELS[state], quiet, entries, more: 0 };
  }

  /** What one of the changes that put a difference right would do, and what doing it leaves behind. */
  preview(request: ActionRequest, scene: SyncScene): { readonly preview: Preview; readonly run: () => Outcome } | undefined {
    const name = typeof request['name'] === 'string' ? request['name'] : '';
    const make = (care: Preview['care'], title: string, button: string, steps: Preview['steps'], undo: string | null, warnings: string[] = []): Preview => ({ title, care, steps, warnings, blocked: null, undo, button, confirm: null });
    switch (request.kind) {
      case 'git.pushTag':
        return {
          preview: make('shared', `Push tag \`${name}\``, 'Push tag', [{ text: `Send the tag \`${name}\` to \`origin\`. It names a81c0de000 Retry a payment that timed out (Robin Example). The server is asked first: if it has a tag of that name by then, nothing is sent. Nothing changes on this machine.`, detail: `git push origin refs/tags/${name}` }], null, [
            'The pipeline for tags starts by itself. If it publishes something, such as a release or a package, others can use it at once.',
            'Protected on the server. Who may create it: Maintainers. If that leaves you out, the server refuses the push and nothing changes.',
          ]),
          run: () => {
            this.onlyHere = this.onlyHere.filter((tag) => tag !== name);
            return { text: `\`${name}\` is on the server.`, url: `https://${scene.host}/shop/checkout-service/-/pipelines/8126` };
          },
        };
      case 'git.deleteTag':
        return {
          preview: make('safe', `Delete tag \`${name}\` here`, 'Delete tag', [{ text: 'Keep what it names under a name of its own.', detail: null }, { text: `Delete the tag \`${name}\` on this machine. It names a81c0de000 Retry a payment that timed out (Robin Example). The server is not asked and not changed.`, detail: `git tag -d ${name}` }], `Create it again: git tag ${name} a81c0de000. The kept copy does not expire.`),
          run: () => {
            this.onlyHere = this.onlyHere.filter((tag) => tag !== name);
            return { text: `\`${name}\` is deleted on this machine. What it named is kept as \`refs/codevello/backup/tags/${name}/1930468440-1\`.` };
          },
        };
      case 'git.fetchTag': {
        if (request['replace'] === true) {
          return {
            preview: make(
              'safe',
              `Use the server's \`${name}\``,
              'Replace Mine',
              [{ text: 'Keep the tag as it is here under a name of its own.', detail: null }, { text: `Make \`${name}\` on this machine what \`origin\` has. The server, your branches and your files stay as they are. If the server names another commit by then, nothing is done.`, detail: `git fetch origin +refs/tags/${name}:refs/tags/${name}` }],
              `Set it back: git tag --force ${name} 0d1ffe2000. The kept copy does not expire.`,
              [`Here \`${name}\` names 0d1ffe2000 Fix the rounding of a refund (Robin Example).\nOn the server it names 31ab0c2000 Release 2.7.2 (Kim Sample).`],
            ),
            run: () => {
              this.moved = this.moved.filter((tag) => tag !== name);
              return { text: `\`${name}\` is what the server has. What it was here is kept as \`refs/codevello/backup/tags/${name}/1930468440-1\`.` };
            },
          };
        }
        return {
          preview: make('safe', `Fetch tag \`${name}\``, 'Fetch tag', [{ text: `Take the tag \`${name}\` from \`origin\`. It names b7d4e90000, which was not fetched yet. Your branches and files stay as they are. If the server names another commit by then, nothing is done.`, detail: `git fetch origin refs/tags/${name}:refs/tags/${name}` }], `Delete it again: git tag -d ${name}`),
          run: () => {
            this.notFetched = this.notFetched.filter((tag) => tag !== name);
            return { text: `\`${name}\` is here now.` };
          },
        };
      }
      case 'git.fetchBranch':
        return {
          preview: make('safe', `Fetch \`${name}\``, 'Fetch branch', [{ text: `Fetch the newest \`${name}\` from \`origin\`.`, detail: `git fetch origin ${name}` }, { text: `Create the branch \`${name}\` here, following \`origin/${name}\`. Your files and the branch you are on stay as they are.`, detail: `git branch --track ${name} origin/${name}` }], `Delete it again: git branch -d ${name}`),
          run: () => {
            this.fetched.add(name);
            return { text: `\`${name}\` is on this machine now, at the commit the server has.`, next: { text: `Switch to \`${name}\``, why: 'You are still on the branch you were on.', action: { kind: 'git.switchBranch', name }, label: 'Switch' } };
          },
        };
      case 'git.pushBranch':
        return {
          preview: make('shared', `Push \`${name}\``, 'Push', [{ text: `Send \`${name}\` to \`origin\`, where there is no such branch yet.`, detail: `git push origin ${name}:${name}` }], null, ['The pipeline of this repository may start for it on the server.']),
          run: () => {
            this.pushed.add(name);
            return { text: `\`${name}\` is on the server.` };
          },
        };
      case 'git.forwardBranch':
        return {
          preview: make('safe', `Catch up \`${name}\``, 'Catch up', [{ text: `Fetch the newest \`${name}\` from \`origin\`.`, detail: `git fetch origin ${name}` }, { text: `Move \`${name}\` forward by ${this.mainBehind} commits, to 5d0f3aa000. Your files and the branch you are on stay as they are. If the server has moved on by then, nothing is done.`, detail: `git branch -f ${name} 5d0f3aa000` }], `git branch -f ${name} 31ab0c2000`),
          run: () => {
            this.mainBehind = 0;
            return { text: `\`${name}\` is where the server is.` };
          },
        };
      default:
        return undefined;
    }
  }
}
