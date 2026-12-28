// The settings page. It shows what the codevello program keeps and asks the extension
// host to change it; it keeps nothing itself, and no credential ever comes back to it.

import type { SettingsSection } from '../../shared/model';
import { SETTINGS_SECTIONS } from '../../shared/model';
import type { SettingsState, ToSettings } from '../../shared/settingsMessages';
import { type IconName, mark } from '../../webview/dom';
import { Behavior } from './behavior';
import { Connections } from './connections';
import { post, settle } from './host';
import { McpServers } from './mcp';
import { button, h, heading, icon, status } from './ui';

const root = document.getElementById('app');
if (root === null) {
  throw new Error('The page has no place for the settings.');
}

const NAMES: Readonly<Record<SettingsSection, readonly [string, IconName]>> = {
  connections: ['Connections', 'plug'],
  mcp: ['MCP Servers', 'server'],
  behavior: ['Behavior', 'sliders'],
  context: ['Project context', 'book'],
  about: ['About', 'info'],
};

let state: SettingsState | undefined;
let section: SettingsSection = 'connections';
let loaded = false;

const offers = (extension: string): boolean => state?.program?.extensions.includes(extension) === true;
const connections = new Connections(() => offers('connectionEditing'));
const mcp = new McpServers(() => offers('mcpImport'), () => state?.remote === true);
const behavior = new Behavior('behavior');
const context = new Behavior('context');
const about = h('div', { class: 'section' });
const panels: Readonly<Record<SettingsSection, HTMLElement>> = { connections: connections.element, mcp: mcp.element, behavior: behavior.element, context: context.element, about };

const tabs = h('div', { class: 'tabs', role: 'tablist', 'aria-label': 'Settings', 'aria-orientation': 'vertical' });
const stage = h('main', { class: 'stage', role: 'tabpanel', tabindex: '-1' });
const where = h('span', { class: 'muted' });
root.append(h('div', { class: 'settings' }, h('header', { class: 'settings-head' }, mark(), h('h1', {}, 'Codevello Settings'), where), h('div', { class: 'settings-body' }, h('nav', {}, tabs), stage)));

function drawAbout(): void {
  const program = state?.program;
  const fact = (name: string, value: string): HTMLElement => h('div', { class: 'fact' }, h('dt', {}, name), h('dd', {}, value));
  about.replaceChildren(
    heading('About'),
    h(
      'dl',
      { class: 'facts' },
      fact('Extension', state?.extensionVersion ?? ''),
      fact('Program', program === undefined ? 'not running' : `${program.name} ${program.version}`),
      fact('Project', state?.folder ?? ''),
    ),
    h('p', { class: 'muted' }, 'The extension draws the chat and these pages. The codevello program beside it does the work, and is the same one the terminal runs.'),
    h(
      'div',
      { class: 'form-actions' },
      button('Show Log', { class: 'secondary' }, () => post({ type: 'command', name: 'showLog' })),
      button('Restart Program', { class: 'secondary' }, () => post({ type: 'command', name: 'restart' })),
      button('Editor Settings', { class: 'secondary' }, () => post({ type: 'command', name: 'editorSettings' })),
      button('Open Configuration File', { class: 'secondary' }, () => post({ type: 'openFile', file: 'configuration' })),
    ),
  );
}

/** Why there is nothing to show, with the step that changes it. */
function unusable(): HTMLElement {
  const action = state?.whyAction;
  const label = action === 'manageTrust' ? 'Manage Workspace Trust' : action === 'openFolder' ? 'Open Folder' : 'Restart Program';
  return h(
    'div',
    { class: 'section' },
    heading(NAMES[section][0]),
    state?.why === undefined || action === undefined ? status('busy', state?.why ?? 'Starting Codevello\u2026') : status('warn', state.why),
    action !== undefined && h('div', { class: 'form-actions' }, button(label, { class: 'primary' }, () => post({ type: 'command', name: action }))),
  );
}

function load(which: SettingsSection): void {
  switch (which) {
    case 'connections':
      return void connections.load();
    case 'mcp':
      return void mcp.load();
    case 'behavior':
      return void behavior.load();
    case 'context':
      return void context.load();
    case 'about':
      return drawAbout();
  }
}

function drawTabs(): void {
  const mine = SETTINGS_SECTIONS.filter((name) => name !== 'mcp' || offers('mcp') || state?.usable !== true).filter((name) => (name !== 'behavior' && name !== 'context') || offers('settings') || state?.usable !== true);
  tabs.replaceChildren(
    ...mine.map((name) => {
      const [title, sign] = NAMES[name];
      const tab = h('button', { type: 'button', role: 'tab', id: `tab-${name}`, 'aria-selected': String(name === section), tabindex: name === section ? '0' : '-1' }, icon(sign), h('span', {}, title));
      tab.addEventListener('click', () => show(name));
      return tab;
    }),
  );
  stage.setAttribute('aria-labelledby', `tab-${section}`);
}

function show(next: SettingsSection, focus = false): void {
  section = next;
  drawTabs();
  const usable = state?.usable === true || next === 'about';
  stage.replaceChildren(usable ? panels[next] : unusable());
  if (usable) {
    load(next);
  }
  if (focus) {
    document.getElementById(`tab-${next}`)?.focus();
  }
}

tabs.addEventListener('keydown', (event) => {
  const all = [...tabs.querySelectorAll<HTMLElement>('[role="tab"]')];
  const at = all.findIndex((tab) => tab.getAttribute('aria-selected') === 'true');
  const step = event.key === 'ArrowDown' || event.key === 'ArrowRight' ? 1 : event.key === 'ArrowUp' || event.key === 'ArrowLeft' ? -1 : 0;
  const to = event.key === 'Home' ? 0 : event.key === 'End' ? all.length - 1 : step === 0 ? -1 : (at + step + all.length) % all.length;
  const name = all[to]?.id.replace('tab-', '');
  const known = SETTINGS_SECTIONS.find((candidate) => candidate === name);
  if (known !== undefined) {
    event.preventDefault();
    show(known, true);
  }
});

function receive(message: ToSettings): void {
  if (settle(message)) {
    return;
  }
  switch (message.type) {
    case 'state': {
      const was = state?.usable === true;
      state = message.state;
      where.textContent = state.folder;
      where.title = state.folder;
      // Drawn anew only when the program came or went: a form that is being filled in stays.
      if (!loaded || was !== state.usable) {
        loaded = true;
        show(section);
      } else {
        drawTabs();
        if (section === 'about') {
          drawAbout();
        }
      }
      return;
    }
    case 'show':
      return show(message.section);
    case 'told':
      if (message.method.startsWith('mcp/')) {
        mcp.told(message.method, message.params);
      } else if (message.method === 'options/changed' && section === 'connections') {
        connections.changedElsewhere();
      }
      return;
  }
}

window.addEventListener('message', (event: MessageEvent<unknown>) => {
  const data = event.data;
  if (typeof data === 'object' && data !== null && typeof (data as { type?: unknown }).type === 'string') {
    receive(data as ToSettings);
  }
});

post({ type: 'ready' });
