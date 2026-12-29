// Model connections: the list of them, and the form for one. The form asks first for the
// provider and then only for what that provider needs; what is rare is folded away.

import { plural, tokens } from '../../shared/format';
import { Latest } from '../../shared/latest';
import { count, isRecord, list, record, text, texts } from '../../shared/read';
import type { MenuGroup } from '../../webview/menu';
import { browse, call, Refused, said } from './host';
import { button, choice, during, Feedback, field, fold, h, heading, icon, input, locked, type Option, reading, segmented, set, setChoice, status, toggle, unread, worded } from './ui';

interface Connection {
  readonly raw: Record<string, unknown>;
  readonly name: string;
  readonly label: string;
  readonly provider: string;
  readonly providerLabel: string;
  readonly model: string;
  readonly hasKey: boolean;
  readonly builtIn: boolean;
  readonly managed: boolean;
}

interface Header {
  name: string;
  value: string;
  /** A value is kept in the credential store, and stays unless another is typed. */
  stored: boolean;
}

interface Preset {
  readonly value: string;
  readonly provider: string;
  readonly name: string;
  readonly baseUrl: string;
  readonly placeholder: string;
  readonly addressHelp: string;
  readonly keyHelp: string;
  readonly needsKey: boolean;
}

const PRESETS: readonly Preset[] = [
  {
    value: 'openai', provider: 'openai_compatible', name: 'OpenAI', baseUrl: 'https://api.openai.com/v1', placeholder: 'https://api.openai.com/v1', needsKey: true,
    addressHelp: 'The address of the OpenAI API. Change it only if your account uses another one.',
    keyHelp: 'Create one at platform.openai.com under API keys.',
  },
  {
    value: 'azure', provider: 'azure_openai', name: 'Azure OpenAI', baseUrl: '', placeholder: 'https://your-resource.openai.azure.com', needsKey: true,
    addressHelp: 'The endpoint of your Azure OpenAI resource: Azure portal, your resource, Keys and Endpoint.',
    keyHelp: 'Key 1 or Key 2 from the same page, Keys and Endpoint.',
  },
  {
    value: 'anthropic', provider: 'anthropic', name: 'Anthropic', baseUrl: 'https://api.anthropic.com/v1', placeholder: 'https://api.anthropic.com/v1', needsKey: true,
    addressHelp: 'The address of the Anthropic API.',
    keyHelp: 'Create one in the Anthropic Console under API keys.',
  },
  {
    value: 'ollama', provider: 'ollama', name: 'Ollama', baseUrl: 'http://localhost:11434/v1', placeholder: 'http://localhost:11434/v1', needsKey: false,
    addressHelp: 'Where Ollama listens. On this machine that is the address filled in.',
    keyHelp: 'A local Ollama needs no key.',
  },
  {
    value: 'company', provider: 'openai_compatible', name: 'Company endpoint', baseUrl: '', placeholder: 'https://ai.example.internal/v1', needsKey: true,
    addressHelp: 'The address your company gave you for its model gateway, usually ending in /v1. Ask whoever runs it.',
    keyHelp: 'The key or token your company issued for that gateway.',
  },
];

const EFFORTS = ['none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'];
const AUTH: readonly Option[] = [
  { value: 'bearer', name: 'Bearer token', description: 'Authorization: Bearer <key>. What most endpoints expect.' },
  { value: 'api_key_header', name: 'API key header', description: 'api-key: <key>, as Azure expects it.' },
  { value: 'custom_header', name: 'Other header', description: 'The key goes into a header you name.' },
  { value: 'none', name: 'No key', description: 'Nothing is sent to identify you.' },
];
const WIRE: readonly Option[] = [
  { value: 'auto', name: 'Automatic', description: 'Uses what the endpoint offers, and /responses where a model needs it.' },
  { value: 'responses', name: 'Responses API', description: 'Always /responses. Needed by models that take tools together with a thinking level only there.' },
  { value: 'chat', name: 'Chat Completions API', description: 'Always /chat/completions. For gateways that offer nothing else.' },
];
const BOUNDARY: readonly Option[] = [
  { value: 'local', name: 'This machine', description: 'Nothing leaves it.' },
  { value: 'internal', name: 'Company network', description: 'Data stays inside your organisation.' },
  { value: 'external', name: 'External service', description: 'Data goes to a provider outside.' },
];

function connection(value: unknown): Connection {
  const raw = record(value);
  return {
    raw,
    name: text(raw['name']) ?? '',
    label: text(raw['label']) ?? '',
    provider: text(raw['provider']) ?? '',
    providerLabel: text(raw['providerLabel']) ?? text(raw['provider']) ?? '',
    model: text(raw['model']) ?? '',
    hasKey: raw['hasKey'] === true,
    builtIn: raw['builtIn'] === true,
    managed: raw['managed'] === true,
  };
}

const preset = (value: string): Preset => PRESETS.find((entry) => entry.value === value) ?? (PRESETS[0] as Preset);

function presetOf(known: Connection | undefined): Preset {
  if (known === undefined) {
    return preset('openai');
  }
  if (known.provider === 'openai_compatible') {
    return preset(/^https:\/\/api\.openai\.com(\/|$)/.test(text(known.raw['baseUrl']) ?? '') ? 'openai' : 'company');
  }
  return PRESETS.find((entry) => entry.provider === known.provider) ?? preset('company');
}

const number = (value: unknown): string => (count(value) === undefined ? '' : String(value));
const shownName = (entry: { readonly label: string; readonly name: string }): string => (entry.label !== '' ? entry.label : entry.name);

/** A number typed into a field: `null` for none, which goes back to the default. */
function typedNumber(value: string): number | null | undefined {
  const trimmed = value.trim();
  if (trimmed === '') {
    return null;
  }
  const parsed = Number(trimmed.replace(/[,_\s]/g, ''));
  return Number.isFinite(parsed) ? parsed : undefined;
}

type TextKey = 'name' | 'label' | 'baseUrl' | 'apiVersion' | 'contextWindow' | 'maxTokens' | 'temperature' | 'idleTimeoutSecs' | 'caCertPath' | 'authHeaderName';

export class Connections {
  readonly element = h('div', { class: 'section' });
  private active = '';
  private all: Connection[] = [];
  private editing = false;
  private readonly latest = new Latest();
  /** Asked again after a wait: a form may have been opened meanwhile. */
  private readonly inForm = (): boolean => this.editing;
  private readonly feedback = new Feedback();

  constructor(private readonly canEdit: () => boolean) {}

  async load(): Promise<void> {
    if (this.editing) {
      return;
    }
    if (this.all.length === 0) {
      reading(this.element, heading('Connections'), 'the connections');
    }
    try {
      await this.latest.read(
        () => call('connections/list'),
        (answer) => {
          this.take(answer);
          if (!this.inForm()) {
            this.drawList();
          }
        },
      );
    } catch (error) {
      if (this.inForm()) {
        // A form that was opened meanwhile stays.
        return;
      }
      this.element.replaceChildren(heading('Connections'), unread(error, () => void this.load()));
    }
  }

  /** The program said that the options of the chat changed, as after a list of models arrived. */
  changedElsewhere(): void {
    void this.load();
  }

  /** Shows the list as a change left it. A list asked for before is older, so it is read once more. */
  private changed(answer: unknown): void {
    this.take(answer);
    this.drawList();
    void this.load();
  }

  private take(answer: unknown): void {
    const result = record(answer);
    this.active = text(result['active']) ?? '';
    this.all = list(result['connections']).map(connection);
  }

  // ----- the list -----

  private drawList(): void {
    this.editing = false;
    const rows = this.all.map((entry) => {
      const inUse = entry.name === this.active;
      const title = shownName(entry);
      const facts = entry.builtIn
        ? 'Answers without a model. Nothing leaves this machine.'
        : [entry.providerLabel, entry.model !== '' ? entry.model : 'no model chosen', text(entry.raw['dataBoundaryLabel'])].filter((part) => part !== undefined && part !== '').join(' \u00b7 ');
      const keyMissing = entry.raw['needsKey'] === true && !entry.hasKey;
      return h(
        'li',
        { class: inUse ? 'entry in-use' : 'entry' },
        h(
          'div',
          { class: 'entry-main' },
          h('div', { class: 'entry-title' }, h('strong', {}, title), inUse && h('span', { class: 'tag' }, icon('check'), 'In use'), entry.managed && h('span', { class: 'tag' }, icon('lock'), 'Managed')),
          h('div', { class: 'entry-facts muted' }, facts),
          keyMissing && status('warn', 'No key is stored for this connection.'),
        ),
        h(
          'div',
          { class: 'entry-actions' },
          !inUse && this.canEdit() && button('Use', { class: 'quiet small', 'aria-label': `Use ${title}` }, (event) => void this.use(entry, event.currentTarget as HTMLButtonElement)),
          !entry.builtIn && button(entry.managed ? 'Key and model' : 'Edit', { class: 'quiet small', 'aria-label': `Edit ${title}` }, () => this.edit(entry)),
        ),
      );
    });
    set(
      this.element,
      heading(
        'Connections',
        'Where the answers come from. The one in use applies to every open chat; a single chat can use another model from its own list.',
        button('Add Connection', { class: 'primary' }, () => this.edit(undefined)),
      ),
      this.feedback.element,
      // The demo alone is no connection: said here, with the same step the button above takes.
      this.all.every((entry) => entry.builtIn) &&
        h(
          'div',
          { class: 'empty' },
          h('strong', {}, 'No model is connected yet.'),
          h('p', { class: 'muted' }, 'Until one is, the built-in demo answers and nothing leaves this machine. Add a connection to OpenAI, Azure OpenAI, Anthropic, a local Ollama, or the endpoint your company runs.'),
        ),
      h('ul', { class: 'entries', 'aria-label': 'Connections' }, ...rows),
    );
  }

  private async use(entry: Connection, target: HTMLButtonElement): Promise<void> {
    try {
      this.changed(await during(target, () => call('connections/activate', { name: entry.name })));
      this.feedback.flash('ok', `${shownName(entry)} is in use now, in every open chat.`);
    } catch (error) {
      this.feedback.say('err', said(error));
    }
  }

  // ----- the form -----

  private edit(known: Connection | undefined): void {
    this.editing = true;
    this.feedback.clear();
    const raw = known?.raw ?? {};
    const managed = known?.managed === true;
    const fixed = managed || (known !== undefined && !this.canEdit());
    let chosen = presetOf(known);
    const form = {
      name: known?.name ?? '',
      label: known?.label ?? '',
      baseUrl: text(raw['baseUrl']) ?? chosen.baseUrl,
      apiVersion: text(raw['apiVersion']) ?? '',
      model: known?.model ?? '',
      apiKey: '',
      removeKey: false,
      ownModels: texts(raw['models']),
      contextWindow: number(raw['contextWindow']),
      maxTokens: number(raw['maxTokens']),
      temperature: number(raw['temperature']),
      idleTimeoutSecs: number(raw['idleTimeoutSecs']),
      wireApi: text(raw['wireApi']) ?? 'auto',
      reasoningEffort: text(raw['reasoningEffort']) ?? '',
      thinking: text(raw['thinking']) ?? '',
      thinkingDisplay: text(raw['thinkingDisplay']) ?? 'summarized',
      caCertPath: text(raw['caCertPath']) ?? '',
      allowInsecureHttp: raw['allowInsecureHttp'] === true,
      authType: '',
      authHeaderName: text(raw['authHeaderName']) ?? '',
      dataBoundary: '',
      headers: texts(raw['extraHeaders']).map((name): Header => ({ name, value: '', stored: true })),
      activate: known === undefined || known.name === this.active,
    };
    /** What a test found out, which the model field and the thinking level then offer. */
    let tested: Record<string, unknown> | undefined;
    /** The last test was made before a model was chosen: it could only ask for the list. */
    let listedOnly = false;
    /** What the program asked for again because the address changed. */
    const again = { apiKey: false, headers: new Set<string>() };
    const result = new Feedback();
    const checks = h('div', { class: 'checks', 'aria-live': 'polite' });

    const details = (): Record<string, unknown>[] => list(tested?.['modelDetails'] ?? raw['modelDetails']).map(record);
    const modelNote = (): string | undefined => text(record(tested?.['modelList'] ?? raw['modelList'])['message']) ?? undefined;
    const efforts = (): string[] | undefined => {
      const ofTest = tested !== undefined && isRecord(tested['model']) ? tested['model']['efforts'] : undefined;
      const found = Array.isArray(ofTest) ? ofTest : details().find((entry) => entry['id'] === form.model)?.['efforts'];
      return Array.isArray(found) ? texts(found) : undefined;
    };

    /** The connection as the form has it, or what is still missing in it. */
    const request = (): Record<string, unknown> | string => {
      const name = form.name.trim();
      if (name === '') {
        return 'Give the connection a name.';
      }
      if (managed) {
        return { name: known.name, model: form.model, reasoningEffort: form.reasoningEffort === '' ? null : form.reasoningEffort };
      }
      const numbers = { contextWindow: typedNumber(form.contextWindow), maxTokens: typedNumber(form.maxTokens), temperature: typedNumber(form.temperature), idleTimeoutSecs: typedNumber(form.idleTimeoutSecs) };
      if (Object.values(numbers).some((value) => value === undefined)) {
        return 'One of the numbers under Advanced is not a number.';
      }
      const headers: Record<string, string | null> = {};
      for (const header of form.headers) {
        if (header.name.trim() !== '') {
          headers[header.name.trim()] = header.value !== '' ? header.value : header.stored ? null : '';
        }
      }
      const anthropic = chosen.provider === 'anthropic';
      // Left out, the way the key is sent is worked out anew; a way that was saved stays while there is a key.
      const saved = text(raw['authType']);
      const authType = form.authType !== '' ? form.authType : saved !== undefined && saved !== 'none' && !form.removeKey ? saved : undefined;
      return {
        name: known?.name ?? name,
        provider: chosen.provider,
        baseUrl: form.baseUrl.trim(),
        model: form.model.trim(),
        label: form.label.trim(),
        ...(chosen.provider === 'azure_openai' ? { apiVersion: form.apiVersion.trim() } : {}),
        ...(authType === undefined ? {} : { authType }),
        ...(form.authType === 'custom_header' ? { authHeaderName: form.authHeaderName.trim() } : {}),
        ...(form.dataBoundary !== '' ? { dataBoundary: form.dataBoundary } : {}),
        ...numbers,
        wireApi: form.wireApi,
        reasoningEffort: form.reasoningEffort === '' ? null : form.reasoningEffort,
        ...(anthropic ? { thinking: form.thinking === '' ? null : form.thinking, thinkingDisplay: form.thinkingDisplay } : {}),
        caCertPath: form.caCertPath.trim() === '' ? null : form.caCertPath.trim(),
        allowInsecureHttp: form.allowInsecureHttp,
        extraHeaders: headers,
        models: form.ownModels,
      };
    };
    const credentials = (): Record<string, unknown> => ({ ...(form.apiKey !== '' ? { apiKey: form.apiKey } : {}), ...(form.removeKey ? { removeKey: true } : {}) });

    /** An error of the program, said where it belongs. An address that changed is no failure but a question. */
    const refused = (error: unknown): void => {
      if (error instanceof Refused && error.reason === 'address_changed') {
        again.apiKey = error.data['apiKey'] === true;
        again.headers = new Set(texts(error.data['names']));
        draw();
        return result.say('info', 'The address is another one than before. What was stored for the old address is not sent to the new one: enter it again where marked, or remove it.');
      }
      if (error instanceof Refused && error.reason === 'credential_store') {
        return result.say('err', `${error.message} Nothing was saved. Check that the credential store of your system is unlocked.`);
      }
      result.say('err', said(error));
    };

    const test = async (target: HTMLButtonElement): Promise<void> => {
      const draft = request();
      if (typeof draft === 'string') {
        return result.say('warn', draft);
      }
      checks.replaceChildren(status('busy', 'Asking the endpoint. A local model that has to be loaded first can take a few minutes.'));
      result.clear();
      try {
        tested = record(await during(target, () => call('connections/test', { connection: draft, ...credentials() })));
        // A program that does not say so called it a failure.
        listedOnly = text(tested['status']) === undefined ? draft['model'] === '' && tested['ok'] !== true : tested['status'] === 'chooseModel';
        again.apiKey = false;
        again.headers.clear();
        draw();
        if (listedOnly && details().length > 0) {
          // The next step is in the field for the model, so that is where the cursor goes.
          document.getElementById('connection-model')?.focus();
        }
      } catch (error) {
        checks.replaceChildren();
        refused(error);
      }
    };

    const save = async (target: HTMLButtonElement): Promise<void> => {
      const draft = request();
      if (typeof draft === 'string') {
        return result.say('warn', draft);
      }
      if (!managed && (draft['model'] === '' || draft['baseUrl'] === '')) {
        return result.say('warn', draft['baseUrl'] === '' ? 'Enter the address of the endpoint.' : 'Choose a model, or type the name of one.');
      }
      try {
        await during(target, async () => {
          const newName = managed ? known.name : form.name.trim();
          let toSave = draft;
          if (known !== undefined && newName !== known.name) {
            await call('connections/rename', { name: known.name, newName });
            toSave = { ...draft, name: newName };
          }
          const wanted = form.ownModels;
          this.changed(await call('connections/save', { connection: toSave, ...credentials(), activate: form.activate }));
          const kept = texts(this.all.find((entry) => entry.name === newName)?.raw['models']).filter((model) => !wanted.includes(model) && model !== form.model);
          const title = form.label.trim() !== '' ? form.label.trim() : newName;
          if (kept.length > 0 && !managed) {
            this.feedback.say('warn', `${title} is saved. ${kept.join(', ')} could not be taken off the list: this version of the codevello program keeps every model that was entered.`);
          } else {
            this.feedback.flash('ok', form.activate ? `${title} is saved and in use, in every open chat.` : `${title} is saved.`);
          }
        });
      } catch (error) {
        refused(error);
      }
    };

    const remove = async (): Promise<void> => {
      if (known === undefined) {
        return;
      }
      try {
        const answer = record(await call('connections/delete', { name: known.name }));
        if (answer['declined'] === true) {
          return;
        }
        this.changed(answer);
        this.feedback.flash('ok', `${shownName(known)} is deleted, with its key.`);
      } catch (error) {
        result.say('err', said(error));
      }
    };

    const draw = (): void => {
      const typed = (key: TextKey, attributes: Record<string, string | boolean | undefined> = {}): HTMLInputElement => {
        const element = input(form[key], { disabled: fixed, id: `connection-${key}`, ...attributes });
        element.addEventListener('input', () => (form[key] = element.value));
        return element;
      };

      // The key: typed once, kept by the system, never shown again.
      const keyField = (): HTMLElement => {
        const stored = known?.hasKey === true && !form.removeKey;
        const typing = input(form.apiKey, { type: 'password', id: 'connection-key', placeholder: stored ? 'Type a new key to replace the stored one' : 'Paste the key' });
        typing.addEventListener('input', () => (form.apiKey = typing.value));
        const note = h(
          'div',
          { class: 'field-note' },
          stored && status('ok', 'A key is stored in the credential store of this system. It is not shown again.'),
          form.removeKey && status('info', 'The stored key is removed when you save.'),
          stored &&
            button('Remove key', { class: 'link' }, () => {
              form.removeKey = true;
              form.apiKey = '';
              draw();
            }),
          form.removeKey &&
            button('Keep it', { class: 'link' }, () => {
              form.removeKey = false;
              draw();
            }),
          again.apiKey && status('info', 'Enter the key again for the new address, or remove it.'),
        );
        return field('API key', typing, `${chosen.keyHelp} It goes into the credential store of your system, never into a file.`, { note });
      };

      const modelGroups = (): MenuGroup[] => {
        const listed = details().map((entry) => {
          const id = text(entry['id']) ?? '';
          const window = count(entry['contextWindow']);
          return { value: id, name: id, ...(window === undefined || window === 0 ? {} : { meta: tokens(window) }), ...(entry['isNew'] === true ? { isNew: true } : {}) };
        });
        const more = texts(tested?.['models']).filter((id) => !listed.some((entry) => entry.value === id)).map((id) => ({ value: id, name: id }));
        const all = [...listed, ...more].filter((entry) => entry.value !== '');
        return [{ name: all.length > 0 ? 'Models of this connection' : '', entries: all, ...(all.length === 0 ? { note: 'No list yet. Test the connection to load it, or type the name of a model.' } : {}) }];
      };
      const model = choice('Model', [], form.model, (value) => {
        form.model = value;
        if (!details().some((entry) => entry['id'] === value) && !form.ownModels.includes(value)) {
          form.ownModels = [...form.ownModels, value];
        }
        draw();
      }, { groups: modelGroups, own: true });
      model.id = 'connection-model';
      const own = form.ownModels.filter((name) => name !== '');
      const ownList =
        own.length > 0 &&
        h(
          'div',
          { class: 'own-models' },
          h('span', { class: 'muted' }, 'Entered by you:'),
          ...own.map((name) =>
            h(
              'span',
              { class: 'own-model' },
              name,
              name !== form.model &&
                !fixed &&
                button(`Take ${name} off the list`, { class: 'icon-btn' }, () => {
                  form.ownModels = form.ownModels.filter((other) => other !== name);
                  draw();
                }, icon('cross')),
            ),
          ),
        );
      const note = modelNote();
      const azure = chosen.provider === 'azure_openai';
      const modelField = field(
        azure ? 'Deployment' : 'Model',
        model,
        azure ? 'The name of your deployment, not of the model behind it. You can type it.' : 'Choose from what the endpoint lists, or type a name it does not list.',
        { note: h('div', { class: 'field-note' }, note !== undefined && status('info', note), ownList) },
      );

      const levels = efforts();
      const effortOptions: Option[] = [{ value: '', name: 'Default', description: 'What the model does when nothing is asked for.' }, ...(levels ?? EFFORTS).map((value) => ({ value, name: value }))];
      const effort = choice('Thinking level', effortOptions, form.reasoningEffort, (value) => (form.reasoningEffort = value), { disabled: levels !== undefined && levels.length === 0 });
      const effortHelp =
        levels === undefined
          ? 'How much the model thinks before it answers. Nobody knows which levels this model takes, so all are offered; one it refuses shows in the test.'
          : levels.length === 0
            ? 'This model has no thinking levels.'
            : 'How much the model thinks before it answers. These are the levels this model takes.';

      const headerRows = h('div', { class: 'pairs' });
      form.headers.forEach((header, index) => {
        const name = input(header.name, { placeholder: 'Name', 'aria-label': 'Header name', disabled: fixed });
        const value = input(header.value, { type: 'password', placeholder: header.stored ? 'Stored. Type to replace' : 'Value', 'aria-label': `Value of ${header.name === '' ? 'the header' : header.name}`, disabled: fixed });
        name.addEventListener('input', () => (header.name = name.value));
        value.addEventListener('input', () => (header.value = value.value));
        const drop = button('Remove this header', { class: 'icon-btn', disabled: fixed }, () => {
          form.headers.splice(index, 1);
          draw();
        }, icon('cross'));
        headerRows.append(h('div', { class: 'pair' }, name, value, drop), ...(again.headers.has(header.name) ? [status('info', `Enter the value of ${header.name} again for the new address, or remove the header.`)] : []));
      });
      const addHeader = button('Add header', { class: 'link', disabled: fixed }, () => {
        form.headers.push({ name: '', value: '', stored: false });
        draw();
        const names = this.element.querySelectorAll<HTMLInputElement>('.pair input[aria-label="Header name"]');
        names[names.length - 1]?.focus();
      });

      const ca = typed('caCertPath', { placeholder: 'None' });
      const caRow = h('div', { class: 'with-button' }, ca, button('Browse\u2026', { class: 'quiet', disabled: fixed }, () => {
        void browse('file').then((path) => {
          if (path !== undefined) {
            form.caCertPath = path;
            ca.value = path;
          }
        });
      }));
      const effective = count(raw['effectiveIdleTimeoutSecs']);
      const anthropic = chosen.provider === 'anthropic';
      const auto = (description: string): Option => ({ value: '', name: 'Automatic', description });
      const advanced = fold(
        'Advanced',
        h(
          'div',
          { class: 'fields' },
          field('Context length', typed('contextWindow', { inputmode: 'numeric', placeholder: 'As the endpoint or the model says' }), 'Tokens the model takes at once. Set it only if the endpoint does not say, or says it wrong. From 1,000.'),
          field('Longest answer', typed('maxTokens', { inputmode: 'numeric', placeholder: 'Default' }), 'Tokens one answer may have at most. From 16.'),
          field('Thinking level', effort, effortHelp),
          !anthropic && field('API', choice('API', WIRE, form.wireApi, (value) => (form.wireApi = value), { disabled: fixed }), 'Which of the two OpenAI interfaces is spoken. Automatic is right unless the test says otherwise.'),
          anthropic && field('Thinking', choice('Thinking', [{ value: '', name: 'Default' }, { value: 'adaptive', name: 'Adaptive', description: 'The model decides how much to think.' }, { value: 'extended', name: 'Extended', description: 'Thinks before every answer.' }], form.thinking, (value) => (form.thinking = value), { disabled: fixed }), 'Whether the model thinks before it answers.'),
          anthropic && field('Thoughts shown', choice('Thoughts shown', [{ value: 'summarized', name: 'Summarised' }, { value: 'omitted', name: 'Not shown' }], form.thinkingDisplay, (value) => (form.thinkingDisplay = value), { disabled: fixed }), 'What the chat shows of the thinking.'),
          field('Temperature', typed('temperature', { inputmode: 'decimal', placeholder: 'Default' }), '0 to 2. Lower is more predictable. Leave it empty unless you know the model needs it.'),
          field('Wait for the answer', typed('idleTimeoutSecs', { inputmode: 'numeric', placeholder: effective === undefined ? 'Default' : `${effective} seconds` }), 'Seconds without a sign of life after which a request is given up. Raise it for slow local models. 5 to 86,400.'),
          field('How the key is sent', choice('How the key is sent', [auto(`As saved${text(raw['authType']) === undefined ? '' : `: ${AUTH.find((entry) => entry.value === raw['authType'])?.name ?? String(raw['authType'])}`}, or as this provider expects it.`), ...AUTH], form.authType, (value) => {
            form.authType = value;
            draw();
          }, { disabled: fixed }), 'Change it only if the test says the key was not accepted and the key is right.'),
          form.authType === 'custom_header' && field('Header for the key', typed('authHeaderName', { placeholder: 'X-Api-Key' }), 'The name of the header the key goes into.'),
          field('Where the data goes', choice('Where the data goes', [auto(`${text(raw['dataBoundaryLabel']) ?? 'Read from the address'}.`), ...BOUNDARY], form.dataBoundary, (value) => (form.dataBoundary = value), { disabled: fixed }), 'Shown in the chat, and what the rules of your organisation go by.'),
          field('Certificate authority file', caRow, 'A PEM file with the certificate of your company, if its gateway uses its own.'),
          field('Plain HTTP', toggle(form.allowInsecureHttp, 'Allow plain HTTP', (on) => (form.allowInsecureHttp = on), fixed), 'Allows an address without encryption on another machine. This machine itself needs no permission.'),
          field('Extra headers', h('div', {}, headerRows, addHeader), 'Sent with every request, as some gateways require. A value is kept like a key and not shown again.', { wide: true }),
        ),
      );
      advanced.open = this.element.querySelector<HTMLDetailsElement>('details.fold-part')?.open === true || again.headers.size > 0;

      const provider = segmented('Provider', PRESETS.map((entry) => ({ value: entry.value, name: entry.name })), chosen.value, (value) => {
        const next = preset(value);
        // An address nobody typed follows the provider; one that was typed stays.
        if (form.baseUrl.trim() === '' || form.baseUrl === chosen.baseUrl) {
          form.baseUrl = next.baseUrl;
        }
        chosen = next;
        tested = undefined;
        checks.replaceChildren();
        draw();
      }, known !== undefined);

      if (tested !== undefined) {
        const rows = list(tested['checks']).map(record).map((check) => status(check['status'] === 'ok' ? 'ok' : check['status'] === 'warning' ? 'warn' : 'err', text(check['message']) ?? ''));
        const [suggestion, warning] = [text(tested['suggestion']), text(tested['warning'])];
        const plain = status(tested['ok'] === true ? 'ok' : 'err', tested['ok'] === true ? 'The endpoint answers.' : (text(tested['error']) ?? 'The endpoint did not answer.'));
        // Without a model there was nobody to ask for an answer. That is a step on the way, not a failure.
        const found = details().length;
        const listing = [
          found > 0 ? status('ok', `The endpoint answers and lists ${plural(found, 'model')}.`) : status('warn', 'The endpoint named no models.'),
          status('info', found > 0 ? 'Choose one of them above and test again: then the model is asked for a short answer, too.' : 'Type the name of a model above and test again.'),
        ];
        checks.replaceChildren(
          ...(listedOnly ? listing : rows.length > 0 ? rows : [plain]),
          ...(warning !== undefined && warning !== '' ? [status('warn', warning)] : []),
          ...(suggestion !== undefined && suggestion !== '' ? [h('p', { class: 'suggestion' }, h('strong', {}, 'Next step: '), ...worded(suggestion))] : []),
        );
      }

      const useNow = h('label', { class: 'check' }, toggle(form.activate, 'Use this connection now', (on) => (form.activate = on)), h('span', {}, 'Use it now, in every open chat'));
      const needsKey = chosen.needsKey || known?.hasKey === true || form.authType !== '';
      const focused = (document.activeElement as HTMLElement | null)?.id ?? '';
      set(
        this.element,
        h('div', { class: 'crumbs' }, button('Connections', { class: 'link back' }, () => this.drawList(), icon('back'), 'Connections')),
        heading(known === undefined ? 'New connection' : shownName(known), known === undefined ? 'Choose the provider first. Then only what that provider needs is asked.' : undefined),
        managed && locked('Provided by your organisation. Only the key, the model and the thinking level can be changed here. Save it under another name to change more.'),
        h(
          'div',
          { class: 'fields' },
          field('Provider', provider, known !== undefined ? 'The provider of a connection stays. For another one, add a connection.' : undefined, { wide: true }),
          field('Name', typed('name', { placeholder: 'team' }), 'A short name without blanks, by which chats and the terminal refer to it.'),
          field('Shown as', typed('label', { placeholder: 'Optional' }), 'What the lists show instead of the name.'),
          field('Address', typed('baseUrl', { type: 'url', placeholder: chosen.placeholder }), chosen.addressHelp, { wide: true }),
          azure && field('API version', typed('apiVersion', { placeholder: 'Default' }), 'Only if your resource needs a certain one, such as 2024-10-21. Empty uses the current interface.'),
          needsKey ? keyField() : field('API key', h('div', { class: 'muted plain' }, chosen.keyHelp), undefined),
          modelField,
        ),
        advanced,
        h(
          'div',
          { class: 'test' },
          h('h3', {}, 'Test'),
          h('p', { class: 'muted' }, 'Asks the endpoint for its models, and the chosen model for one short answer with a harmless tool call. Nothing is saved by it.'),
          h('div', { class: 'form-actions' }, button('Test Connection', { class: 'secondary', 'data-focus': 'test' }, (event) => void test(event.currentTarget as HTMLButtonElement))),
          checks,
        ),
        result.element,
        h(
          'div',
          { class: 'form-actions end' },
          button('Save', { class: 'primary', 'data-focus': 'save' }, (event) => void save(event.currentTarget as HTMLButtonElement)),
          !fixed && useNow,
          h('span', { class: 'spacer' }),
          known !== undefined && !managed && this.canEdit() && button('Delete', { class: 'quiet danger' }, () => void remove()),
        ),
      );
      setChoice(model, form.model);
      if (focused !== '') {
        document.getElementById(focused)?.focus();
      }
    };
    draw();
    this.element.querySelector<HTMLElement>('.segmented button:not(:disabled)[tabindex="0"], input:not(:disabled)')?.focus();
  }
}
