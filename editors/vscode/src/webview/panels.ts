// What the view shows instead of a conversation: why it cannot start, and how to begin.

import type { HostCommand } from '../shared/messages';
import { ago, shownTitle } from '../shared/chats';
import { plural } from '../shared/format';
import type { Blocked, Frame } from '../shared/model';
import { request } from '../shared/problems';
import { send } from './api';
import { add, button, h, icon, type IconName, mark } from './dom';

function action(label: string, name: HostCommand, primary = false): HTMLButtonElement {
  return button(label, { class: primary ? 'primary' : 'secondary' }, () => send({ type: 'command', name }));
}

function panel(sign: IconName, title: string, text: string, ...rest: (Node | false)[]): HTMLElement {
  return h('div', { class: 'panel' }, h('div', { class: 'panel-sign' }, icon(sign)), h('h2', {}, title), h('p', {}, text), ...rest);
}

function busy(text: string, extra = ''): HTMLElement {
  return h('div', { class: `panel busy ${extra}`.trim(), role: 'status' }, h('span', { class: 'spin' }), h('p', { class: 'muted' }, text));
}

export function blockedPanel(blocked: Blocked): HTMLElement {
  switch (blocked.kind) {
    case 'untrusted':
      return panel(
        'lock',
        'Trust this workspace to start',
        'Codevello reads this workspace and runs commands in it, so it does not start in Restricted Mode. Nothing is started until the workspace is trusted.',
        h('div', { class: 'actions' }, action('Manage Workspace Trust', 'manageTrust', true)),
      );
    case 'noFolder':
      return panel(
        'folder',
        'Open a folder to start',
        'Codevello works inside one project folder: it reads and changes files only there.',
        h('div', { class: 'actions' }, action('Open Folder', 'openFolder', true)),
      );
    case 'elsewhere':
      // Every chat is in a tab. The side bar holds none, and says where they are.
      return panel(
        'chat',
        blocked.chats === 1 ? 'The chat is open in an editor tab' : `${blocked.chats} chats are open in editor tabs`,
        'A chat is shown in one place at a time. Whatever runs in a tab goes on there.',
        h('div', { class: 'actions' }, action(blocked.chats === 1 ? 'Go to the Chat' : 'Go to a Chat', 'openChats', true), button('New Chat', { class: 'secondary' }, () => send({ type: 'newChat' }))),
      );
    case 'starting':
      return busy('Starting Codevello\u2026');
    case 'opening':
      return busy('Opening the chat\u2026', 'opening');
    case 'failed': {
      const log =
        blocked.log.length > 0 &&
        h(
          'details',
          { class: 'fold-part' },
          h('summary', {}, icon('chevron'), h('span', {}, 'What the program wrote')),
          h('pre', { class: 'log', tabindex: '0' }, blocked.log.join('\n')),
        );
      return h(
        'div',
        { class: 'panel failed', role: 'alert' },
        h('div', { class: 'panel-sign' }, icon('problem')),
        h('h2', {}, blocked.title),
        h('p', {}, blocked.detail),
        h(
          'div',
          { class: 'actions' },
          action(blocked.chatOnly === true ? 'Try Again' : 'Restart', 'restart', true),
          blocked.settings && action('Open Setting', 'openSettings'),
          action('Show Log', 'showLog'),
        ),
        log,
      );
    }
  }
}

function starters(frame: Frame, compose: (request: string) => void): HTMLElement | false {
  const { file, fileProblems, projectProblems } = frame.context;
  const entries: HTMLElement[] = [];
  const entry = (sign: IconName, label: (Node | string)[], begin: () => void): void => {
    const text = h('span', { class: 'starter-text' });
    add(text, label);
    const node = h('button', { type: 'button', class: 'starter' }, icon(sign), text);
    node.addEventListener('click', begin);
    entries.push(h('li', {}, node));
  };
  const name = (path: string): HTMLElement => h('span', { class: 'starter-file', title: path }, path.split('/').pop() ?? path);
  if (file !== undefined && fileProblems !== undefined) {
    entry('problem', [`Fix ${fileProblems === 1 ? 'the problem' : `${fileProblems} problems`} in `, name(file)], () => {
      send({ type: 'command', name: 'addFileProblems' });
      compose(request('fix', fileProblems));
    });
  } else if (projectProblems !== undefined) {
    entry('problem', [`Fix ${plural(projectProblems, 'problem')} in this project`], () => {
      send({ type: 'command', name: 'addProjectProblems' });
      compose(request('fix', projectProblems));
    });
  }
  if (file !== undefined) {
    entry('file', ['Explain ', name(file)], () => compose('Explain what this file does and how it fits into the project.'));
  }
  entry('folder', ['Explain this project'], () => compose('Explain what this project does and how it is organised.'));
  return h('ul', { class: 'starters', 'aria-label': 'Ways to begin' }, ...entries.slice(0, 3));
}

/**
 * The way to the workbench from an empty chat. The strip above the chat leads there too,
 * but it can be put away, and whoever has just updated has not seen either yet.
 */
function tour(): HTMLElement {
  const open = h(
    'button',
    { type: 'button', class: 'starter tour-entry', title: 'Open the workbench: the map of this repository, its pipeline, branches, versions and environment' },
    icon('graph'),
    h('span', { class: 'starter-text' }, 'Open the workbench'),
  );
  open.addEventListener('click', () => send({ type: 'workbench' }));
  return h('section', { class: 'tour', 'aria-labelledby': 'tour-head' }, h('h3', { id: 'tour-head', class: 'eyebrow' }, 'New: map, pipeline, branches'), h('ul', { class: 'starters' }, h('li', {}, open)));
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
      icon('chat'),
      h('span', { class: 'earlier-title' }, shownTitle(chat.title)),
      chat.updatedAt !== undefined && h('span', { class: 'earlier-when' }, ago(chat.updatedAt, now, true)),
    );
    open.addEventListener('click', () => send({ type: 'openChat', id: chat.id }));
    return h('li', {}, open);
  });
  return h(
    'section',
    { class: 'recent', 'aria-labelledby': 'recent-chats' },
    h(
      'div',
      { class: 'recent-head' },
      h('h3', { id: 'recent-chats', class: 'eyebrow' }, 'Recent'),
      button('All chats', { class: 'link' }, () => send({ type: 'command', name: 'previousChats' })),
    ),
    h('ul', { class: 'starters' }, ...rows),
  );
}

/**
 * The state before the first prompt: one question, what fits the moment, and where the
 * last chats went on. Without a model the same place leads to the first connection.
 */
export function welcome(frame: Frame, compose: (request: string) => void): HTMLElement {
  const where =
    frame.folders > 1
      ? button(frame.folder, { class: 'link', title: 'Work in another folder' }, () => send({ type: 'command', name: 'pickFolder' }))
      : h('span', { class: 'where-name' }, frame.folder);
  const head = h('div', { class: 'welcome-head' }, mark(), h('h2', {}, 'What can I do for you?'), h('p', { class: 'where' }, icon('folder'), where));
  if (frame.demo) {
    const steps = h(
      'ol',
      { class: 'steps' },
      h('li', {}, h('strong', {}, 'Choose a provider'), h('span', {}, 'OpenAI, Azure OpenAI, Anthropic, Ollama, or the endpoint of your company.')),
      h('li', {}, h('strong', {}, 'Paste the key'), h('span', {}, 'It goes into the credential store of your system, not into a file.')),
      h('li', {}, h('strong', {}, 'Test and pick a model'), h('span', {}, 'Each check says what to do if it fails.')),
    );
    return h(
      'div',
      { class: 'welcome first' },
      head,
      h(
        'section',
        { class: 'connect', 'aria-label': 'Connect a model' },
        h('p', {}, 'No model is connected yet. Until one is, a built-in demo answers and nothing leaves this machine.'),
        frame.canSetUp && steps,
        frame.canSetUp
          ? button('Connect a Model', { class: 'primary' }, () => send({ type: 'settings', section: 'connections' }))
          : h('p', { class: 'muted' }, 'Set one up with "codevello setup" in a terminal.'),
      ),
    );
  }
  return h('div', { class: 'welcome' }, head, starters(frame, compose), tour(), recent(frame));
}
