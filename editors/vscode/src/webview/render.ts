// Draws Markdown trees and untrusted text as elements.

import { type Block, type Inline, parse } from '../shared/markdown';
import { segments } from '../shared/untrusted';
import { add, button, h, icon } from './dom';

function inlines(children: readonly Inline[]): Node[] {
  return children.map((node): Node => {
    switch (node.t) {
      case 'text':
        return document.createTextNode(node.text);
      case 'code':
        return h('code', {}, node.text);
      case 'break':
        return h('br');
      case 'link': {
        // The address was checked by the reader; the page's policy allows no other use of it.
        const link = h('a', { href: node.href, title: node.href, rel: 'noreferrer noopener' });
        add(link, inlines(node.children));
        return link;
      }
      default: {
        const tag = node.t === 'strong' ? 'strong' : node.t === 'em' ? 'em' : 'del';
        const element = h(tag);
        add(element, inlines(node.children));
        return element;
      }
    }
  });
}

function codeBlock(lang: string, text: string): HTMLElement {
  const copy = button('Copy', { class: 'ghost small' }, () => {
    // Read where it is shown: a block that is still being written has grown since.
    const shown = copy.closest('.code')?.querySelector('pre > code')?.textContent ?? text;
    void navigator.clipboard.writeText(shown).then(() => {
      copy.textContent = 'Copied';
      setTimeout(() => (copy.textContent = 'Copy'), 1500);
    });
  });
  return h(
    'div',
    { class: 'code' },
    h('div', { class: 'code-head' }, h('span', {}, lang === '' ? 'text' : lang), copy),
    h('pre', { tabindex: '0' }, h('code', {}, text)),
  );
}

function block(node: Block): Node {
  switch (node.t) {
    case 'paragraph': {
      const paragraph = h('p');
      add(paragraph, inlines(node.children));
      return paragraph;
    }
    case 'heading': {
      // Answers are part of a sidebar, not a document: headings stay small.
      const heading = h(node.level <= 2 ? 'h3' : 'h4');
      add(heading, inlines(node.children));
      return heading;
    }
    case 'code':
      return codeBlock(node.lang, node.text);
    case 'rule':
      return h('hr');
    case 'quote': {
      const quote = h('blockquote');
      add(quote, node.children.map(block));
      return quote;
    }
    case 'list': {
      const element = h(node.ordered ? 'ol' : 'ul');
      if (node.ordered && node.start !== 1) {
        element.setAttribute('start', String(node.start));
      }
      for (const item of node.items) {
        const entry = h('li');
        add(entry, item.map(block));
        element.appendChild(entry);
      }
      return element;
    }
    case 'table': {
      const row = (cells: readonly (readonly Inline[])[], tag: 'th' | 'td'): HTMLElement => {
        const element = h('tr');
        for (const cell of cells) {
          const data = h(tag);
          add(data, inlines(cell));
          element.appendChild(data);
        }
        return element;
      };
      const body = h('tbody');
      add(body, node.rows.map((cells) => row(cells, 'td')));
      return h('div', { class: 'table' }, h('table', {}, h('thead', {}, row(node.head, 'th')), body));
    }
  }
}

export function markdown(source: string): DocumentFragment {
  const fragment = document.createDocumentFragment();
  add(fragment, parse(source).map(block));
  return fragment;
}

/**
 * Brings `old` to what `fresh` shows, keeping every node of it that can stay: one that is
 * equal, a text of which only the end changed, an element whose children can be brought
 * along the same way. What is selected in the part that stays, stays selected. Says no
 * if `old` is something else altogether and has to be replaced.
 */
export function grown(old: Node, fresh: Node): boolean {
  if (old instanceof Text && fresh instanceof Text) {
    let same = 0;
    while (same < old.data.length && old.data[same] === fresh.data[same]) {
      same += 1;
    }
    old.replaceData(same, old.data.length - same, fresh.data.slice(same));
    return true;
  }
  if (!(old instanceof Element) || !(fresh instanceof Element) || !old.cloneNode(false).isEqualNode(fresh.cloneNode(false))) {
    return false;
  }
  const [had, wanted] = [[...old.childNodes], [...fresh.childNodes]];
  wanted.forEach((want, at) => {
    const have = had[at];
    if (have === undefined) {
      old.appendChild(want);
    } else if (!have.isEqualNode(want) && !grown(have, want)) {
      old.replaceChild(want, have);
    }
  });
  had.slice(wanted.length).forEach((left) => left.remove());
  return true;
}

/**
 * Markdown that grows, as an answer does while it is written. Every block that reads the
 * same as before keeps its elements, and the block that is being written is added to
 * where it stands. So text that is selected stays selected, a button can be pressed, and
 * a long answer costs no more per piece than its last block.
 */
export class Prose {
  private drawn: string[] = [];

  constructor(readonly element: HTMLElement) {}

  update(source: string): void {
    const blocks = parse(source);
    const read = blocks.map((node) => JSON.stringify(node));
    let same = 0;
    while (same < read.length && same < this.drawn.length && read[same] === this.drawn[same]) {
      same += 1;
    }
    const writing = this.element.childNodes[same];
    const next = blocks[same];
    if (writing !== undefined && next !== undefined && grown(writing, block(next))) {
      same += 1;
    }
    while (this.element.childNodes.length > same) {
      this.element.lastChild?.remove();
    }
    add(this.element, blocks.slice(same).map(block));
    this.drawn = read;
  }
}

/**
 * Text the user is about to decide on, drawn exactly: characters that would hide or
 * reorder it are spelled out and marked.
 */
export function exact(text: string): DocumentFragment {
  const fragment = document.createDocumentFragment();
  for (const segment of segments(text)) {
    fragment.appendChild(
      segment.hidden
        ? h('span', { class: 'hidden-char', title: 'A character that would not be visible' }, segment.text)
        : document.createTextNode(segment.text),
    );
  }
  return fragment;
}

export function duration(ms: number): string {
  if (ms < 1000) {
    return `${Math.round(ms)} ms`;
  }
  return ms < 60_000 ? `${(ms / 1000).toFixed(1)} s` : `${Math.floor(ms / 60_000)} min ${Math.round((ms % 60_000) / 1000)} s`;
}

export { icon };
