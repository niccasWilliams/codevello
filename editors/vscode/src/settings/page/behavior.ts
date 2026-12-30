// What the program keeps as settings, each with where its value comes from, whether it
// can be changed here, and one line on what it does. A change is saved at once and says
// when it takes effect.

import { plural } from '../../shared/format';
import { Latest } from '../../shared/latest';
import { count, list, record, text } from '../../shared/read';
import type { SettingsFile } from '../../shared/settingsMessages';
import { SETTINGS_FILES } from '../../shared/settingsMessages';
import { browse, call, post, said } from './host';
import { button, choice, Feedback, h, heading, input, locked, reading, set, status, toggle, unread } from './ui';

interface Known {
  readonly title: string;
  readonly help: string;
  readonly section: 'behavior' | 'context';
  readonly kind: 'switch' | 'text' | 'long' | 'mode' | 'folder' | 'folders';
  readonly placeholder?: string;
}

const KNOWN: Readonly<Record<string, Known>> = {
  defaultMode: { title: 'Mode of a new chat', section: 'behavior', kind: 'mode', help: 'What a new chat may do without asking. Auto is never where a chat starts: it is switched on in a chat, for that chat only.' },
  allowShellCommands: { title: 'Shell commands', section: 'behavior', kind: 'switch', help: 'Whether Codevello may propose commands at all. Each one is still shown before it runs.' },
  allowAutoMode: { title: 'Auto mode', section: 'behavior', kind: 'switch', help: 'Whether a chat may be switched to the mode in which changes and commands run without asking, except for a list of risky steps.' },
  requireDiffConfirmation: { title: 'Confirm every change', section: 'behavior', kind: 'switch', help: 'The mode Auto, too, then shows every file change and waits for your approval.' },
  auditMcpCalls: { title: 'Log MCP calls', section: 'behavior', kind: 'switch', help: 'Writes every call of an MCP tool to the audit log of the program.' },
  discoverModels: { title: 'Find new models', section: 'behavior', kind: 'switch', help: 'Asks the connection in use which models it offers, at most every six hours, and marks the new ones in the list.' },
  allowGitlabReads: { title: 'Read GitLab in a chat', section: 'behavior', kind: 'switch', help: 'Whether Codevello may read the GitLab project of a repository in a chat: its pipelines, logs and merge requests, where you signed in. It changes nothing there, and the workbench reads the same either way.' },
  allowOtherRepositories: { title: 'Read other repositories', section: 'behavior', kind: 'switch', help: 'Whether Codevello may read files outside the project. It asks once for each repository, except for the folders open in this window and those below. It never changes anything there, in no mode, and files with credentials stay closed.' },
  readableFolders: { title: 'Always readable', section: 'behavior', kind: 'folders', help: 'Folders outside the project that are read without a question, in every chat. An approval you gave for always is listed here.' },
  language: { title: 'Language of answers', section: 'context', kind: 'text', placeholder: 'auto', help: 'The language answers are written in. "auto" follows the language you write in.' },
  responseStyle: { title: 'Style of answers', section: 'context', kind: 'long', placeholder: 'Short, without preamble', help: 'How answers should read, in your own words. Up to 500 characters.' },
  knowledgeFolder: { title: 'Knowledge folder', section: 'context', kind: 'folder', placeholder: 'None', help: 'A folder of documents to look things up in, such as a handbook. A relative path is looked for in each project.' },
};

const SOURCE: Readonly<Record<string, string>> = { default: 'Default', user: 'Set by you', organization: 'Set by your organisation', project: 'From the project' };
const APPLIES: Readonly<Record<string, string>> = {
  now: 'It applies now, in every open chat.',
  nextMessage: 'It applies from the next message on.',
  newChat: 'It applies to new chats. The chat that is open stays as it is.',
};
const FILES: Readonly<Record<SettingsFile, readonly [string, string]>> = {
  instructions: ['Your instructions', 'What Codevello is told before every chat, for all your projects. A file of your own replaces the built-in text.'],
  projectRules: ['Project rules (AGENTS.md)', 'What holds in this project, for everyone who works in it. It is part of the repository.'],
  personalNotes: ['Personal notes', 'What holds in this project for you alone. It is not part of the repository.'],
  configuration: ['Configuration file', 'Everything on these pages as one file, for those who prefer to edit it by hand.'],
};

export class Behavior {
  readonly element = h('div', { class: 'section' });
  private settings: Record<string, unknown>[] = [];
  private files: Record<string, unknown>[] = [];
  private readonly latest = new Latest();
  private readonly said = new Map<string, Feedback>();

  constructor(private readonly section: 'behavior' | 'context') {}

  async load(): Promise<void> {
    if (this.settings.length === 0) {
      reading(this.element, this.head(), 'the settings');
    }
    try {
      await this.latest.read(
        () => call('settings/get'),
        (said_) => {
          const answer = record(said_);
          this.settings = list(answer['settings']).map(record);
          this.files = list(answer['files']).map(record);
          this.draw();
        },
      );
    } catch (error) {
      this.element.replaceChildren(this.head(), unread(error, () => void this.load()));
    }
  }

  private head(): HTMLElement {
    return this.section === 'behavior'
      ? heading('Behavior', 'What Codevello may do by itself. Every change here is saved at once.')
      : heading('Project context', 'What Codevello knows before the first message: how to answer, where to look things up, and the rules of this project.');
  }

  private feedback(key: string): Feedback {
    let feedback = this.said.get(key);
    if (feedback === undefined) {
      feedback = new Feedback();
      this.said.set(key, feedback);
    }
    return feedback;
  }

  private async set(key: string, value: unknown): Promise<void> {
    const feedback = this.feedback(key);
    try {
      const answer = record(await call('settings/set', { key, value }));
      const applies = text(answer['applies']) ?? '';
      // Read again: a setting can lock or unlock another.
      await this.load();
      this.feedback(key).flash('ok', `Saved. ${APPLIES[applies] ?? ''}`);
    } catch (error) {
      await this.load();
      feedback.say('err', said(error));
    }
  }

  private row(setting: Record<string, unknown>): HTMLElement {
    const key = text(setting['key']) ?? '';
    const known: Known = KNOWN[key] ?? { title: key, section: 'behavior', kind: typeof setting['value'] === 'boolean' ? 'switch' : 'text', help: '' };
    const editable = setting['editable'] === true;
    const source = text(setting['source']) ?? 'default';
    const value = setting['value'];
    const id = `setting-${key}`;
    const save = (next: unknown): void => void this.set(key, next);
    let control: HTMLElement;
    let extra: HTMLElement | false = false;
    if (known.kind === 'switch') {
      control = toggle(value === true, known.title, save, !editable);
    } else if (known.kind === 'mode') {
      const options = list(setting['options']).map(record).map((option) => ({ value: text(option['id']) ?? '', name: text(option['name']) ?? text(option['id']) ?? '', ...(text(option['description']) === undefined ? {} : { description: text(option['description']) ?? '' }) }));
      control = choice(known.title, options, text(value) ?? '', save, { disabled: !editable, search: false });
    } else if (known.kind === 'folders') {
      control = this.folders(list(value).map(text).filter((folder) => folder !== undefined), editable, save);
    } else {
      const field = known.kind === 'long' ? h('textarea', { rows: '2', spellcheck: 'true', maxlength: '500', placeholder: known.placeholder, disabled: !editable }) : input('', { placeholder: known.placeholder, disabled: !editable, maxlength: known.kind === 'text' ? '40' : undefined });
      field.value = text(value) ?? '';
      const before = field.value;
      // Saved when the field is left or Enter is pressed, and only if something changed.
      const commit = (): void => {
        if (field.value !== before) {
          save(field.value.trim() === '' ? null : field.value);
        }
      };
      field.addEventListener('blur', commit);
      field.addEventListener('keydown', (event) => {
        if ((event as KeyboardEvent).key === 'Enter' && (known.kind !== 'long' || (event as KeyboardEvent).ctrlKey || (event as KeyboardEvent).metaKey)) {
          event.preventDefault();
          field.blur();
        }
      });
      control = field;
      if (known.kind === 'folder') {
        control = h('div', { class: 'with-button' }, field, button('Browse\u2026', { class: 'quiet', disabled: !editable }, () => {
          void browse('folder').then((path) => path !== undefined && save(path));
        }));
        const folder = record(setting['folder']);
        const documents = count(folder['documents']);
        extra =
          setting['folder'] !== null && setting['folder'] !== undefined &&
          (folder['exists'] === true
            ? status('ok', `${text(folder['path']) ?? ''}: ${folder['more'] === true ? 'more than ' : ''}${plural(documents ?? 0, 'document')}.`)
            : folder['perProject'] === true
              ? status('info', 'A relative path: it is looked for in each project.')
              : status('warn', `${text(folder['path']) ?? 'The folder'} does not exist.`));
      }
    }
    control.id = control.id === '' ? id : control.id;
    const reset = editable && source === 'user' && button('Reset', { class: 'link', 'aria-label': `Reset ${known.title} to the default` }, () => save(null));
    return h(
      'div',
      { class: `setting kind-${known.kind}`, role: 'group', 'aria-labelledby': `${id}-title` },
      h(
        'div',
        { class: 'setting-text' },
        h(
          'div',
          { class: 'setting-title' },
          h('strong', { id: `${id}-title` }, known.title),
          // Where it is locked, the line below says by whom and why; the mark would only repeat it.
          editable && h('span', { class: source === 'default' ? 'tag quiet-tag' : 'tag' }, SOURCE[source] ?? source),
          reset,
        ),
        known.help !== '' && h('p', { class: 'muted' }, known.help),
        !editable && locked(text(setting['lockedReason']) ?? 'It cannot be changed here.'),
        extra,
        this.feedback(key).element,
      ),
      h('div', { class: 'setting-control' }, control),
    );
  }

  /** A list of folders: each can be taken out, and one more chosen in the editor's dialog. */
  private folders(folders: readonly string[], editable: boolean, save: (next: unknown) => void): HTMLElement {
    const without = (folder: string): unknown => (folders.length === 1 ? null : folders.filter((other) => other !== folder));
    return h(
      'div',
      { class: 'folder-list' },
      folders.length === 0 && h('p', { class: 'muted' }, 'None'),
      ...folders.map((folder) =>
        h('div', { class: 'folder-row' }, h('code', { class: 'path' }, folder), button('Remove', { class: 'quiet small', disabled: !editable, 'aria-label': `Remove ${folder}` }, () => save(without(folder)))),
      ),
      button('Add\u2026', { class: 'quiet', disabled: !editable, 'aria-label': 'Add a readable folder' }, () => {
        void browse('folder').then((path) => path !== undefined && save([...folders, path]));
      }),
    );
  }

  private draw(): void {
    const focused = (document.activeElement as HTMLElement | null)?.id ?? '';
    const mine = this.settings.filter((setting) => (KNOWN[text(setting['key']) ?? '']?.section ?? 'behavior') === this.section);
    const order = Object.keys(KNOWN);
    mine.sort((a, b) => (order.indexOf(text(a['key']) ?? '') + 100) % 100 - (order.indexOf(text(b['key']) ?? '') + 100) % 100);
    const files =
      this.section === 'context' &&
      h(
        'div',
        { class: 'settings-files' },
        h('h3', {}, 'Files'),
        h('p', { class: 'muted' }, 'Read again before the next message whenever they change.'),
        ...SETTINGS_FILES.map((id) => {
          const file = this.files.find((entry) => entry['id'] === id);
          if (file === undefined) {
            return false;
          }
          const [title, help] = FILES[id];
          const exists = file['exists'] === true;
          // A file the program does not make is begun in the editor, and is there once saved.
          const can = text(file['path']) !== undefined;
          return h(
            'div',
            { class: 'setting' },
            h('div', { class: 'setting-text' }, h('div', { class: 'setting-title' }, h('strong', {}, title), !exists && h('span', { class: 'tag quiet-tag' }, 'Not there yet')), h('p', { class: 'muted' }, help), h('code', { class: 'path' }, text(file['path']) ?? '')),
            h('div', { class: 'setting-control' }, can && button(exists ? 'Open' : 'Create and Open', { class: 'quiet', 'aria-label': `${exists ? 'Open' : 'Create and open'}: ${title}` }, () => post({ type: 'openFile', file: id }))),
          );
        }),
      );
    set(this.element, this.head(), h('div', { class: 'settings-list' }, ...mine.map((setting) => this.row(setting))), files);
    if (focused !== '') {
      document.getElementById(focused)?.focus();
    }
  }
}
