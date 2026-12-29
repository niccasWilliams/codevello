// The workbench outside the editor: this stands where the editor would, with the stand-in in
// place of the program. Loaded before the script of a page, it gives the page the one object
// an editor would give it. What the stand-in is like is said in the address:
//   workbench.html?standin={"signedIn":false}&part=pipeline&state=noFolder

import { Desk } from '../../src/workbench/desk';
import { fromWorkbench, isPart, type ToWorkbench, type WorkbenchState } from '../../src/shared/workbenchMessages';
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
  startChats: (tasks) => {
    // As the editor does without chats of their own: the task for this folder goes into the prompt.
    const first = tasks.findIndex((task) => task.cwd === cwd);
    did.push(...tasks.map((task, index) => `${index === first ? 'compose' : 'wait'} ${task.title} in ${task.cwd}`));
    return Promise.resolve(tasks.map((_, index) => (index === first ? 'composed' : 'waiting')));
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

Object.assign(window, { acquireVsCodeApi: () => api, harness: { standin, send, did } });
