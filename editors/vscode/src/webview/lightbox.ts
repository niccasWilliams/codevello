// A picture of the chat, larger: over the whole view, closed by Escape, a press beside it
// or its button. The picture is one of this page, never an address somebody wrote.

import { h, iconButton } from './dom';

let open: { readonly element: HTMLElement; readonly back: HTMLElement | null } | undefined;

export function closePicture(): boolean {
  if (open === undefined) {
    return false;
  }
  open.element.remove();
  const back = open.back;
  open = undefined;
  if (back?.isConnected === true) {
    back.focus();
  }
  return true;
}

export function showPicture(url: string, name: string, detail: string): void {
  closePicture();
  const image = h('img', { src: url, alt: name, class: 'lightbox-image', draggable: 'false' });
  const close = iconButton('Close (Esc)', 'cross', () => closePicture(), { class: 'lightbox-close' });
  const caption = h('div', { class: 'lightbox-caption' }, h('span', { class: 'lightbox-name' }, name), detail !== '' && h('span', { class: 'lightbox-detail' }, detail));
  const element = h('div', { class: 'lightbox', role: 'dialog', 'aria-modal': 'true', 'aria-label': `Image: ${name}` }, h('div', { class: 'lightbox-bar' }, caption, close), image);
  element.addEventListener('click', (event) => {
    if (event.target !== image && !close.contains(event.target as Node)) {
      closePicture();
    }
  });
  element.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      closePicture();
    } else if (event.key === 'Tab') {
      // The one thing to press here keeps the focus while the picture is open.
      event.preventDefault();
      close.focus();
    }
  });
  open = { element, back: document.activeElement instanceof HTMLElement ? document.activeElement : null };
  document.body.appendChild(element);
  close.focus();
}
