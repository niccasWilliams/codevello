// The chat outside the editor: this stands where the extension host would and plays a scene,
// so the look of the chat can be worked on in a browser. Loaded before the script of the
// page, it gives the page the one object an editor would give it. Which scene, is said in
// the address: chat.html?scene=steps

import type { FromView, ToView } from '../../src/shared/messages';
import { answerTo, type Scene, SCENES, WELCOME } from './chatScenes';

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
const scene: Scene = SCENES[asked.get('scene') ?? ''] ?? WELCOME;
/** What the page asked of the host, for whoever looks at the page from outside. */
const sent: FromView[] = [];
let kept: unknown;

const send = (message: ToView): void => {
  window.dispatchEvent(new MessageEvent('message', { data: message }));
};

const api = {
  postMessage(raw: FromView): void {
    sent.push(raw);
    if (raw.type === 'ready') {
      setTimeout(() => {
        send({ type: 'reset', frame: scene.frame, items: scene.items, now: Date.now() });
        for (const step of scene.then ?? []) {
          setTimeout(() => send(step.message), step.after);
        }
      }, 0);
      return;
    }
    for (const message of answerTo(scene, raw)) {
      setTimeout(() => send(message), 0);
    }
  },
  getState: (): unknown => kept,
  setState: (value: unknown): void => {
    kept = value;
  },
};

Object.assign(window, { acquireVsCodeApi: () => api, harness: { send, sent, scene, scenes: Object.keys(SCENES) } });
