// What the view shows instead of a conversation: why it cannot start, how to begin, and
// the form for a model connection.

import type { ConnectionInfo, TestResult } from '../agent/protocol';
import type { HostCommand } from '../shared/messages';
import { ago, shownTitle } from '../shared/chats';
import type { Blocked, ConnectionDraft, Frame } from '../shared/model';
import { request } from '../shared/problems';
import { send } from './api';
import { add, button, h, icon } from './dom';

function action(label: string, name: HostCommand, primary = false): HTMLButtonElement {
  return button(label, { class: primary ? 'primary' : 'secondary' }, () => send({ type: 'command', name }));
}

function panel(title: string, text: string, ...rest: (Node | false)[]): HTMLElement {
  return h('div', { class: 'panel' }, h('h2', {}, title), h('p', {}, text), ...rest);
}

export function blockedPanel(blocked: Blocked): HTMLElement {
  switch (blocked.kind) {
    case 'untrusted':
      return panel(
        'Codevello does not start in Restricted Mode',
        'It reads this workspace and runs commands in it. Trust the workspace first; until then nothing is started.',
        h('div', { class: 'actions' }, action('Manage Workspace Trust', 'manageTrust', true)),
      );
    case 'noFolder':
      return panel(
        'Open a folder to start',
        'Codevello works inside one project folder: it reads and changes files only there.',
        h('div', { class: 'actions' }, action('Open Folder', 'openFolder', true)),
      );
    case 'starting':
      return h('div', { class: 'panel', role: 'status' }, h('p', { class: 'muted' }, 'Starting Codevello\u2026'));
    case 'opening':
      return h('div', { class: 'panel opening', role: 'status' }, h('p', { class: 'muted' }, 'Opening the chat\u2026'));
    case 'failed': {
      const log =
        blocked.log.length > 0 &&
        h(
          'details',
          {},
          h('summary', {}, 'What the program wrote'),
          h('pre', { class: 'log', tabindex: '0' }, blocked.log.join('\n')),
        );
      return h(
        'div',
        { class: 'panel', role: 'alert' },
        h('h2', {}, blocked.title),
        h('p', {}, blocked.detail),
        h(
          'div',
          { class: 'actions' },
          action('Restart', 'restart', true),
          blocked.settings && action('Open Setting', 'openSettings'),
          action('Show log', 'showLog'),
        ),
        log,
      );
    }
  }
}

/**
 * Ways to begin that fit what is open. Each one puts a request into the prompt, to be
 * sent, changed or deleted; none sends anything.
 */
function starters(frame: Frame, compose: (request: string) => void): HTMLElement {
  const { file, fileProblems } = frame.context;
  const entry = (label: string, begin: () => void): HTMLElement =>
    h('li', {}, button(label, { class: 'starter' }, begin, icon('chevron'), h('span', {}, label)));
  return h(
    'ul',
    { class: 'starters', 'aria-label': 'Ways to begin' },
    file !== undefined &&
      fileProblems !== undefined &&
      entry(`Fix the ${fileProblems === 1 ? 'problem' : `${fileProblems} problems`} in ${file}`, () => {
        send({ type: 'command', name: 'addFileProblems' });
        compose(request('fix', fileProblems));
      }),
    file !== undefined && entry(`Explain ${file}`, () => compose('Explain what this file does and how it fits into the project.')),
    entry('Explain this project', () => compose('Explain what this project does and how it is organised.')),
  );
}

/**
 * The newest earlier chats of the project, to go on with one of them instead of beginning.
 * A title is text of a saved file: it is drawn as text, with nothing hidden in it.
 */
function recent(frame: Frame): HTMLElement | false {
  if (frame.recent.length === 0) {
    return false;
  }
  const now = Date.now();
  const rows = frame.recent.map((chat) => {
    const open = h(
      'button',
      { type: 'button', class: 'starter earlier' },
      icon('chevron'),
      h('span', { class: 'earlier-title' }, shownTitle(chat.title)),
      chat.updatedAt !== undefined && h('span', { class: 'earlier-when' }, ago(chat.updatedAt, now)),
    );
    open.addEventListener('click', () => send({ type: 'openChat', id: chat.id }));
    return h('li', {}, open);
  });
  return h(
    'section',
    { class: 'recent', 'aria-labelledby': 'recent-chats' },
    h('h3', { id: 'recent-chats' }, 'Recent chats'),
    h('ul', { class: 'starters' }, ...rows),
    button('All chats', { class: 'link' }, () => send({ type: 'command', name: 'previousChats' })),
  );
}

/** The state before the first prompt: what this is, where it works, and the one thing to set up. */
export function welcome(frame: Frame, compose: (request: string) => void): HTMLElement {
  const where =
    frame.folders > 1
      ? button(frame.folder, { class: 'link', title: 'Choose another folder' }, () =>
          send({ type: 'command', name: 'pickFolder' }),
        )
      : h('strong', {}, frame.folder);
  const lead = h('p', {}, 'Describe a change in ');
  add(lead, [where, '. Every edit is shown as a diff before it is written, every command before it runs.']);
  const demo =
    frame.demo &&
    h(
      'div',
      { class: 'hint' },
      h('p', {}, 'No model is connected yet. Until one is, a built-in demo answers and nothing leaves this machine.'),
      frame.canSetUp &&
        button('Set up a model connection', { class: 'primary' }, () => send({ type: 'openSetup' })),
    );
  return h(
    'div',
    { class: 'welcome' },
    h('h2', {}, 'Codevello'),
    lead,
    demo,
    starters(frame, compose),
    recent(frame),
    h(
      'dl',
      { class: 'keys' },
      h('dt', {}, h('kbd', {}, '@')),
      h('dd', {}, 'add a file'),
      h('dt', {}, h('kbd', {}, 'Enter')),
      h('dd', {}, 'send'),
      h('dt', {}, h('kbd', {}, 'Shift'), ' ', h('kbd', {}, 'Enter')),
      h('dd', {}, 'new line'),
    ),
  );
}

const PROVIDERS: readonly { readonly value: string; readonly label: string; readonly url: string }[] = [
  { value: 'openai_compatible', label: 'OpenAI-compatible', url: 'https://ai.example.internal/v1' },
  { value: 'azure_openai', label: 'Azure OpenAI', url: 'https://your-resource.openai.azure.com' },
  { value: 'anthropic', label: 'Anthropic', url: 'https://api.anthropic.com' },
  { value: 'ollama', label: 'Ollama (local)', url: 'http://localhost:11434' },
];

const NEW = '';

/** The form for a model connection. The key it takes is sent once and then forgotten. */
export class SetupPanel {
  readonly element = h('form', { class: 'setup', 'aria-label': 'Model connection', novalidate: true });
  private connections: readonly ConnectionInfo[] = [];
  private readonly existing = h('select', { id: 'setup-existing' });
  private readonly name = h('input', { id: 'setup-name', type: 'text', autocomplete: 'off', spellcheck: 'false' });
  private readonly provider = h('select', { id: 'setup-provider' });
  private readonly baseUrl = h('input', { id: 'setup-url', type: 'url', autocomplete: 'off', spellcheck: 'false' });
  private readonly apiVersion = h('input', { id: 'setup-version', type: 'text', autocomplete: 'off', spellcheck: 'false' });
  private readonly apiKey = h('input', { id: 'setup-key', type: 'password', autocomplete: 'off', spellcheck: 'false' });
  private readonly model = h('input', { id: 'setup-model', type: 'text', autocomplete: 'off', spellcheck: 'false', list: 'setup-models' });
  private readonly models = h('datalist', { id: 'setup-models' });
  private readonly keyHint = h('p', { class: 'field-hint', id: 'setup-key-hint' });
  private readonly urlHint = h('p', { class: 'field-hint', id: 'setup-url-hint' });
  private readonly versionField: HTMLElement;
  private readonly status = h('div', { class: 'setup-status', role: 'status' });
  private readonly test = button('Test connection', { class: 'secondary' }, () => this.submit('testConnection'));
  private readonly save = button('Save and use', { class: 'primary' }, () => this.submit('saveConnection'));
  private listed: readonly string[] = [];

  constructor() {
    add(this.provider, PROVIDERS.map((entry) => h('option', { value: entry.value }, entry.label)));
    this.apiKey.setAttribute('aria-describedby', 'setup-key-hint');
    this.versionField = this.field('API version', this.apiVersion);
    const back = button('Back to the chat', { class: 'ghost back' }, () => send({ type: 'closeSetup' }), icon('back'));
    add(this.element, [
      h('div', { class: 'setup-head' }, back, h('h2', {}, 'Model connection')),
      h(
        'p',
        { class: 'muted' },
        'Codevello talks to the endpoint you name here and to no other. Prompts and the files the agent reads go there.',
      ),
      this.field('Connection', this.existing),
      this.field('Name', this.name),
      this.field('Provider', this.provider),
      this.field('Base URL', this.baseUrl, this.urlHint),
      this.versionField,
      this.field('API key', this.apiKey, this.keyHint),
      this.field('Model', this.model, this.models),
      h('div', { class: 'actions' }, this.test, this.save),
      this.status,
    ]);
    this.element.addEventListener('submit', (event) => event.preventDefault());
    this.existing.addEventListener('change', () => this.fill());
    this.provider.addEventListener('change', () => this.providerChanged());
    for (const input of [this.name, this.baseUrl, this.model]) {
      input.addEventListener('input', () => this.enable());
    }
    this.baseUrl.addEventListener('input', () => this.sayWhere());
    this.baseUrl.setAttribute('aria-describedby', 'setup-url-hint');
  }

  private field(label: string, control: HTMLElement, ...extra: Node[]): HTMLElement {
    return h('div', { class: 'field' }, h('label', { for: control.id }, label), control, ...extra);
  }

  open(active: string | undefined, connections: readonly ConnectionInfo[], error: string | undefined): void {
    this.connections = connections.filter((connection) => !connection.builtIn);
    this.existing.replaceChildren(
      h('option', { value: NEW }, 'New connection'),
      ...this.connections.map((connection) => h('option', { value: connection.name }, connection.label)),
    );
    this.existing.value = this.connections.some((connection) => connection.name === active) ? (active ?? NEW) : NEW;
    this.fill();
    this.say(error === undefined ? '' : error, error === undefined ? 'info' : 'error');
    (this.name.readOnly ? this.existing : this.name).focus();
  }

  /** Empties the key field. Called whenever the form is left. */
  forget(): void {
    this.apiKey.value = '';
  }

  private fill(): void {
    const chosen = this.connections.find((connection) => connection.name === this.existing.value);
    this.name.value = chosen?.name ?? (this.connections.length === 0 ? 'team' : '');
    this.name.readOnly = chosen !== undefined;
    this.provider.value = chosen?.provider ?? 'openai_compatible';
    this.baseUrl.value = chosen?.baseUrl ?? '';
    this.apiVersion.value = chosen?.apiVersion ?? '';
    this.model.value = chosen?.model ?? '';
    this.apiKey.value = '';
    this.setModels(chosen?.models ?? []);
    this.keyHint.textContent =
      chosen?.hasKey === true
        ? 'A key is stored. Leave this empty to keep it.'
        : 'Stored by codevello in the credential store of your system, never in VS Code settings. Leave empty for an endpoint without a key.';
    this.providerChanged();
    this.sayWhere();
    this.say('', 'info');
  }

  /** Where a stored connection sends data, as the program classified its address. */
  private sayWhere(): void {
    const chosen = this.connections.find((connection) => connection.name === this.existing.value);
    const same = chosen !== undefined && chosen.dataBoundary !== '' && chosen.baseUrl === this.baseUrl.value.trim();
    this.urlHint.textContent = same ? `Data goes to: ${chosen.dataBoundary}` : '';
    this.urlHint.hidden = !same;
  }

  private providerChanged(): void {
    const provider = PROVIDERS.find((entry) => entry.value === this.provider.value);
    this.baseUrl.placeholder = provider?.url ?? '';
    this.versionField.hidden = this.provider.value !== 'azure_openai';
    this.enable();
  }

  private setModels(models: readonly string[]): void {
    this.listed = models;
    this.models.replaceChildren(...models.map((model) => h('option', { value: model })));
  }

  private enable(busy = false): void {
    const filled = this.name.value.trim() !== '' && this.baseUrl.value.trim() !== '';
    this.test.disabled = busy || !filled;
    this.save.disabled = busy || !filled || this.model.value.trim() === '';
  }

  private say(text: string, kind: 'info' | 'ok' | 'error'): void {
    this.status.textContent = text;
    this.status.className = `setup-status ${kind}`;
  }

  private draft(): ConnectionDraft {
    const version = this.apiVersion.value.trim();
    return {
      name: this.name.value.trim(),
      provider: this.provider.value,
      baseUrl: this.baseUrl.value.trim(),
      model: this.model.value.trim(),
      ...(version === '' || this.versionField.hidden ? {} : { apiVersion: version }),
    };
  }

  private submit(type: 'testConnection' | 'saveConnection'): void {
    this.enable(true);
    if (type === 'testConnection') {
      this.say('Testing\u2026', 'info');
      send({ type, draft: this.draft(), apiKey: this.apiKey.value });
    } else {
      this.say('Saving\u2026', 'info');
      send({ type, draft: this.draft(), apiKey: this.apiKey.value, models: this.listed });
    }
  }

  tested(result: TestResult): void {
    if (result.models.length > 0) {
      this.setModels(result.models);
    }
    this.enable();
    const listed = result.models.length === 1 ? '1 model listed' : `${result.models.length} models listed`;
    if (result.ok) {
      this.say(`Connected. ${listed}.${result.warning === undefined ? '' : ` ${result.warning}`}`, 'ok');
    } else if (this.model.value.trim() === '' && result.models.length > 0) {
      this.say(`The endpoint answers (${listed}). Choose a model to finish the test.`, 'info');
      this.model.focus();
    } else {
      this.say(result.error ?? 'The connection failed.', 'error');
    }
  }

  saved(error: string | undefined): void {
    this.enable();
    if (error === undefined) {
      this.forget();
    } else {
      this.say(error, 'error');
    }
  }
}
