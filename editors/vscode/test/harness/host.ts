// The workbench outside the editor: this stands where the editor would, with the stand-in in
// place of the program. Loaded before the script of a page, it gives the page the one object
// an editor would give it. What the stand-in is like is said in the address:
//   workbench.html?standin={"signedIn":false}&part=pipeline&state=noFolder

import { Desk } from '../../src/workbench/desk';
import { fromWorkbench, isPart, type ToWorkbench, type WorkbenchState } from '../../src/shared/workbenchMessages';
import { taskChats } from '../../src/workbench/taskChats';
import { StandIn, type StandInOptions } from '../standin/workbench';

const asked = new URLSearchParams(location.search);
// `?theme=light` or `?theme=hc`: the colours of another theme, with the class an editor gives the page.
const theme = asked.get('theme');
if (theme === 'light' || theme === 'hc') {
  document.documentElement.classList.add(theme);
  document.addEventListener('DOMContentLoaded', () => {
    document.body.classList.remove('vscode-dark');
    document.body.classList.add(...(theme === 'hc' ? ['vscode-high-contrast'] : ['vscode-light']));
  });
}
const options = JSON.parse(asked.get('standin') ?? '{}') as StandInOptions;
const standin = new StandIn({ now: Date.now(), ...options });
const cwd = '/work/shop/checkout-service';
const did: string[] = [];
let kept: unknown;

const send = (message: ToWorkbench): void => {
  window.dispatchEvent(new MessageEvent('message', { data: message }));
};
const STATES: Readonly<Record<string, WorkbenchState>> = {
  noFolder: { usable: false, why: 'The workbench shows the repository of a project folder. Open one to see it.', whyAction: 'openFolder', folder: '' },
  starting: { usable: false, why: 'Codevello is starting\u2026', folder: 'checkout-service', path: cwd },
  untrusted: { usable: false, why: 'Codevello does not start in Restricted Mode. Trust the workspace to see its repository.', whyAction: 'manageTrust', folder: 'checkout-service', path: cwd },
};
const state: WorkbenchState = STATES[asked.get('state') ?? ''] ?? { usable: true, folder: 'checkout-service', path: cwd };

const desk = new Desk(standin, {
  post: (message) => void setTimeout(() => send(message), 0),
  cwd: () => cwd,
  open: (path, line) => void did.push(`open ${path}${line === undefined ? '' : `:${line}`}`),
  openUrl: (url) => void did.push(`openUrl ${url}`),
  compose: (request) => void did.push(`compose ${request}`),
  confirm: () => Promise.resolve(true),
  command: (name) => void did.push(`command ${name}`),
  log: (line) => void did.push(`log ${line}`),
  changed: () => undefined,
  roots: () => [],
  saved: () => Promise.resolve(true),
  showChat: (key) => void did.push(`showChat ${key}`),
  // As the editor does it, with invented chats: `?open=["/work/shop/storefront"]` names the folders
  // the window has open beside this one, `?mayAnswer=1` how many chats may answer at once.
  startChats: (tasks, again) => chats.start(tasks, again),
  chatsAhead: (tasks) => chats.ahead(tasks),
});
const open = new Set<string>([cwd, ...(JSON.parse(asked.get('open') ?? '[]') as string[])]);
let chatKey = 0;
/** The chats that were opened and not closed: `harness.closeChat('c1')` closes one. */
const openChats = new Set<string>();
const chats = taskChats<string>({
  several: () => asked.get('chats') !== 'one',
  folder: (path) => (open.has(path) ? path : undefined),
  inFront: (folder) => folder === cwd,
  mayAnswer: () => (asked.has('mayAnswer') ? Number(asked.get('mayAnswer')) : 4),
  answering: () => 0,
  room: () => Math.max(0, Number(asked.get('mayOpen') ?? 12) - chatKey),
  isOpen: (key) => openChats.has(key),
  open: (task) => {
    if (chatKey >= Number(asked.get('mayOpen') ?? 12)) {
      return Promise.resolve(undefined);
    }
    chatKey += 1;
    did.push(`${task.send ? 'send' : 'compose'} ${task.title} in ${task.folder}`);
    openChats.add(`c${chatKey}`);
    return Promise.resolve({ key: `c${chatKey}`, sent: task.send });
  },
});

const api = {
  postMessage(raw: unknown): void {
    const message = fromWorkbench(raw);
    if (message === undefined) {
      did.push(`ignored ${JSON.stringify(raw)}`);
      return;
    }
    if (message.type === 'ready') {
      const part = asked.get('part');
      setTimeout(() => {
        send({ type: 'state', state });
        send({ type: 'visible', visible: true });
        if (isPart(part)) {
          send({ type: 'show', part });
        }
      }, 0);
      return;
    }
    void desk.receive(message);
  },
  getState: (): unknown => kept,
  setState: (value: unknown): void => {
    kept = value;
  },
};

Object.assign(window, { acquireVsCodeApi: () => api, harness: { standin, send, did, closeChat: (key: string) => openChats.delete(key) } });
