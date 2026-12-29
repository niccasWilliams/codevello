// Images and files on their way into a message: what was pasted or dropped is looked at
// by its content, an image is scaled down here, where a canvas is, and what is shown of a
// picture is asked from the host by its id.

import { fitted, imageType, type Limits, SNIFF_BYTES } from '../shared/attachments';
import { MAX_ATTACHED_CHARS } from '../shared/messages';
import { send } from './api';

/** Text is sent as text up to this size; the program cuts what the model gets itself. */
const MAX_TEXT_BYTES = 2 * 1024 * 1024;
const CHUNK = 0x8000;

export function toBase64(bytes: Uint8Array): string {
  let binary = '';
  for (let at = 0; at < bytes.length; at += CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(at, at + CHUNK));
  }
  return btoa(binary);
}

function fromBase64(data: string): Uint8Array<ArrayBuffer> {
  const binary = atob(data);
  const bytes = new Uint8Array(binary.length);
  for (let at = 0; at < binary.length; at += 1) {
    bytes[at] = binary.charCodeAt(at);
  }
  return bytes;
}

let nextId = 1;
/** A name for an image of this page that no other has: the host keeps it under it. */
function freshId(): string {
  const random = crypto.getRandomValues(new Uint32Array(2));
  return `a${nextId++}-${random[0]?.toString(36)}${random[1]?.toString(36)}`;
}

// ----- pictures that are shown -----

const urls = new Map<string, string>();
const asked = new Map<string, ((url: string | undefined) => void)[]>();

function keep(id: string, blob: Blob): string {
  const url = URL.createObjectURL(blob);
  urls.set(id, url);
  return url;
}

/**
 * The address of a picture for an `img`, once the host has said what it shows. `undefined`
 * if it is not there any more. Only ever a `blob:` of this page.
 */
export function pictureUrl(id: string): Promise<string | undefined> {
  const known = urls.get(id);
  if (known !== undefined) {
    return Promise.resolve(known);
  }
  return new Promise((resolve) => {
    const waiting = asked.get(id);
    if (waiting !== undefined) {
      waiting.push(resolve);
      return;
    }
    asked.set(id, [resolve]);
    send({ type: 'getPicture', id });
  });
}

/** The host answered. What is not an image by its content is not shown, whatever it is called. */
export function pictureTold(id: string, data: string | undefined): void {
  const waiting = asked.get(id) ?? [];
  asked.delete(id);
  let url: string | undefined;
  if (data !== undefined) {
    const bytes = fromBase64(data);
    const type = imageType(bytes.subarray(0, SNIFF_BYTES));
    url = type === undefined ? undefined : keep(id, new Blob([bytes], { type }));
  }
  waiting.forEach((resolve) => resolve(url));
}

/** Lets go of every picture but those named, when another chat is shown. */
export function keepOnly(ids: ReadonlySet<string>): void {
  for (const [id, url] of urls) {
    if (!ids.has(id)) {
      URL.revokeObjectURL(url);
      urls.delete(id);
    }
  }
}

// ----- scaling -----

function encoded(canvas: HTMLCanvasElement, type: string, quality?: number): Promise<Blob | null> {
  return new Promise((resolve) => canvas.toBlob(resolve, type, quality));
}

/**
 * The image as it is sent: no larger than models see, and within what one image may have.
 * One that is small enough already goes as it is, so nothing of it is lost. A screenshot
 * stays a PNG, where text is sharp, unless that is too large.
 */
async function scaled(source: Blob, type: string, limits: Limits['images']): Promise<{ blob: Blob; width: number; height: number } | undefined> {
  let bitmap: ImageBitmap;
  try {
    bitmap = await createImageBitmap(source);
  } catch {
    return undefined;
  }
  try {
    const { width, height } = fitted(bitmap.width, bitmap.height, limits.suggestedSide);
    const asIs = width === bitmap.width && source.size <= limits.maxBytes && limits.mimeTypes.includes(type);
    if (asIs) {
      return { blob: source, width, height };
    }
    const canvas = document.createElement('canvas');
    for (const by of [1, 0.75, 0.5]) {
      canvas.width = Math.max(1, Math.round(width * by));
      canvas.height = Math.max(1, Math.round(height * by));
      const pen = canvas.getContext('2d');
      if (pen === null) {
        return undefined;
      }
      pen.imageSmoothingQuality = 'high';
      pen.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      const tries: (readonly [string, number?])[] = type === 'image/jpeg' ? [['image/jpeg', 0.9], ['image/jpeg', 0.75]] : [['image/png'], ['image/jpeg', 0.9], ['image/jpeg', 0.75]];
      for (const [as, quality] of tries) {
        const blob = await encoded(canvas, as, quality);
        if (blob !== null && blob.size <= limits.maxBytes) {
          return { blob, width: canvas.width, height: canvas.height };
        }
      }
    }
    return undefined;
  } finally {
    bitmap.close();
  }
}

/** Attaches an image. Says `false` if the bytes are no image this page can draw. */
async function attachImage(source: Blob, name: string, type: string, limits: Limits['images']): Promise<boolean> {
  const image = await scaled(source.type === type ? source : new Blob([source], { type }), type, limits);
  if (image === undefined) {
    return false;
  }
  const id = freshId();
  keep(id, image.blob);
  const data = toBase64(new Uint8Array(await image.blob.arrayBuffer()));
  send({ type: 'attach', id, name, mimeType: image.blob.type, data, width: image.width, height: image.height });
  return true;
}

/** A name for what has none, such as a screenshot from the clipboard. */
function named(file: File, type: string | undefined): string {
  if (file.name !== '' && file.name !== 'image.png') {
    return file.name;
  }
  return type === undefined ? 'Pasted file' : `Screenshot.${type.slice('image/'.length).replace('jpeg', 'jpg')}`;
}

/**
 * Attaches what the user pasted, dropped or chose. What a thing is, its content says: an
 * image is scaled and sent as one, an SVG is a text like any other. Returns the names of
 * what could not be taken.
 */
export async function attachAll(files: readonly File[], limits: Limits): Promise<string[]> {
  const refused: string[] = [];
  for (const file of files) {
    const start = new Uint8Array(await file.slice(0, SNIFF_BYTES).arrayBuffer());
    const type = imageType(start);
    const name = named(file, type);
    if (type !== undefined) {
      if (!(await attachImage(file, name, type, limits.images))) {
        refused.push(name);
      }
      continue;
    }
    if (limits.files === undefined || file.size > limits.files.maxBytes) {
      refused.push(name);
      continue;
    }
    const bytes = new Uint8Array(await file.arrayBuffer());
    let text: string | undefined;
    if (bytes.length <= MAX_TEXT_BYTES && !bytes.includes(0)) {
      try {
        text = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
      } catch {
        text = undefined;
      }
    }
    send(text === undefined ? { type: 'attachFile', name, data: toBase64(bytes) } : { type: 'attachFile', name, text });
  }
  return refused;
}

/** Attaches a text as a file. Says `false` where it is too large for one. */
export function attachText(name: string, text: string, limits: Limits): boolean {
  const bytes = new TextEncoder().encode(text);
  if (limits.files === undefined || bytes.length > limits.files.maxBytes) {
    return false;
  }
  if (bytes.length <= MAX_TEXT_BYTES) {
    send({ type: 'attachFile', name, text });
    return true;
  }
  const data = toBase64(bytes);
  if (data.length > MAX_ATTACHED_CHARS) {
    return false;
  }
  send({ type: 'attachFile', name, data });
  return true;
}

/** Images the host read from files: scaled here and attached like pasted ones. */
export async function attachRead(images: readonly { readonly name: string; readonly data: string }[], limits: Limits): Promise<string[]> {
  return attachAll(images.map((image) => new File([fromBase64(image.data)], image.name)), limits);
}

/**
 * The addresses of files in what is dragged from the editor's own lists, which carry no
 * content. From elsewhere the files themselves come along and these are not needed.
 */
export function draggedUris(transfer: DataTransfer): string[] {
  const listed = transfer.getData('text/uri-list') || transfer.getData('application/vnd.code.uri-list');
  const uris = listed.split(/\r?\n/).filter((line) => line !== '' && !line.startsWith('#'));
  if (uris.length > 0) {
    return uris.filter((uri) => uri.startsWith('file:'));
  }
  try {
    const resources: unknown = JSON.parse(transfer.getData('resourceurls') || '[]');
    return Array.isArray(resources) ? resources.filter((uri): uri is string => typeof uri === 'string' && uri.startsWith('file:')) : [];
  } catch {
    return [];
  }
}

/** Whether a drag carries something that can be attached. */
export function carriesFiles(transfer: DataTransfer | null): boolean {
  const types = transfer?.types ?? [];
  return types.includes('Files') || types.includes('text/uri-list') || types.includes('resourceurls') || types.includes('application/vnd.code.uri-list');
}
