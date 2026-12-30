// The page beside a pyproject.toml outside the editor: this stands where the editor would,
// with answers the program gave once in place of the program. What is shown is said in the
// address:
//   pyproject.html?scene=broken&theme=light&cursor=12

import { fromPyprojectPage, type PyprojectState, type ToPyproject } from '../../src/shared/pyproject';
import { answerOf, isScene, type Scene } from '../standin/pyproject';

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
const did: string[] = [];
let kept: unknown;

const send = (message: ToPyproject): void => {
  window.dispatchEvent(new MessageEvent('message', { data: message }));
};
const usable: PyprojectState = { file: 'pyproject.toml', canChange: asked.get('change') !== 'no' };
const STATES: Readonly<Record<string, PyprojectState>> = {
  starting: { ...usable, why: 'Codevello is starting\u2026' },
  untrusted: { ...usable, why: 'Codevello does not start in Restricted Mode. Trust the workspace to see this file read.', whyAction: 'manageTrust' },
  noFolder: { ...usable, why: 'Codevello reads the file with the program that runs for a project folder. Open the folder of this file to see it read.' },
};

/** What the page is sent for a scene, in the order an editor would send it. */
function play(scene: string): void {
  const state = STATES[scene];
  send({ type: 'state', state: state ?? usable });
  if (state !== undefined) {
    return;
  }
  send({ type: 'reading' });
  if (scene === 'reading') {
    return;
  }
  if (scene === 'unsupported' || scene === 'stopped') {
    send({ type: 'failure', reason: scene, message: scene === 'stopped' ? 'The program ended.' : 'Method not found' });
    return;
  }
  const named: Scene = isScene(scene) ? scene : 'full';
  let serial = 1;
  // A text that breaks while it is typed: the page had a state it could read before.
  if (named === 'broken' && asked.get('first') !== 'yes') {
    send({ type: 'answer', serial: serial++, answer: answerOf('full') });
  }
  send({ type: 'answer', serial, answer: answerOf(named) });
  const cursor = Number(asked.get('cursor') ?? '');
  if (Number.isInteger(cursor) && cursor >= 1) {
    send({ type: 'cursor', line: cursor });
  }
}

const api = {
  postMessage(raw: unknown): void {
    const message = fromPyprojectPage(raw);
    if (message === undefined) {
      did.push(`ignored ${JSON.stringify(raw)}`);
      return;
    }
    if (message.type === 'ready') {
      setTimeout(() => play(asked.get('scene') ?? asked.get('state') ?? 'full'), 0);
      return;
    }
    did.push(JSON.stringify(message));
    if (message.type === 'open') {
      // As in the editor: the cursor goes to the line, and the page hears where it is.
      send({ type: 'cursor', line: message.line });
    }
  },
  getState: (): unknown => kept,
  setState: (value: unknown): void => {
    kept = value;
  },
};

Object.assign(window, { acquireVsCodeApi: () => api, harness: { send, did, play } });
