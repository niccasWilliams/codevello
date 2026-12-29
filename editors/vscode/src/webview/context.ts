// What the context window of the model holds: the small ring beside the prompt, and the
// account behind it. Three things can be true and each is said as it is: the provider
// counted, the program estimated, or nobody knows how long the window is.

import type { ContextPart } from '../agent/protocol';
import { share, tokens } from '../shared/format';
import type { ContextAnswer, Frame } from '../shared/model';
import { usageShown } from '../shared/usage';
import { button, h, worded } from './dom';

const SVG = 'http://www.w3.org/2000/svg';
const RADIUS = 5.5;
const AROUND = 2 * Math.PI * RADIUS;

/** A ring that fills with the window. Where the length of the window is unknown it stays open. */
export function ring(part: number | undefined): SVGSVGElement {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('class', 'ring');
  svg.setAttribute('aria-hidden', 'true');
  const circle = (name: string): SVGCircleElement => {
    const element = document.createElementNS(SVG, 'circle');
    element.setAttribute('cx', '8');
    element.setAttribute('cy', '8');
    element.setAttribute('r', String(RADIUS));
    element.setAttribute('fill', 'none');
    element.setAttribute('stroke-width', '2');
    element.setAttribute('class', name);
    svg.appendChild(element);
    return element;
  };
  const track = circle('ring-track');
  if (part === undefined) {
    track.setAttribute('stroke-dasharray', '2 2.3');
    return svg;
  }
  const used = circle('ring-used');
  // The smallest share still shows, as a point.
  const length = Math.max(part > 0 ? 1.2 : 0, part * AROUND);
  used.setAttribute('stroke-dasharray', `${length} ${AROUND}`);
  used.setAttribute('transform', 'rotate(-90 8 8)');
  return svg;
}

function meter(part: number, whole: number): HTMLElement {
  const bar = h('span', { class: 'meter', 'aria-hidden': 'true' }, h('span', { class: 'meter-part' }));
  (bar.firstElementChild as HTMLElement).style.width = `${whole > 0 && part > 0 ? Math.max(2, Math.min(100, (part / whole) * 100)) : 0}%`;
  return bar;
}

function whole(bar: HTMLElement, level: string): HTMLElement {
  bar.classList.add('whole', level);
  return bar;
}

function row(label: string, times: number, part: number, whole: number, strong = false): HTMLElement {
  return h(
    'div',
    { class: strong ? 'context-row group' : 'context-row' },
    h('span', { class: 'context-label', title: label }, label, times > 1 && h('span', { class: 'muted' }, ` \u00d7${times}`)),
    meter(part, whole),
    h('span', { class: 'context-share' }, share(part, whole)),
  );
}

function group(title: string, parts: readonly ContextPart[], whole: number): HTMLElement[] {
  if (parts.length === 0) {
    return [];
  }
  const sum = parts.reduce((total, part) => total + part.tokens, 0);
  const sorted = [...parts].sort((a, b) => b.tokens - a.tokens);
  return [row(title, 1, sum, whole, true), ...sorted.map((part) => row(part.label, part.count, part.tokens, whole))];
}

const SOURCE: Readonly<Record<string, string>> = {
  server: 'reported by the connection',
  configured: 'set for the connection',
  known_model: 'known for this model',
};

/** The way to set the length of the window, and how that stands. */
export interface WindowField {
  readonly set: (tokens: number | null) => void;
  readonly saving: boolean;
  readonly error: string | undefined;
}

/** The fewest tokens the program takes as the length of a window. */
const SHORTEST_WINDOW = 1000;

/**
 * The length of the window, to be set where it is shown. It is saved with the connection,
 * so it holds for every chat that uses it; what the connection says itself comes back
 * with one press.
 */
function windowField(window: number | undefined, source: string, field: WindowField): HTMLElement {
  const input = h('input', { type: 'number', min: String(SHORTEST_WINDOW), step: '1000', inputmode: 'numeric', placeholder: 'e.g. 128000', 'aria-label': 'Length of the context window in tokens', value: window === undefined ? '' : String(window) });
  const wanted = (): number | undefined => {
    const tokens = Number(input.value);
    return Number.isSafeInteger(tokens) && tokens >= SHORTEST_WINDOW ? tokens : undefined;
  };
  const save = button('Save', { class: 'quiet small', disabled: true }, () => {
    const tokens = wanted();
    if (tokens !== undefined) {
      field.set(tokens);
    }
  });
  const enable = (): void => {
    save.disabled = field.saving || wanted() === undefined || wanted() === window;
  };
  input.addEventListener('input', enable);
  input.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !save.disabled) {
      event.preventDefault();
      save.click();
    }
  });
  const own = source === 'configured' && button('Use its own', { class: 'link', disabled: field.saving, title: 'Goes back to what the connection or the program knows of the model' }, () => field.set(null));
  return h(
    'div',
    { class: 'window-field' },
    h('label', { class: 'window-line' }, h('span', { class: 'window-label' }, 'Length'), input, h('span', { class: 'muted' }, 'tokens'), save),
    h('p', { class: 'context-note' }, field.saving ? 'Saving\u2026' : window === undefined ? 'Nobody says how long it is. Set it, and the share is shown.' : `Now ${SOURCE[source] ?? 'as far as known'}.`, ' ', own),
    field.error !== undefined && h('p', { class: 'context-error', role: 'alert' }, ...worded(field.error)),
  );
}

/** The account of the window, or why there is none. */
export function contextBody(
  frame: Frame,
  answer: ContextAnswer | 'loading' | undefined,
  compact: () => void,
  connection: () => void,
  field?: WindowField,
): (HTMLElement | false)[] {
  const usage = frame.usage === undefined ? undefined : usageShown(frame.usage);
  const report = typeof answer === 'object' && 'report' in answer ? answer.report : undefined;
  const window = report?.window ?? (frame.usage !== undefined && frame.usage.size > 0 ? frame.usage.size : undefined);
  const measured = report?.reported;
  const used = measured ?? report?.estimated ?? frame.usage?.used ?? 0;
  const about = report === undefined ? frame.usage?.estimated === true : measured === undefined;
  const amount = `${about ? 'About ' : ''}${tokens(used)}${window === undefined ? ' tokens' : ` of ${tokens(window)} tokens`}`;
  const cached = frame.usage?.cached;
  // Said as it is: counted, estimated, or a window nobody knows the length of.
  const how = about ? 'Estimated: the provider has not counted this state of the conversation yet.' : 'Counted by the provider for the last request.';
  const cache = !about && cached !== undefined && cached > 0 && ` ${tokens(cached)} of it came from its cache, which costs less.`;
  const head = h(
    'div',
    { class: 'context-head' },
    h('h3', {}, 'Context window'),
    h(
      'p',
      { class: 'context-amount', title: window !== undefined && report !== undefined ? `The window of ${report.model} is ${window.toLocaleString('en-US')} tokens, ${SOURCE[report.windowSource] ?? 'as far as known'}.` : undefined },
      h('strong', {}, amount),
      window !== undefined && h('span', { class: `context-percent ${usage?.level ?? 'calm'}` }, `${about ? '~' : ''}${share(used, window)}`),
    ),
    window !== undefined && whole(meter(used, window), usage?.level ?? 'calm'),
    h('p', { class: 'context-note' }, how, cache),
    window === undefined &&
      !(frame.canSetWindow === true && field !== undefined && report !== undefined) &&
      h(
        'p',
        { class: 'context-note' },
        'The connection does not say how large the window of this model is, so there is no share to show. ',
        frame.canSetUp && button('Set it in the connection', { class: 'link' }, connection),
      ),
    frame.canSetWindow === true && field !== undefined && report !== undefined && windowField(window, report.windowSource, field),
  );
  const parts = report?.parts ?? [];
  const sent = parts.reduce((total, part) => total + part.tokens, 0);
  const list =
    report === undefined
      ? h(
          'p',
          { class: typeof answer === 'object' ? 'context-error' : 'context-note', role: 'status' },
          answer === 'loading'
            ? 'Reading what takes the room\u2026'
            : answer === undefined
              ? 'This version of the codevello program does not say what takes the room.'
              : 'error' in answer
                ? `What takes the room could not be read: ${answer.error}`
                : '',
        )
      : h(
          'div',
          { class: 'context-parts', role: 'group', 'aria-label': 'What takes the room, as shares of what is sent' },
          ...group('With every message', parts.filter((part) => part.group === 'fixed'), sent),
          ...group('Conversation', parts.filter((part) => part.group === 'conversation'), sent),
        );
  const action =
    frame.canCompact &&
    h(
      'div',
      { class: 'context-action' },
      button('Compact conversation', { class: usage !== undefined && usage.level !== 'calm' ? 'primary' : 'secondary', disabled: frame.running }, compact),
      h('p', { class: 'context-note' }, frame.running ? 'Possible once this answer is done.' : 'Sums up the older part to make room. What was said stays readable here.'),
    );
  return [head, list, action];
}
