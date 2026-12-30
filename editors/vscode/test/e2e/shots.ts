// The editor's window during a run, reached by the launcher over the editor's debugging
// port when the suite asks: a picture of it, a press of the pointer or of a key in the
// chat view, or a look at what the view shows. A test does through this only what cannot
// be done through the extension, which is whatever depends on the page itself.

import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { handOver } from './handOver';

interface Target {
  readonly type: string;
  readonly url: string;
  readonly webSocketDebuggerUrl?: string;
}

interface Session {
  send(method: string, params?: Record<string, unknown>): Promise<Record<string, unknown>>;
  close(): void;
}

const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

async function connect(port: number, what: string, wanted: (target: Target) => boolean): Promise<Session & { url: string }> {
  const listed = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()) as Target[];
  const target = listed.find(wanted);
  if (target?.webSocketDebuggerUrl === undefined) {
    throw new Error(`${what} is not listed`);
  }
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  const waiting = new Map<number, { done(result: Record<string, unknown>): void; failed(error: Error): void }>();
  let next = 1;
  socket.addEventListener('message', (event) => {
    const answer = JSON.parse(String(event.data)) as { id?: number; result?: Record<string, unknown>; error?: { message?: string } };
    const asked = answer.id === undefined ? undefined : waiting.get(answer.id);
    if (asked !== undefined && answer.id !== undefined) {
      waiting.delete(answer.id);
      if (answer.error === undefined) {
        asked.done(answer.result ?? {});
      } else {
        asked.failed(new Error(answer.error.message ?? 'the editor refused'));
      }
    }
  });
  await new Promise<void>((done, failed) => {
    socket.addEventListener('open', () => done());
    socket.addEventListener('error', () => failed(new Error('the debugging port refused')));
  });
  return {
    url: target.url,
    send: (method, params = {}) =>
      new Promise((done, failed) => {
        const id = next++;
        waiting.set(id, { done, failed });
        socket.send(JSON.stringify({ id, method, params }));
      }),
    close: () => socket.close(),
  };
}

const theWindow = (port: number): ReturnType<typeof connect> =>
  connect(port, 'the editor window', (target) => target.type === 'page' && target.url.includes('workbench'));

/** The pages of the extension: the chat in the side bar, the settings and the workbench in a tab. */
type Place = 'chat' | 'settings' | 'workbench' | 'pyproject';
/** What only the page of each has, to tell them apart when both are open. */
const MARK: Readonly<Record<Place, string>> = { chat: '.scroller', settings: '.settings', workbench: '.wb', pyproject: '.pyproject' };

async function theView(port: number, place: Place = 'chat'): Promise<Awaited<ReturnType<typeof connect>>> {
  const listed = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()) as Target[];
  const pages = listed.filter((target) => target.type === 'iframe' && target.url.startsWith('vscode-webview://'));
  for (const candidate of pages) {
    const session = await connect(port, 'a page of the extension', (target) => target.webSocketDebuggerUrl === candidate.webSocketDebuggerUrl);
    const found = await evaluate(session, `document.getElementById('active-frame')?.contentDocument?.querySelector(${JSON.stringify(MARK[place])}) != null`).catch(() => false);
    if (found === true) {
      return session;
    }
    session.close();
  }
  throw new Error(`the ${place} page is not open`);
}

/** A size to take a picture at, in the editor's own units, and how many pixels each one gets. */
interface Size {
  readonly width: number;
  readonly height: number;
  readonly scale: number;
  readonly withoutTitle?: boolean;
  /** How wide the side bar is to be. */
  readonly sideBar?: number;
  /**
   * Something to read in the page of the workbench while the window has this size, kept as
   * text beside the picture: a measure of what the picture shows.
   */
  readonly say?: string;
}

/**
 * Drags the edge of the side bar until it is `width` wide. The editor gives it a quarter
 * of a narrow window when it starts, and how wide the window of a run starts depends on
 * the screen it runs on.
 */
async function sideBarTo(window: Session, width: number): Promise<void> {
  const box = (await evaluate(
    window,
    "(() => { const box = document.querySelector('.part.sidebar').getBoundingClientRect(); return { left: box.left, right: box.right, y: box.top + box.height / 2 }; })()",
  )) as { left: number; right: number; y: number };
  const held = { y: box.y, button: 'left', buttons: 1 };
  await window.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: box.right, y: box.y });
  await window.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: box.right, ...held, clickCount: 1 });
  for (const x of [(box.right + box.left + width) / 2, box.left + width]) {
    await pause(HOLD_MS);
    await window.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, ...held });
  }
  await window.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: box.left + width, ...held, clickCount: 1 });
  // Away from the edge, which is lit while the pointer rests on it.
  await window.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: box.left + width + 240, y: box.y });
  await pause(900);
}

/**
 * What `expression` yields in the workbench while the window is as large as a picture of
 * `size` is taken at: how a page is laid out depends on the room it has, and how large the
 * window of a run is depends on the screen it runs on.
 */
async function measure(port: number, size: Size, expression: string): Promise<unknown> {
  const window = await theWindow(port);
  try {
    await window.send('Emulation.setDeviceMetricsOverride', { width: size.width, height: size.height, deviceScaleFactor: size.scale, mobile: false });
    await pause(1200);
    if (size.sideBar !== undefined) {
      await sideBarTo(window, size.sideBar);
    }
    try {
      return await read(port, expression, 'workbench');
    } finally {
      await window.send('Emulation.clearDeviceMetricsOverride');
    }
  } finally {
    window.close();
  }
}

async function picture(port: number, size: Size | undefined): Promise<{ png: Buffer; said?: unknown }> {
  const window = await theWindow(port);
  try {
    if (size !== undefined) {
      await window.send('Emulation.setDeviceMetricsOverride', { width: size.width, height: size.height, deviceScaleFactor: size.scale, mobile: false });
      // The editor lays itself out again for the new size.
      await pause(1200);
      if (size.sideBar !== undefined) {
        await sideBarTo(window, size.sideBar);
      }
    }
    const taken = await window.send('Page.captureScreenshot', { format: 'png', ...(size?.withoutTitle === true ? { clip: await belowTheTitle(window, size) } : {}) });
    const said = size?.say === undefined ? undefined : await read(port, size.say, 'workbench').catch((error: unknown) => String(error));
    if (size !== undefined) {
      await window.send('Emulation.clearDeviceMetricsOverride');
    }
    return { png: Buffer.from(typeof taken['data'] === 'string' ? taken['data'] : '', 'base64'), ...(said === undefined ? {} : { said }) };
  } finally {
    window.close();
  }
}

/**
 * The window without its title bar, which in a test run names the run and not the project.
 */
async function belowTheTitle(window: Session, size: Size): Promise<Record<string, number>> {
  const top = Number(await evaluate(window, "document.querySelector('.part.titlebar')?.getBoundingClientRect().bottom ?? 0"));
  return { x: 0, y: top, width: size.width, height: size.height - top, scale: 1 };
}

/** Evaluates `expression` and returns its value, which has to survive being copied. */
async function evaluate(session: Session, expression: string): Promise<unknown> {
  const answer = await session.send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  const failure = answer['exceptionDetails'] as { exception?: { description?: string }; text?: string } | undefined;
  if (failure !== undefined) {
    throw new Error(failure.exception?.description ?? failure.text ?? 'the page threw');
  }
  return (answer['result'] as { value?: unknown } | undefined)?.value;
}

/** The view's page sits in a frame of its own inside the frame the editor made for it. */
const inView = (expression: string): string =>
  `(() => { const doc = document.getElementById('active-frame').contentDocument; const win = doc.defaultView; return (${expression}); })()`;

/** What `expression` yields in the editor's own window, around the view. */
async function look(port: number, expression: string): Promise<unknown> {
  const window = await theWindow(port);
  try {
    return await evaluate(window, expression);
  } finally {
    window.close();
  }
}

/** What `expression` yields in a page of the extension, with `doc` and `win` naming it. */
async function read(port: number, expression: string, place: Place = 'chat'): Promise<unknown> {
  const view = await theView(port, place);
  try {
    return await evaluate(view, inView(expression));
  } finally {
    view.close();
  }
}

interface Point {
  readonly x: number;
  readonly y: number;
}

/** Where the middle of an element of a page of the extension is, in the editor window. */
async function locate(port: number, selector: string, place: Place): Promise<{ window: Session; at: Point }> {
  const view = await theView(port, place);
  let inside: Point | null;
  try {
    inside = (await evaluate(
      view,
      inView(`(() => { const el = doc.querySelector(${JSON.stringify(selector)}); if (el === null) { return null; }
        el.scrollIntoView({ block: 'nearest' }); const box = el.getBoundingClientRect();
        if (box.width === 0 || box.height === 0) { return null; }
        return { x: box.x + box.width / 2, y: box.y + box.height / 2 }; })()`),
    )) as Point | null;
  } finally {
    view.close();
  }
  if (inside === null) {
    throw new Error(`the view has no ${selector}`);
  }
  const window = await theWindow(port);
  const frame = (await evaluate(
    window,
    `(() => { const frames = [...document.querySelectorAll('iframe')]; const frame = frames.find((entry) => entry.src === ${JSON.stringify(view.url)}) ?? frames[0];
      if (frame === undefined) { return null; } const box = frame.getBoundingClientRect(); return { x: box.x, y: box.y }; })()`,
  )) as Point | null;
  if (frame === null) {
    window.close();
    throw new Error('the window shows no view');
  }
  return { window, at: { x: frame.x + inside.x, y: frame.y + inside.y } };
}

/** How long the pointer stays down, as a hand does: an element replaced meanwhile gets no click. */
const HOLD_MS = 80;

/** Where an element of a page of the extension has come to rest, with the window to press in. */
async function atRest(port: number, selector: string, place: Place): Promise<{ window: Session; at: Point }> {
  let { window, at } = await locate(port, selector, place);
  // A window that was just given another size still moves what is in it.
  for (let tries = 0; tries < 20; tries += 1) {
    await pause(HOLD_MS);
    const before = at;
    window.close();
    ({ window, at } = await locate(port, selector, place));
    if (Math.abs(at.x - before.x) < 1 && Math.abs(at.y - before.y) < 1) {
      break;
    }
  }
  return { window, at };
}

/** Presses the pointer on an element of a page of the extension, the way a hand does. */
async function click(port: number, selector: string, place: Place = 'chat'): Promise<void> {
  const { window, at } = await atRest(port, selector, place);
  try {
    await pressAt(window, at);
  } finally {
    window.close();
  }
}

async function pressAt(window: Session, at: Point): Promise<void> {
  const pointer = { ...at, button: 'left', clickCount: 1 };
  await window.send('Input.dispatchMouseEvent', { type: 'mouseMoved', ...at });
  await window.send('Input.dispatchMouseEvent', { type: 'mousePressed', ...pointer });
  await pause(HOLD_MS);
  await window.send('Input.dispatchMouseEvent', { type: 'mouseReleased', ...pointer });
}

/** The same for something of the editor itself, such as a row of its lists. */
async function clickWindow(port: number, selector: string): Promise<void> {
  const window = await theWindow(port);
  try {
    const where = (): Promise<Point | null> => evaluate(window, `(() => { const box = document.querySelector(${JSON.stringify(selector)})?.getBoundingClientRect(); return box === undefined ? null : { x: box.left + Math.min(box.width / 2, 60), y: box.top + box.height / 2 }; })()`) as Promise<Point | null>;
    // Something that slides in is pressed where it comes to rest.
    let [before, at] = [await where(), null as Point | null];
    for (let looks = 0; looks < 20; looks += 1) {
      await pause(HOLD_MS);
      at = await where();
      if (at !== null && before !== null && Math.abs(at.x - before.x) < 1 && Math.abs(at.y - before.y) < 1) {
        break;
      }
      before = at;
    }
    if (at === null) {
      throw new Error(`the window has no ${selector}`);
    }
    await pressAt(window, at);
  } finally {
    window.close();
  }
}

/** Where the pointer was put down and not yet let go. */
let heldAt: Point | undefined;

/**
 * Puts the pointer down on an element and leaves it there: a press takes its time, and what
 * the page does meanwhile must not cost the click. `release` lets it go at the same spot.
 */
async function hold(port: number, selector: string, place: Place): Promise<void> {
  const { window, at } = await atRest(port, selector, place);
  try {
    await window.send('Input.dispatchMouseEvent', { type: 'mouseMoved', ...at });
    await window.send('Input.dispatchMouseEvent', { type: 'mousePressed', ...at, button: 'left', clickCount: 1 });
    heldAt = at;
  } finally {
    window.close();
  }
}

async function release(port: number): Promise<void> {
  const at = heldAt;
  heldAt = undefined;
  if (at === undefined) {
    throw new Error('the pointer is not down');
  }
  const window = await theWindow(port);
  try {
    await window.send('Input.dispatchMouseEvent', { type: 'mouseReleased', ...at, button: 'left', clickCount: 1 });
  } finally {
    window.close();
  }
}

const KEYS: Readonly<Record<string, { code: string; windowsVirtualKeyCode: number }>> = {
  Escape: { code: 'Escape', windowsVirtualKeyCode: 27 },
  Enter: { code: 'Enter', windowsVirtualKeyCode: 13 },
  Tab: { code: 'Tab', windowsVirtualKeyCode: 9 },
  ArrowDown: { code: 'ArrowDown', windowsVirtualKeyCode: 40 },
  ArrowUp: { code: 'ArrowUp', windowsVirtualKeyCode: 38 },
  ArrowRight: { code: 'ArrowRight', windowsVirtualKeyCode: 39 },
  End: { code: 'End', windowsVirtualKeyCode: 35 },
  ...Object.fromEntries(Array.from({ length: 9 }, (_, index) => [String(index + 1), { code: `Digit${index + 1}`, windowsVirtualKeyCode: 49 + index }])),
};

/** Types text where the focus is, the way a keyboard does. */
async function write(port: number, text: string): Promise<void> {
  const window = await theWindow(port);
  try {
    await window.send('Input.insertText', { text });
  } finally {
    window.close();
  }
}

/** Presses a key where the focus is. */
async function press(port: number, key: string): Promise<void> {
  const known = KEYS[key];
  if (known === undefined) {
    throw new Error(`no such key: ${key}`);
  }
  const window = await theWindow(port);
  try {
    // A key that writes something says so, as a keyboard does: a button takes Enter only then.
    const text = key === 'Enter' ? '\r' : /^\d$/.test(key) ? key : undefined;
    await window.send('Input.dispatchKeyEvent', text === undefined ? { type: 'rawKeyDown', key, ...known } : { type: 'keyDown', key, text, ...known });
    await window.send('Input.dispatchKeyEvent', { type: 'keyUp', key, ...known });
  } finally {
    window.close();
  }
}

/**
 * Serves the suite's requests until stopped. Each is a file `name.kind` with what is
 * asked in it; the answer is `name.done`, and a picture is kept in `pictures` if there is
 * such a folder to keep it in.
 */
export function serve(dir: string, port: number, pictures: string | undefined): () => void {
  mkdirSync(dir, { recursive: true });
  if (pictures !== undefined) {
    mkdirSync(pictures, { recursive: true });
  }
  const answer = async (name: string, kind: string, asked: string): Promise<unknown> => {
    switch (kind) {
      case 'picture':
        if (pictures !== undefined) {
          const taken = await picture(port, asked === '' ? undefined : (JSON.parse(asked) as Size));
          writeFileSync(join(pictures, `${name}.png`), taken.png);
          if (taken.said !== undefined) {
            writeFileSync(join(pictures, `${name}.txt`), `${typeof taken.said === 'string' ? taken.said : JSON.stringify(taken.said)}\n`);
          }
        }
        return null;
      case 'click':
        return click(port, asked).then(() => null);
      case 'clickWindow':
        return clickWindow(port, asked).then(() => null);
      case 'clickSettings':
        return click(port, asked, 'settings').then(() => null);
      case 'readSettings':
        return read(port, asked, 'settings');
      case 'clickWorkbench':
        return click(port, asked, 'workbench').then(() => null);
      case 'readWorkbench':
        return read(port, asked, 'workbench');
      case 'measureWorkbench': {
        const { size, expression } = JSON.parse(asked) as { size: Size; expression: string };
        return measure(port, size, expression);
      }
      case 'holdWorkbench':
        return hold(port, asked, 'workbench').then(() => null);
      case 'clickPyproject':
        return click(port, asked, 'pyproject').then(() => null);
      case 'readPyproject':
        return read(port, asked, 'pyproject');
      case 'release':
        return release(port).then(() => null);
      case 'press':
        return press(port, asked).then(() => null);
      case 'write':
        return write(port, asked).then(() => null);
      case 'read':
        return read(port, asked);
      case 'look':
        return look(port, asked);
      default:
        throw new Error(`no such request: ${kind}`);
    }
  };
  let busy = false;
  const timer = setInterval(() => {
    const request = readdirSync(dir).find((file) => /\.(picture|click|clickWindow|clickSettings|clickWorkbench|holdWorkbench|clickPyproject|release|press|write|read|readSettings|readWorkbench|measureWorkbench|readPyproject|look)$/.test(file));
    if (busy || request === undefined) {
      return;
    }
    busy = true;
    const cut = request.lastIndexOf('.');
    const name = request.slice(0, cut);
    answer(name, request.slice(cut + 1), readFileSync(join(dir, request), 'utf8'))
      .then((value) => ({ value: value ?? null }))
      .catch((error: unknown) => ({ error: String(error) }))
      .then((result) => {
        handOver(join(dir, `${name}.done`), JSON.stringify(result));
        if (existsSync(join(dir, request))) {
          rmSync(join(dir, request));
        }
        busy = false;
      })
      .catch(() => (busy = false));
  }, 50);
  return () => clearInterval(timer);
}
