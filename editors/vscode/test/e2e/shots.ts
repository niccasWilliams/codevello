// Pictures of the editor window during a run, taken by the launcher over the editor's
// debugging port when the suite asks for one. Only with CODEVELLO_E2E_SHOTS set: a normal
// run opens no port.

import { existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

interface Target {
  readonly type: string;
  readonly url: string;
  readonly webSocketDebuggerUrl?: string;
}

async function capture(port: number): Promise<Buffer> {
  const listed = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()) as Target[];
  const window = listed.find((target) => target.type === 'page' && target.url.includes('workbench'));
  if (window?.webSocketDebuggerUrl === undefined) {
    throw new Error('the editor window is not listed');
  }
  const socket = new WebSocket(window.webSocketDebuggerUrl);
  try {
    return await new Promise<Buffer>((resolve, reject) => {
      socket.addEventListener('open', () => socket.send(JSON.stringify({ id: 1, method: 'Page.captureScreenshot', params: { format: 'png' } })));
      socket.addEventListener('error', () => reject(new Error('the debugging port refused')));
      socket.addEventListener('message', (event) => {
        const answer = JSON.parse(String(event.data)) as { id?: number; result?: { data?: string } };
        if (answer.id === 1) {
          resolve(Buffer.from(answer.result?.data ?? '', 'base64'));
        }
      });
    });
  } finally {
    socket.close();
  }
}

/** Serves the suite's requests until stopped. A picture that fails is skipped, not fatal. */
export function servePictures(dir: string, port: number): () => void {
  mkdirSync(dir, { recursive: true });
  let busy = false;
  const timer = setInterval(() => {
    const request = readdirSync(dir).find((file) => file.endsWith('.request'));
    if (busy || request === undefined) {
      return;
    }
    busy = true;
    capture(port)
      .then((png) => writeFileSync(join(dir, request.replace(/\.request$/, '.png')), png))
      .catch((error: unknown) => console.warn(`no picture for ${request}: ${String(error)}`))
      .finally(() => {
        if (existsSync(join(dir, request))) {
          rmSync(join(dir, request));
        }
        busy = false;
      });
  }, 200);
  return () => clearInterval(timer);
}
