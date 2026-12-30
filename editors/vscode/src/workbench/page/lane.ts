// Draws the picture of one branch: the line of the branch new work starts from, where this
// one left it, how far each went since, and where the branch is here (a dot) and on the
// server (a ring). Every length and word comes from `laneOf`; nothing is decided here.

import { LANE, type Lane } from '../../shared/branchLane';
import { h } from '../../webview/dom';

const SVG = 'http://www.w3.org/2000/svg';

function shape(name: string, kind: string, attributes: Readonly<Record<string, string | number>>): SVGElement {
  const element = document.createElementNS(SVG, name);
  element.setAttribute('class', kind);
  for (const [key, value] of Object.entries(attributes)) {
    element.setAttribute(key, String(value));
  }
  return element;
}

function words(text: string, x: number, y: number): SVGElement {
  const element = shape('text', 'lane-words', { x, y });
  element.textContent = text;
  return element;
}

/** The dot of "here" and the ring of "on the server", as they stand in the pictures. */
export function laneLegend(asked: boolean): HTMLElement {
  const sign = (kind: 'here' | 'server'): SVGElement => {
    const svg = shape('svg', 'lane-sign', { viewBox: '0 0 16 16', 'aria-hidden': 'true' });
    svg.append(kind === 'here' ? shape('circle', 'lane-here', { cx: 8, cy: 8, r: 4 }) : shape('circle', 'lane-server same', { cx: 8, cy: 8, r: 6 }));
    return svg;
  };
  return h('p', { class: 'lane-legend muted' }, h('span', {}, sign('here'), 'on this machine'), h('span', {}, sign('server'), asked ? 'on the server' : 'on the server when last fetched'));
}

export function laneOfBranch(lane: Lane): SVGElement {
  const { base, own, fork, turn, width, height } = LANE;
  const svg = shape('svg', 'lane', { viewBox: `0 0 ${width} ${height}`, width, height, role: 'img', 'aria-label': lane.said });
  // The other branch: up to where this one left it, and on if it got commits since.
  svg.append(shape('line', 'lane-base', { x1: 2, y1: base, x2: fork, y2: base }));
  if (lane.baseEnd > fork) {
    svg.append(shape('line', 'lane-base since', { x1: fork, y1: base, x2: lane.baseEnd, y2: base }), shape('circle', 'lane-base-end', { cx: lane.baseEnd, cy: base, r: 2.5 }));
  }
  svg.append(shape('circle', 'lane-fork', { cx: fork, cy: base, r: 2 }));
  if (lane.leaves) {
    svg.append(shape('path', 'lane-own', { d: `M${fork} ${base}C${fork + turn / 2} ${base} ${fork + turn / 2} ${own} ${fork + turn} ${own}H${lane.tip.x}` }));
  }
  const server = lane.server;
  if (server !== undefined && server.at !== 'same' && server.at !== 'earlier') {
    // Beyond the newest commit here: a line that is not drawn through, because it is not here.
    svg.append(shape('line', 'lane-beyond', { x1: lane.tip.x, y1: lane.tip.y, x2: server.x, y2: server.y }));
  }
  if (server !== undefined) {
    svg.append(shape('circle', `lane-server ${server.at}`, { cx: server.x, cy: server.y, r: 6 }));
  }
  if (lane.here) {
    svg.append(shape('circle', 'lane-here', { cx: lane.tip.x, cy: lane.tip.y, r: 4 }));
  }
  for (const one of lane.words) {
    // A little below the line it belongs to, so that the letters sit on its middle.
    svg.append(words(one.text, one.x, one.y + 3.5));
  }
  return svg;
}
