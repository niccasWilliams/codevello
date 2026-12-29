// Signing in to GitLab: what a token is for, right by right, the choice between looking only
// and acting as well, the page of the server where one is made, and a field for it. The token
// goes to the extension host once and never comes back to the page.

import type { GitlabStatus } from '../../shared/workbench';
import type { TokenScope } from '../../shared/workbenchMessages';
import { gitlabStatus } from '../../shared/workbenchRead';
import { button, exact, h, icon, worded, set } from '../../webview/dom';
import { field, segmented, status } from '../../webview/parts';
import { failureOf, post, signIn, signOut } from './host';

export class SignIn {
  /** Whether the explanations of the rights are open; kept while the choice above changes. */
  private explained = false;
  readonly element = h('section', { class: 'signin', 'aria-label': 'GitLab', tabindex: '-1', hidden: true });
  private scope: TokenScope = 'read_api';
  private again = false;
  private from: HTMLElement | null = null;
  private said: HTMLElement | undefined;

  constructor(
    private readonly current: () => GitlabStatus | undefined,
    /** Called with what the server says now, after signing in or out. */
    private readonly changed: (status: GitlabStatus) => void,
  ) {
    this.element.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        event.stopPropagation();
        this.close();
      }
    });
  }

  get isOpen(): boolean {
    return !this.element.hidden;
  }

  open(): void {
    if (this.element.hidden) {
      this.from = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    }
    this.element.hidden = false;
    this.said = undefined;
    this.draw();
    this.element.scrollIntoView({ block: 'nearest' });
    (this.element.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]') ?? this.element).focus();
  }

  close(): void {
    const held = this.element.contains(document.activeElement);
    this.element.hidden = true;
    this.again = false;
    this.element.replaceChildren();
    if (held && this.from?.isConnected === true) {
      this.from.focus();
    }
  }

  /** Draws anew when what is known about the server changed while this is open. */
  refresh(): void {
    if (this.isOpen && this.element.querySelector('input:focus') === null) {
      this.draw();
    }
  }

  private head(title: string): HTMLElement {
    return h('header', { class: 'signin-head' }, icon('key'), h('h2', {}, exact(title)), button('Close', { class: 'icon-btn' }, () => this.close(), icon('cross')));
  }

  private rights(gitlab: GitlabStatus, scope: TokenScope | undefined): HTMLElement {
    // The names say what a token allows; why each is asked for is shown when wanted, and
    // is there for a screen reader all the time.
    const list = h(
      'ul',
      { class: this.explained ? 'rights explained' : 'rights' },
      ...gitlab.features.map((feature) => {
        // With a scope chosen: what that token would allow. Without: what the token there is does.
        const has = scope === undefined ? feature.available : scope === 'api' || feature.scope === 'read_api';
        return h(
          'li',
          { class: has ? 'has' : 'lacks' },
          icon(has ? 'check' : 'minus'),
          h('div', {}, h('strong', {}, exact(feature.name)), h('span', { class: 'visually-hidden' }, has ? ': included. ' : ': not included. '), h('span', { class: 'muted right-why' }, ...worded(feature.why))),
          h('code', { class: 'right-scope' }, feature.scope),
        );
      }),
    );
    const more = button(this.explained ? 'Hide the explanations' : 'What each one is for', { class: 'link small', 'aria-expanded': String(this.explained) }, () => {
      this.explained = !this.explained;
      list.classList.toggle('explained', this.explained);
      more.setAttribute('aria-expanded', String(this.explained));
      more.textContent = this.explained ? 'Hide the explanations' : 'What each one is for';
    });
    return h('div', { class: 'rights-box' }, list, more);
  }

  private form(gitlab: GitlabStatus, host: string): HTMLElement[] {
    const token = h('input', { type: 'password', class: 'signin-token', autocomplete: 'off', spellcheck: 'false', placeholder: 'glpat-\u2026' });
    const feedback = h('div', { class: 'feedback', 'aria-live': 'polite' });
    const go = button('Sign In', { class: 'primary', disabled: true }, () => {
      const value = token.value;
      go.disabled = true;
      go.classList.add('busy');
      // The field is emptied at once: the token is on its way and has no business staying here.
      token.value = '';
      signIn(host, value).then(
        (answer) => {
          const now = gitlabStatus(answer);
          this.again = false;
          this.changed(now);
          this.said = now.signedIn ? status('ok', `Signed in${now.user === undefined ? '' : ` as ${now.user}`}.`) : status('warn', now.problem ?? 'The server did not accept this token.');
          this.draw();
          this.element.focus();
        },
        (error: unknown) => {
          go.classList.remove('busy');
          const failure = failureOf(error);
          set(feedback, status(failure.reason === 'offline' ? 'warn' : 'err', ...worded(failure.message)));
          token.focus();
        },
      );
    });
    token.addEventListener('input', () => {
      go.disabled = token.value.trim() === '';
    });
    token.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' && !go.disabled) {
        go.click();
      }
    });
    const rights = h('div', {}, this.rights(gitlab, this.scope));
    return [
      field(
        'What should the token allow?',
        segmented(
          'What the token allows',
          [
            { value: 'read_api', name: 'Look only', description: 'Pipelines, logs, protection. Changes nothing on the server.' },
            { value: 'api', name: 'Look and act', description: 'Also retry jobs and create merge requests, each after a preview.' },
          ],
          this.scope,
          (value) => {
            this.scope = value === 'api' ? 'api' : 'read_api';
            set(rights, this.rights(gitlab, this.scope));
          },
        ),
        'You can start with looking and take a wider token later.',
      ),
      rights,
      h(
        'ol',
        { class: 'signin-steps' },
        h(
          'li',
          {},
          h('span', {}, 'Make a token on the server. The page opens with the name and the right filled in.'),
          gitlab.tokenPage === undefined
            ? h('span', { class: 'muted' }, 'In GitLab: your avatar, Preferences, Access tokens.')
            : button(`Open the token page of ${host}`, { class: 'secondary with-icon' }, () => post({ type: 'tokenPage', scope: this.scope }), 'Open the Token Page', icon('external')),
        ),
        h('li', {}, field('Paste the token here', token, ['Kept in the credential store of this system and sent to ', h('code', {}, exact(host)), ' only.']), h('div', { class: 'form-actions' }, go, this.again && button('Cancel', { class: 'quiet' }, () => {
          this.again = false;
          this.draw();
        })), feedback),
      ),
    ];
  }

  private draw(): void {
    const gitlab = this.current();
    const host = gitlab?.host;
    if (gitlab === undefined || host === undefined) {
      set(this.element, 
        this.head('GitLab'),
        status('info', gitlab === undefined ? 'What server this repository is on is not known yet.' : 'This repository has no remote on a GitLab server.'),
        h('p', { class: 'muted' }, 'Everything that is read from the files on this machine works without one: the map, the pipeline as written, versions and branches. Pipelines as they ran, logs and protection come from the server.'),
      );
      return;
    }
    const said = this.said;
    const problem = gitlab.problem !== undefined && status('warn', ...worded(gitlab.problem));
    if (!gitlab.signedIn || this.again) {
      set(this.element, 
        this.head(this.again ? `Another token for ${host}` : `Sign in to ${host}`),
        !this.again && h('p', { class: 'muted' }, 'With a token the workbench shows pipelines as they run, the log of a failed job and what is protected. Everything read from files works without it.'),
        said,
        problem,
        ...this.form(gitlab, host),
      );
      return;
    }
    const lacking = gitlab.features.some((feature) => !feature.available);
    set(this.element, 
      this.head(host),
      said ?? status('ok', `Signed in${gitlab.user === undefined ? '' : ` as ${gitlab.user}`}.`),
      problem,
      gitlab.expires !== undefined && h('p', { class: 'muted' }, 'The token runs out on ', exact(gitlab.expires.slice(0, 10)), '.'),
      this.rights(gitlab, undefined),
      h(
        'div',
        { class: 'form-actions' },
        button(lacking ? 'Use a Token That May More' : 'Use Another Token', { class: 'secondary' }, () => {
          this.again = true;
          this.scope = lacking ? 'api' : this.scope;
          this.said = undefined;
          this.draw();
        }),
        button('Sign Out', { class: 'quiet' }, () => {
          signOut(host).then(
            (answer) => {
              if (typeof answer === 'object' && answer !== null && 'declined' in answer) {
                return;
              }
              this.changed(gitlabStatus(answer));
              this.said = status('info', 'Signed out. The token is gone from this machine.');
              this.draw();
            },
            (error: unknown) => {
              this.said = status('err', ...worded(failureOf(error).message));
              this.draw();
            },
          );
        }),
      ),
    );
  }
}
