// MCP servers: what is connected, what it costs in every request, and the ways to add
// one: by a form, or by pasting what another program uses.

import { plural, tokens } from '../../shared/format';
import { Latest } from '../../shared/latest';
import { count, isRecord, list, record, text, texts } from '../../shared/read';
import { call, Refused, said } from './host';
import { button, during, exact, Feedback, field, fold, h, heading, icon, input, locked, reading, segmented, set, status, toggle, type Tone, unread, worded } from './ui';

type Server = Record<string, unknown>;

interface Pair {
  name: string;
  value: string;
  secret: boolean;
  /** A value is kept already, and stays unless another is typed. */
  stored: boolean;
}

const STATE: Readonly<Record<string, readonly [Tone | 'off', string]>> = {
  disabled: ['off', 'Switched off'],
  idle: ['off', 'Saved, not in use in this chat'],
  starting: ['busy', 'Connecting'],
  connected: ['ok', 'Connected'],
  signInRequired: ['warn', 'Sign-in needed'],
  error: ['err', 'Not connected'],
};

const nameOf = (server: Server): string => text(server['name']) ?? '';

function pairs(value: unknown): Pair[] {
  return list(value).map(record).map((pair) => ({
    name: text(pair['name']) ?? '',
    value: text(pair['value']) ?? '',
    secret: pair['secret'] === true || pair['inPlainText'] === true,
    stored: pair['stored'] === true || pair['inPlainText'] === true,
  }));
}

/** Pairs as a request carries them: one whose stored value stays is sent by its name alone. */
function sentPairs(all: readonly Pair[]): Record<string, unknown>[] {
  return all
    .filter((pair) => pair.name.trim() !== '')
    .map((pair) => (pair.value === '' && pair.stored ? { name: pair.name.trim() } : { name: pair.name.trim(), value: pair.value, ...(pair.secret ? { secret: true } : {}) }));
}

function exactly(value: string, tag: 'code' | 'span' = 'code'): HTMLElement {
  const element = h(tag, {});
  element.appendChild(exact(value));
  return element;
}

export class McpServers {
  readonly element = h('div', { class: 'section' });
  private servers: Server[] = [];
  private searched = false;
  private view: 'list' | 'form' | 'import' = 'list';
  private readonly open = new Set<string>();
  /** Servers whose sign-in waits for the browser, with what to say meanwhile. */
  private readonly signingIn = new Map<string, string>();
  private readonly feedback = new Feedback();
  /** The list was read at least once, so reading it again changes nothing in sight. */
  private read = false;
  private readonly latest = new Latest();
  /** Servers whose sign-in ended before the page heard that it had begun. */
  private readonly signInOver = new Set<string>();

  constructor(private readonly canImport: () => boolean, private readonly remote: () => boolean) {}

  async load(): Promise<void> {
    if (!this.read) {
      reading(this.element, heading('MCP Servers'), 'the servers');
    }
    try {
      await this.latest.read(
        () => call('mcp/list'),
        (said_) => {
          const answer = record(said_);
          this.read = true;
          this.servers = list(answer['servers']).map(record);
          this.searched = answer['toolsAreSearched'] === true;
          if (this.view === 'list') {
            this.drawList();
          }
        },
      );
    } catch (error) {
      if (this.view !== 'list') {
        // A form that was opened meanwhile stays.
        return;
      }
      this.element.replaceChildren(heading('MCP Servers'), unread(error, () => void this.load()));
    }
  }

  /** The program said that a server changed, or that a sign-in ended. */
  told(method: string, params: unknown): void {
    const said_ = record(params);
    const name = text(said_['name']) ?? '';
    if (method === 'mcp/changed') {
      this.latest.tell();
      const at = this.servers.findIndex((server) => nameOf(server) === name);
      if (isRecord(said_['server'])) {
        if (at >= 0) {
          this.servers[at] = said_['server'];
        } else {
          this.servers.push(said_['server']);
        }
      } else if (at >= 0) {
        this.servers.splice(at, 1);
      }
    } else if (method === 'mcp/login_finished') {
      this.signingIn.delete(name);
      const outcome = text(said_['outcome']);
      if (outcome !== 'cancelled') {
        // One that is called off may be the one before, which a new one takes the place of.
        this.signInOver.add(name);
      }
      if (outcome === 'failed') {
        this.feedback.say('err', `The sign-in to ${name} did not work. ${text(said_['message']) ?? ''}`);
      } else if (outcome === 'signedIn') {
        this.feedback.flash('ok', `Signed in to ${name}. It connects again in every chat.`);
      }
    } else {
      return;
    }
    if (this.view === 'list') {
      this.drawList();
    }
  }

  // ----- the list -----

  private drawList(): void {
    this.view = 'list';
    const focused = (document.activeElement as HTMLElement | null)?.dataset['focus'];
    const used = this.servers.filter((server) => server['state'] === 'connected').reduce((sum, server) => sum + (count(server['toolTokens']) ?? 0), 0);
    const cost =
      this.servers.length > 0 &&
      h(
        'p',
        { class: 'muted cost' },
        this.searched
          ? 'The tools of all servers together are many, so the model gets a search over them instead of the full list. Their descriptions are then not sent with every request.'
          : used > 0
            ? `The tools of the connected servers take about ${tokens(used)} tokens in every request.`
            : 'No server is connected in this chat, so none of their tools take room.',
      );
    const empty =
      this.servers.length === 0 &&
      h('div', { class: 'empty' }, h('p', {}, 'No MCP server yet.'), h('p', { class: 'muted' }, 'A server gives Codevello more tools: a ticket system, a database, the handbook of your team. Add one by a form, or paste what another program already uses.'));
    set(
      this.element,
      heading(
        'MCP Servers',
        'Tools from outside the editor. A server that only reads may run without asking; a tool that writes always asks.',
        this.canImport() && button('Paste JSON', { class: 'secondary', 'data-focus': 'paste' }, () => this.drawImport()),
        button('Add Server', { class: 'primary', 'data-focus': 'add' }, () => this.edit(undefined)),
      ),
      this.feedback.element,
      cost,
      empty,
      h('ul', { class: 'entries', 'aria-label': 'MCP servers' }, ...this.servers.map((server) => this.row(server))),
    );
    if (focused !== undefined) {
      this.element.querySelector<HTMLElement>(`[data-focus="${focused}"]`)?.focus();
    }
  }

  private row(server: Server): HTMLElement {
    const name = nameOf(server);
    const state = text(server['state']) ?? '';
    const [tone, word] = STATE[state] ?? ['off', state];
    const tools = list(server['tools']).map(record);
    const toolTokens = count(server['toolTokens']) ?? 0;
    const problem = isRecord(server['problem']) ? server['problem'] : undefined;
    const editable = server['editable'] === true;
    const waits = this.signingIn.get(name);
    const act = async (target: EventTarget | null, method: 'mcp/reconnect' | 'mcp/delete' | 'mcp/logout' | 'mcp/cancel_login', done?: string): Promise<void> => {
      try {
        const answer = record(await during(target as HTMLButtonElement, () => call(method, { name })));
        if (answer['declined'] === true) {
          return;
        }
        if (method === 'mcp/cancel_login') {
          this.signingIn.delete(name);
        }
        await this.load();
        if (done !== undefined) {
          this.feedback.flash('ok', done);
        }
        for (const warning of texts(answer['warnings'])) {
          this.feedback.say('warn', warning);
        }
      } catch (error) {
        this.feedback.say('err', said(error));
      }
    };
    const signIn = button('Sign In', { class: 'primary small', 'data-focus': `signin-${name}` }, (event) => void this.signIn(name, event.currentTarget as HTMLButtonElement));
    const reconnect = button('Reconnect', { class: 'quiet small', 'data-focus': `reconnect-${name}` }, (event) => void act(event.currentTarget, 'mcp/reconnect'));
    const edit = editable && button('Edit', { class: 'quiet small', 'data-focus': `edit-${name}`, 'aria-label': `Edit ${name}` }, () => this.edit(server));
    const next = problem?.['action'];
    const sign = tone === 'busy' ? h('span', { class: 'spin' }) : h('span', { class: 'dot' });
    const facts = [
      word,
      state === 'connected' && plural(tools.length, 'tool'),
      state === 'connected' && toolTokens > 0 && !this.searched && `about ${tokens(toolTokens)} tokens per request`,
      server['readOnly'] === true && 'runs without asking',
      server['source'] === 'organization' ? 'from your organisation' : server['source'] === 'editor' ? 'from the editor' : false,
    ].filter((part) => part !== false);
    const isOpen = this.open.has(name);
    const more = h('button', { type: 'button', class: 'entry-more', 'aria-expanded': String(isOpen), 'data-focus': `more-${name}`, 'aria-label': `${name}: ${isOpen ? 'hide' : 'show'} details` }, icon('chevron'));
    more.addEventListener('click', () => {
      if (!this.open.delete(name)) {
        this.open.add(name);
      }
      this.drawList();
    });
    const description = text(server['description']) ?? '';
    const detail = text(problem?.['detail']);
    const address = server['transport'] === 'http' ? (text(server['url']) ?? '') : [text(server['command']) ?? '', ...texts(server['args'])].join(' ');
    return h(
      'li',
      { class: 'entry server' },
      h(
        'div',
        { class: 'entry-main' },
        h('div', { class: 'entry-title' }, more, h('span', { class: `state ${tone}` }, sign), h('strong', {}, name), server['editable'] !== true && h('span', { class: 'tag' }, icon('lock'), 'Locked')),
        h('div', { class: 'entry-facts muted' }, facts.join(' \u00b7 ')),
        description !== '' && h('div', { class: 'entry-facts' }, description),
        waits !== undefined && h('div', { class: 'entry-wait' }, status('busy', waits), button('Cancel', { class: 'link' }, (event) => void act(event.currentTarget, 'mcp/cancel_login'))),
        problem !== undefined &&
          waits === undefined &&
          h(
            'div',
            { class: `problem ${tone === 'err' ? 'err' : 'warn'}` },
            status(tone === 'err' ? 'err' : 'warn', text(problem['message']) ?? ''),
            text(problem['nextStep']) !== undefined && h('p', { class: 'suggestion' }, h('strong', {}, 'Next step: '), ...worded(text(problem['nextStep']) ?? '')),
            detail !== undefined && detail !== '' && fold('Technical detail', h('pre', { class: 'log', tabindex: '0' }, exact(detail))),
          ),
        // Said once: where the problem above is about the same credential, it has said it.
        ...(problem?.['code'] === 'missingSecret' ? [] : texts(server['missingSecrets'])).map((secret) => status('warn', `The credential ${secret} is referred to and was never entered. Edit the server to enter it.`)),
        ...texts(server['warnings']).map((warning) => status('warn', warning)),
        text(server['lockedReason']) !== undefined && locked(text(server['lockedReason']) ?? ''),
        isOpen &&
          h(
            'div',
            { class: 'entry-detail' },
            h('div', { class: 'entry-facts' }, h('span', { class: 'muted' }, server['transport'] === 'http' ? 'Address: ' : 'Starts: '), exactly(address)),
            tools.length > 0 &&
              h(
                'ul',
                { class: 'tools', 'aria-label': `Tools of ${name}` },
                ...tools.map((tool) =>
                  h(
                    'li',
                    {},
                    h('code', {}, text(tool['name']) ?? ''),
                    h('span', { class: 'tag' }, tool['access'] === 'write' ? 'asks first' : 'reads'),
                    h('span', { class: 'muted tool-desc' }, text(tool['description']) ?? ''),
                    !this.searched && h('span', { class: 'muted tool-cost' }, tokens(count(tool['tokens']) ?? 0)),
                  ),
                ),
              ),
            h(
              'div',
              { class: 'entry-actions inline' },
              next !== 'reconnect' && state !== 'disabled' && reconnect,
              server['signedIn'] === true && button('Sign Out', { class: 'quiet small' }, (event) => void act(event.currentTarget, 'mcp/logout', `Signed out of ${name}.`)),
              editable && button('Delete', { class: 'quiet small danger' }, (event) => void act(event.currentTarget, 'mcp/delete', `${name} is deleted, with its credentials.`)),
            ),
          ),
      ),
      h(
        'div',
        { class: 'entry-actions' },
        waits === undefined && next === 'signIn' && signIn,
        next === 'reconnect' && reconnect,
        next === 'edit' ? edit : next === undefined && edit,
        toggle(server['enabled'] === true, `${name} is switched ${server['enabled'] === true ? 'on' : 'off'}`, (on) => void this.enable(name, on), server['canToggle'] !== true),
      ),
    );
  }

  private async enable(name: string, enabled: boolean): Promise<void> {
    try {
      await call('mcp/set_enabled', { name, enabled });
      this.feedback.clear();
    } catch (error) {
      this.feedback.say('err', said(error));
    }
    await this.load();
  }

  private async signIn(name: string, target: HTMLButtonElement): Promise<void> {
    this.signInOver.delete(name);
    try {
      const answer = record(await during(target, () => call('mcp/login', { name })));
      if (this.signInOver.has(name)) {
        // The answer waits for the editor to open the browser, and the sign-in may be over by then.
        return;
      }
      const minutes = Math.max(1, Math.round((count(answer['expiresInSeconds']) ?? 180) / 60));
      const elsewhere = answer['forwarded'] === true || this.remote();
      this.signingIn.set(
        name,
        answer['opened'] === false
          ? 'The browser could not be opened. Cancel and try again.'
          : elsewhere
            ? `Waiting for the browser, for up to ${plural(minutes, 'minute')}. This window works on another machine: if the page cannot return to it after the sign-in, sign in from that machine.`
            : `Waiting for the browser, for up to ${plural(minutes, 'minute')}. Finish the sign-in there.`,
      );
    } catch (error) {
      const noClient = error instanceof Refused && error.reason === 'no_oauth';
      this.feedback.say('err', noClient ? `${said(error)} Edit the server and enter the client ID under Sign-in.` : said(error));
    }
    this.drawList();
  }

  // ----- the form -----

  private edit(known: Server | undefined): void {
    this.view = 'form';
    this.feedback.clear();
    const oauth = record(known?.['oauth']);
    const form = {
      transport: text(known?.['transport']) ?? 'stdio',
      name: known === undefined ? '' : nameOf(known),
      description: text(known?.['description']) ?? '',
      command: text(known?.['command']) ?? '',
      args: texts(known?.['args']).join('\n'),
      env: pairs(known?.['env']),
      url: text(known?.['url']) ?? '',
      headers: pairs(known?.['headers']),
      allowInsecureHttp: known?.['allowInsecureHttp'] === true,
      readOnly: known?.['readOnly'] === true,
      enabled: known === undefined || known['enabled'] === true,
      clientId: text(oauth['clientId']) ?? '',
      scopes: texts(oauth['scopes']).join(' '),
      authorizationUrl: text(oauth['authorizationUrl']) ?? '',
      tokenUrl: text(oauth['tokenUrl']) ?? '',
      redirectPort: count(oauth['redirectPort']) === undefined || oauth['redirectPort'] === 0 ? '' : String(oauth['redirectPort']),
      resource: text(oauth['resource']),
    };
    const again = new Set<string>();
    const result = new Feedback();
    const tested = h('div', { class: 'checks', 'aria-live': 'polite' });

    const request = (): Record<string, unknown> => {
      const local = form.transport === 'stdio';
      const port = Number(form.redirectPort);
      const server = {
        name: form.name.trim(),
        description: form.description.trim(),
        enabled: form.enabled,
        readOnly: form.readOnly,
        transport: form.transport,
        ...(local
          ? { command: form.command.trim(), args: form.args.split('\n').map((arg) => arg.trim()).filter((arg) => arg !== ''), env: sentPairs(form.env) }
          : {
              url: form.url.trim(),
              headers: sentPairs(form.headers),
              allowInsecureHttp: form.allowInsecureHttp,
              oauth:
                form.clientId.trim() === ''
                  ? null
                  : {
                      clientId: form.clientId.trim(),
                      scopes: form.scopes.split(/[\s,]+/).filter((scope) => scope !== ''),
                      authorizationUrl: form.authorizationUrl.trim() === '' ? null : form.authorizationUrl.trim(),
                      tokenUrl: form.tokenUrl.trim() === '' ? null : form.tokenUrl.trim(),
                      redirectPort: Number.isInteger(port) && port > 0 ? port : 0,
                      resource: form.resource ?? null,
                    },
            }),
      };
      return { server, ...(known === undefined ? {} : { originalName: nameOf(known), revision: known['revision'] }) };
    };

    const refused = (error: unknown): void => {
      if (error instanceof Refused && error.reason === 'address_changed') {
        texts(error.data['names']).forEach((name) => again.add(name));
        draw();
        return result.say('info', 'The address is another one than before. What was stored for the old address is not sent to the new one: enter it again where marked, or remove it.');
      }
      if (error instanceof Refused && error.reason === 'changed_elsewhere') {
        return result.say('warn', `${error.message} Go back to the list and open the server again to see its current state.`);
      }
      result.say('err', said(error));
    };

    const save = async (target: HTMLButtonElement): Promise<void> => {
      try {
        const answer = record(await during(target, () => call('mcp/save', request())));
        if (answer['declined'] === true) {
          return result.say('info', 'Nothing was saved: the program was not allowed to start.');
        }
        this.view = 'list';
        await this.load();
        const warnings = texts(answer['warnings']);
        if (warnings.length > 0) {
          this.feedback.say('warn', `${form.name.trim()} is saved. ${warnings.join(' ')}`);
        } else {
          this.feedback.flash('ok', `${form.name.trim()} is saved and connects now.`);
        }
      } catch (error) {
        refused(error);
      }
    };

    const test = async (target: HTMLButtonElement): Promise<void> => {
      tested.replaceChildren(status('busy', 'Connecting. A server that is downloaded first can take a minute or two.'));
      result.clear();
      try {
        const answer = record(await during(target, () => call('mcp/test', request())));
        if (answer['declined'] === true) {
          return tested.replaceChildren(status('info', 'Not tested: the program was not allowed to start.'));
        }
        const problem = record(answer['problem']);
        const tools = list(answer['tools']).map(record);
        tested.replaceChildren(
          answer['ok'] === true
            ? status('ok', `It connects and offers ${plural(tools.length, 'tool')}, which take about ${tokens(count(answer['toolTokens']) ?? 0)} tokens in every request.`)
            : status('err', text(problem['message']) ?? 'It does not connect.'),
          ...(text(problem['nextStep']) !== undefined ? [h('p', { class: 'suggestion' }, h('strong', {}, 'Next step: '), ...worded(text(problem['nextStep']) ?? ''))] : []),
          ...(text(problem['detail']) !== undefined ? [fold('Technical detail', h('pre', { class: 'log', tabindex: '0' }, exact(text(problem['detail']) ?? '')))] : []),
          ...texts(answer['warnings']).map((warning) => status('warn', warning)),
          ...(tools.length > 0 ? [h('p', { class: 'muted' }, tools.map((tool) => text(tool['name']) ?? '').join(', '))] : []),
        );
      } catch (error) {
        tested.replaceChildren();
        refused(error);
      }
    };

    const pairRows = (all: Pair[], what: string, namePlaceholder: string): HTMLElement => {
      const rows = h('div', { class: 'pairs' });
      all.forEach((pair, index) => {
        const name = input(pair.name, { placeholder: namePlaceholder, 'aria-label': `${what} name` });
        const value = input(pair.value, { type: pair.secret ? 'password' : 'text', placeholder: pair.stored ? 'Stored. Type to replace' : 'Value', 'aria-label': `Value of ${pair.name === '' ? `the ${what.toLowerCase()}` : pair.name}` });
        name.addEventListener('input', () => (pair.name = name.value));
        value.addEventListener('input', () => (pair.value = value.value));
        const secret = h('label', { class: 'check small' }, toggle(pair.secret, `${pair.name}: keep as a credential`, (on) => {
          pair.secret = on;
          value.type = on ? 'password' : 'text';
        }), h('span', {}, 'Credential'));
        const drop = button(`Remove this ${what.toLowerCase()}`, { class: 'icon-btn' }, () => {
          all.splice(index, 1);
          draw();
        }, icon('cross'));
        rows.append(h('div', { class: 'pair with-secret' }, name, value, secret, drop), ...(again.has(pair.name) ? [status('info', `Enter the value of ${pair.name} again for the new address, or remove it.`)] : []));
      });
      rows.appendChild(
        button(`Add ${what.toLowerCase()}`, { class: 'link' }, () => {
          all.push({ name: '', value: '', secret: false, stored: false });
          draw();
          const names = rows.ownerDocument.querySelectorAll<HTMLInputElement>(`.pair input[aria-label="${what} name"]`);
          names[names.length - 1]?.focus();
        }),
      );
      return rows;
    };

    const draw = (): void => {
      const typed = (key: 'name' | 'description' | 'command' | 'url' | 'clientId' | 'scopes' | 'authorizationUrl' | 'tokenUrl' | 'redirectPort', attributes: Record<string, string | boolean | undefined> = {}): HTMLInputElement => {
        const element = input(form[key], { id: `mcp-${key}`, ...attributes });
        element.addEventListener('input', () => (form[key] = element.value));
        return element;
      };
      const local = form.transport === 'stdio';
      const args = h('textarea', { id: 'mcp-args', rows: '3', spellcheck: 'false', placeholder: '-y\nsome-server@1.2.0\n${workspace}' });
      args.value = form.args;
      args.addEventListener('input', () => (form.args = args.value));
      const transport = segmented('Kind', [{ value: 'stdio', name: 'Local program', description: 'A program this machine starts.' }, { value: 'http', name: 'Web address', description: 'A server reached over HTTP.' }], form.transport, (value) => {
        form.transport = value;
        tested.replaceChildren();
        draw();
      }, known !== undefined);
      const signIn = fold(
        'Sign-in (OAuth)',
        h(
          'div',
          { class: 'fields' },
          field('Client ID', typed('clientId', { placeholder: 'None' }), 'Needed where the server asks for a sign-in and does not register clients by itself. Whoever runs the server knows it.'),
          field('Scopes', typed('scopes', { placeholder: 'As the server says' }), 'Separated by blanks. Empty asks for what the server names.'),
          field('Return port', typed('redirectPort', { inputmode: 'numeric', placeholder: 'Any free port' }), 'The port the browser comes back to on this machine. Set it where the provider allows only registered return addresses.'),
          field('Authorization address', typed('authorizationUrl', { type: 'url', placeholder: 'Found by itself' }), 'Only if the server does not announce it.'),
          field('Token address', typed('tokenUrl', { type: 'url', placeholder: 'Found by itself' }), 'Only if the server does not announce it.'),
        ),
      );
      signIn.open = form.clientId !== '' || this.element.querySelector<HTMLDetailsElement>('details.fold-part')?.open === true;
      const focused = (document.activeElement as HTMLElement | null)?.id ?? '';
      set(
        this.element,
        h('div', { class: 'crumbs' }, button('MCP Servers', { class: 'link back' }, () => this.drawList(), icon('back'), 'MCP Servers')),
        heading(known === undefined ? 'New MCP server' : nameOf(known)),
        h(
          'div',
          { class: 'fields' },
          field('Kind', transport, known !== undefined ? 'The kind of a server stays. For the other one, add a server.' : undefined, { wide: true }),
          field('Name', typed('name', { placeholder: 'docs' }), 'A short name without blanks. Tools are shown under it.'),
          field('Description', typed('description', { placeholder: 'Optional' }), 'What it is for, for you and your colleagues.'),
          local && field('Command', typed('command', { placeholder: 'npx' }), 'The program to start, by name or with its full path.', { wide: true }),
          local && field('Arguments', args, ['One per line. ', h('code', {}, '${workspace}'), ' stands for the project folder.'], { wide: true }),
          local && field('Environment', pairRows(form.env, 'Variable', 'NAME'), 'Variables the program gets. One marked as a credential goes into the credential store of your system and is not shown again.', { wide: true }),
          !local && field('Address', typed('url', { type: 'url', placeholder: 'https://mcp.example.com/mcp' }), 'The address of the server, as its documentation gives it.', { wide: true }),
          !local && field('Headers', pairRows(form.headers, 'Header', 'Authorization'), 'Sent with every request. One marked as a credential goes into the credential store of your system and is not shown again.', { wide: true }),
          !local && field('Plain HTTP', toggle(form.allowInsecureHttp, 'Allow plain HTTP', (on) => (form.allowInsecureHttp = on)), 'Allows an address without encryption on another machine.'),
          field('Runs without asking', toggle(form.readOnly, 'Tools of this server run without asking', (on) => (form.readOnly = on)), 'Your statement that this server only reads. A tool that says it writes asks in any case.'),
          field('Switched on', toggle(form.enabled, 'Switched on', (on) => (form.enabled = on)), 'A server that is off stays saved and is not connected.'),
        ),
        !local && signIn,
        local && h('p', { class: 'muted launch-note' }, icon('shield'), 'Before this program is started for the first time, the editor shows you the command, its arguments and the program file, and starts it only after your yes.'),
        h(
          'div',
          { class: 'test' },
          h('h3', {}, 'Test'),
          h('p', { class: 'muted' }, 'Connects and lists the tools. Nothing is saved by it.'),
          h('div', { class: 'form-actions' }, button('Test Server', { class: 'secondary', 'data-focus': 'test' }, (event) => void test(event.currentTarget as HTMLButtonElement))),
          tested,
        ),
        result.element,
        h('div', { class: 'form-actions end' }, button('Save', { class: 'primary', 'data-focus': 'save' }, (event) => void save(event.currentTarget as HTMLButtonElement))),
      );
      if (focused !== '') {
        document.getElementById(focused)?.focus();
      }
    };
    draw();
    this.element.querySelector<HTMLElement>('.segmented button:not(:disabled)[tabindex="0"], input')?.focus();
  }

  // ----- import -----

  private drawImport(): void {
    this.view = 'import';
    this.feedback.clear();
    const source = h('textarea', { id: 'mcp-import', rows: '9', spellcheck: 'false', placeholder: '{\n  "mcpServers": {\n    "docs": { "command": "npx", "args": ["-y", "docs-server"] }\n  }\n}' });
    const result = new Feedback();
    const preview = h('div', { class: 'import-preview', 'aria-live': 'polite' });
    interface Chosen {
      readonly name: string;
      as: string;
      include: boolean;
      replace: boolean;
      readonly values: Record<string, string>;
    }
    let chosen: Chosen[] = [];
    let previewed = '';

    const read = async (target: HTMLButtonElement): Promise<void> => {
      result.clear();
      try {
        const answer = record(await during(target, () => call('mcp/preview_import', { text: source.value })));
        previewed = source.value;
        const servers = list(answer['servers']).map(record);
        chosen = servers.map((server) => ({ name: nameOf(server), as: text(server['as']) ?? nameOf(server), include: server['status'] !== 'unsupported' && server['status'] !== 'exists', replace: false, values: {} }));
        draw(servers);
      } catch (error) {
        preview.replaceChildren();
        const [line, column] = error instanceof Refused ? [count(error.data['line']), count(error.data['column'])] : [undefined, undefined];
        result.say('err', said(error));
        if (line !== undefined) {
          // Leads to where the mistake is, which the message names.
          const offset = source.value.split('\n').slice(0, line - 1).reduce((sum, text_) => sum + text_.length + 1, 0) + Math.max(0, (column ?? 1) - 1);
          source.focus();
          source.setSelectionRange(offset, offset + 1);
        }
      }
    };

    const draw = (servers: Server[]): void => {
      const rows = servers.map((server, index) => {
        const pick = chosen[index] as Chosen;
        const statusWord = text(server['status']) ?? '';
        const confirm = record(record(server['confirm'])['launch']);
        const starts = server['transport'] === 'stdio' ? [text(confirm['command']) ?? '', ...texts(confirm['args'])].join(' ') : (text(server['url']) ?? '');
        const unsupported = statusWord === 'unsupported';
        const exists = statusWord === 'exists';
        const as = input(pick.as, { 'aria-label': `Name for ${pick.name}` });
        as.addEventListener('input', () => (pick.as = as.value));
        const missing = list(server['missing']).map(record).map((value) => {
          const key = text(value['name']) ?? '';
          const typed = input('', { type: 'password', placeholder: 'Value', 'aria-label': text(value['prompt']) ?? key });
          typed.addEventListener('input', () => (pick.values[key] = typed.value));
          return field(text(value['prompt']) ?? key, typed, 'Goes into the credential store of your system. Left empty, the server is saved and says that it is missing.');
        });
        const include = toggle(pick.include, `Import ${pick.name}`, (on) => (pick.include = on), unsupported);
        return h(
          'li',
          { class: unsupported ? 'entry server off' : 'entry server' },
          h(
            'div',
            { class: 'entry-main' },
            h('div', { class: 'entry-title' }, h('strong', {}, pick.name), h('span', { class: 'tag' }, server['transport'] === 'stdio' ? 'Local program' : unsupported ? 'Not supported' : 'Web address')),
            starts !== '' && h('div', { class: 'entry-facts' }, h('span', { class: 'muted' }, server['transport'] === 'stdio' ? 'Starts: ' : 'Address: '), exactly(starts)),
            unsupported && status('warn', text(server['problem']) ?? 'It cannot be imported.'),
            exists && status('warn', `There is a server ${pick.name} already. Give this one another name${server['replaceable'] === true ? ', or replace the one that is there.' : '.'}`),
            exists && h('div', { class: 'fields' }, field('Import as', as, undefined), server['replaceable'] === true && field('Replace', toggle(false, `Replace the server ${pick.name}`, (on) => (pick.replace = on)), 'Overwrites the server that is there.')),
            ...missing,
            texts(server['toCredentialStore']).length > 0 && status('info', `Found in the text and moved to the credential store: ${texts(server['toCredentialStore']).join(', ')}.`),
            ...texts(server['notes']).map((note) => h('p', { class: 'muted' }, note)),
            ...texts(server['warnings']).map((warning) => status('warn', warning)),
          ),
          h('div', { class: 'entry-actions' }, include),
        );
      });
      const any = servers.some((server) => server['status'] !== 'unsupported');
      set(
        preview,
        h('h3', {}, `Found ${plural(servers.length, 'server')}`),
        h('ul', { class: 'entries' }, ...rows),
        any && h('p', { class: 'muted launch-note' }, icon('shield'), 'Before a local program is started, the editor shows you its command, arguments and program file, and imports only after your yes.'),
        any && h('div', { class: 'form-actions' }, button('Import', { class: 'primary' }, (event) => void save(event.currentTarget as HTMLButtonElement))),
      );
    };

    const save = async (target: HTMLButtonElement): Promise<void> => {
      const servers = chosen.filter((pick) => pick.include).map((pick) => ({ name: pick.name, as: pick.as.trim(), replace: pick.replace, enabled: true, values: pick.values }));
      if (servers.length === 0) {
        return result.say('warn', 'Switch on at least one server to import.');
      }
      try {
        const answer = record(await during(target, () => call('mcp/save_import', { text: previewed, servers })));
        if (answer['declined'] === true) {
          return result.say('info', 'Nothing was imported: the programs were not allowed to start.');
        }
        const results = list(answer['results']).map(record);
        const failed = results.filter((entry) => entry['saved'] !== true);
        this.view = 'list';
        await this.load();
        if (failed.length > 0) {
          this.feedback.say('warn', `Imported ${results.length - failed.length} of ${results.length}. ${failed.map((entry) => `${text(entry['name']) ?? ''}: ${text(record(entry['error'])['message']) ?? 'not saved'}`).join(' ')}`);
        } else {
          this.feedback.flash('ok', `Imported ${plural(results.length, 'server')}. ${results.length === 1 ? 'It connects' : 'They connect'} now.`);
        }
      } catch (error) {
        result.say('err', said(error));
      }
    };

    this.element.replaceChildren(
      h('div', { class: 'crumbs' }, button('MCP Servers', { class: 'link back' }, () => this.drawList(), icon('back'), 'MCP Servers')),
      heading('Paste JSON', 'What Claude Desktop, Cursor, VS Code and others use: an object "mcpServers" or "servers". Comments and trailing commas are fine. Nothing is saved before you have seen what was found.'),
      field('Configuration', source, undefined, { wide: true }),
      h('div', { class: 'form-actions' }, button('Preview', { class: 'secondary' }, (event) => void read(event.currentTarget as HTMLButtonElement))),
      result.element,
      preview,
    );
    source.focus();
  }
}
