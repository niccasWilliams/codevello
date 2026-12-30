// The world in the page of the workbench: the frame it stands in, and whether it stands
// there at all. The script that draws it is not part of the page. It is fetched from the
// extension's own folder the first time somebody chooses the world, under the policy the
// page already has, and where the window cannot draw it or its colours could not keep to
// the theme, a few calm words stand in its place with the way back to the works.

import type { Part, WorksModel } from '../../shared/mapWorks';
import type { WorksLayout } from '../../shared/mapWorksLayout';
import { button, h, icon } from '../../webview/dom';
import { HOOK, type MakeWorld, type World } from '../world/contract';
import type { Extra, Marked, SceneHost } from './scene';

export interface WorldFrameHost extends SceneHost {
  /** Back to the works. */
  works(): void;
}

/** The script of this page, read while it runs: where it came from, and what lets a script in. */
const page = typeof document !== 'undefined' && document.currentScript instanceof HTMLScriptElement ? document.currentScript : undefined;
const origin = page === undefined ? undefined : { src: page.src, nonce: page.nonce };

function hooked(): MakeWorld | undefined {
  const made: unknown = (globalThis as Record<string, unknown>)[HOOK];
  return typeof made === 'function' ? (made as MakeWorld) : undefined;
}

let loading: Promise<MakeWorld> | undefined;

/** Fetches the script of the world, once. It lies beside the script of the page. */
function load(): Promise<MakeWorld> {
  const known = hooked();
  if (known !== undefined) {
    return Promise.resolve(known);
  }
  loading ??= new Promise<MakeWorld>((done, failed) => {
    if (origin === undefined || origin.src === '') {
      failed(new Error('the page does not know where it came from'));
      return;
    }
    const script = document.createElement('script');
    // The policy of the page lets a script in by this number and by nothing else.
    script.nonce = origin.nonce;
    script.src = new URL('world.js', origin.src).toString();
    script.addEventListener('load', () => {
      const made = hooked();
      if (made === undefined) {
        failed(new Error('the script of the world left nothing behind'));
      } else {
        done(made);
      }
    });
    script.addEventListener('error', () => failed(new Error('the script of the world could not be read')));
    document.head.append(script);
  }).catch((error: unknown) => {
    // Asked again, it is tried again.
    loading = undefined;
    throw error;
  });
  return loading;
}

/** Whether this window can draw in three dimensions at all. Asking costs nothing that stays. */
function canDraw(): boolean {
  try {
    const context = document.createElement('canvas').getContext('webgl2');
    context?.getExtension('WEBGL_lose_context')?.loseContext();
    return context !== null;
  } catch {
    return false;
  }
}

/** A theme of high contrast, of the editor or of the system: every colour there is the theme's own. */
function highContrast(): boolean {
  return document.body.classList.contains('vscode-high-contrast') || window.matchMedia('(forced-colors: active)').matches;
}

type Why = 'contrast' | 'webgl' | 'lost' | 'load';

const WHY: Readonly<Record<Why, string>> = {
  contrast: 'The world is not drawn in a theme of high contrast: its colours could not keep to the theme. The works show the same.',
  webgl: 'This window cannot draw in three dimensions, so the world is not shown. The works show the same.',
  lost: 'The graphics system took the picture away and did not give it back. The works show the same.',
  load: 'The world could not be loaded. The works show the same.',
};

const px = (value: number): string => `${Math.round(value)}px`;

export class WorldFrame {
  readonly element = h('div', { class: 'world-frame' });
  private world: World | undefined;
  private why: Why | undefined;
  private drawn: { readonly model: WorksModel; readonly laid: WorksLayout; readonly extra: (part: Part) => Extra; readonly said: string } | undefined;
  private marked: Marked | undefined;
  /** Counts the times the frame was let go: what was asked for before is not put into it after. */
  private turn = 0;
  private watching = false;
  private readonly themes = new MutationObserver(() => this.themed());
  private readonly rooms = new ResizeObserver(() => this.roomed());
  private readonly roomed = (): void => {
    const room = this.room();
    if (room !== undefined) {
      this.element.style.setProperty('height', px(room));
    }
  };

  constructor(private readonly host: WorldFrameHost) {}

  /** Whether the world itself is in the frame, and not words in its place. */
  get isShown(): boolean {
    return this.world !== undefined;
  }

  /**
   * How high the frame may be: what is left of the window below where it starts, so that the
   * page around it need not be scrolled, as for the works.
   */
  private room(): number | undefined {
    const panel = this.element.closest<HTMLElement>('.wb-panel');
    if (!this.element.isConnected) {
      return undefined;
    }
    if (panel === null) {
      return Math.max(320, window.innerHeight - 200);
    }
    const [at, outer] = [this.element.getBoundingClientRect(), panel.getBoundingClientRect()];
    const block = this.element.closest<HTMLElement>('.map-picture')?.getBoundingClientRect();
    const below = block === undefined ? 0 : Math.max(0, block.bottom - at.bottom);
    return Math.max(320, Math.floor(panel.clientHeight - (at.top - outer.top + panel.scrollTop) - below - 14));
  }

  private watch(): void {
    this.roomed();
    // The room changes with the window, and with what stands below the picture: its legend
    // may take a line more. The frame is put into the page anew whenever the map is, so what
    // is watched is looked up each time.
    this.rooms.disconnect();
    for (const beside of [this.element.closest<HTMLElement>('.wb-panel'), this.element.closest<HTMLElement>('.map-picture')?.querySelector<HTMLElement>('.map-foot')]) {
      if (beside !== null && beside !== undefined) {
        this.rooms.observe(beside);
      }
    }
    if (this.watching) {
      return;
    }
    this.watching = true;
    this.themes.observe(document.body, { attributes: true, attributeFilter: ['class'] });
    window.addEventListener('resize', this.roomed);
  }

  /** The works to show as a world. The frame has to stand in the page by now. */
  draw(model: WorksModel, laid: WorksLayout, extra: (part: Part) => Extra, said: string): void {
    this.drawn = { model, laid, extra, said };
    this.watch();
    this.open();
    this.world?.draw(model, laid, extra, said);
  }

  private open(): void {
    if (this.world !== undefined) {
      return;
    }
    if (highContrast()) {
      return this.say('contrast');
    }
    if (!canDraw()) {
      return this.say('webgl');
    }
    if (this.element.dataset['state'] === 'loading') {
      return;
    }
    this.why = undefined;
    this.element.dataset['state'] = 'loading';
    this.element.replaceChildren(h('p', { class: 'muted world-wait', role: 'status' }, 'Building the world\u2026'));
    const turn = this.turn;
    load().then(
      (make) => {
        if (turn !== this.turn || this.element.dataset['state'] !== 'loading') {
          return;
        }
        try {
          this.world = make({ pick: (id) => this.host.pick(id), fold: (key) => this.host.fold(key), enter: (id) => this.host.enter(id), search: () => this.host.search(), refit: () => this.host.refit(), failed: () => this.say('lost') });
        } catch {
          return this.say('webgl');
        }
        this.element.dataset['state'] = 'shown';
        this.element.replaceChildren(this.world.element);
        if (this.drawn !== undefined) {
          this.world.draw(this.drawn.model, this.drawn.laid, this.drawn.extra, this.drawn.said);
        }
        if (this.marked !== undefined) {
          this.world.mark(this.marked);
        }
      },
      () => {
        if (turn === this.turn) {
          this.say('load');
        }
      },
    );
  }

  /** Words in place of the world, and the way to the works. */
  private say(why: Why): void {
    this.world?.dispose();
    this.world = undefined;
    this.why = why;
    this.element.dataset['state'] = 'none';
    this.element.dataset['why'] = why;
    const again = (): void => {
      this.why = undefined;
      delete this.element.dataset['state'];
      this.open();
    };
    this.element.replaceChildren(
      h(
        'div',
        { class: 'world-hint', role: 'note' },
        icon('info'),
        h('p', {}, WHY[why]),
        h('div', { class: 'world-ways' }, button('Show the Works', { class: 'secondary' }, () => this.host.works()), (why === 'lost' || why === 'load') && button(why === 'lost' ? 'Draw Again' : 'Try Again', { class: 'quiet' }, again)),
      ),
    );
  }

  /** The editor has other colours: day or night, or a theme the world is not drawn in. */
  private themed(): void {
    const contrast = highContrast();
    if (contrast && this.why !== 'contrast') {
      this.say('contrast');
    } else if (!contrast && this.why === 'contrast') {
      this.why = undefined;
      delete this.element.dataset['state'];
      this.open();
    } else {
      this.world?.look();
    }
  }

  mark(marked: Marked): void {
    this.marked = marked;
    this.world?.mark(marked);
  }

  reveal(id: string): void {
    this.world?.reveal(id);
  }

  zoomBy(factor: number): void {
    this.world?.zoomBy(factor);
  }

  turnBy(angle: number): void {
    this.world?.turnBy(angle);
  }

  fit(): void {
    this.world?.fit();
  }

  focus(): void {
    (this.world?.element ?? this.element.querySelector<HTMLElement>('button'))?.focus({ preventScroll: true });
  }

  /** Nobody looks at the world any more: everything it holds is given back. */
  release(): void {
    this.turn += 1;
    this.world?.dispose();
    this.world = undefined;
    this.why = undefined;
    this.watching = false;
    this.themes.disconnect();
    this.rooms.disconnect();
    window.removeEventListener('resize', this.roomed);
    delete this.element.dataset['state'];
    delete this.element.dataset['why'];
    this.element.replaceChildren();
  }
}
