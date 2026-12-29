// What a user puts into a message besides its text: images and files. This is the part
// both sides agree on: what the program takes, what a thing is by its content, and the
// words for what does not fit.

import { plural } from './format';

/** What a prompt may carry, as the program says it. Without `files` only images can go. */
export interface Limits {
  readonly images: {
    readonly mimeTypes: readonly string[];
    readonly maxCount: number;
    /** Of one image, in bytes of the image itself. */
    readonly maxBytes: number;
    readonly maxTotalBytes: number;
    /** The longer side in pixels beyond which most models see nothing more. */
    readonly suggestedSide: number;
  };
  /** Files the user attached are read by the program. A program without this takes none. */
  readonly files?: { readonly maxBytes: number };
}

/** What is used where the program names images as possible and says no more. */
export const USUAL_IMAGES: Limits['images'] = {
  mimeTypes: ['image/png', 'image/jpeg', 'image/webp', 'image/gif'],
  maxCount: 10,
  maxBytes: 3_750_000,
  maxTotalBytes: 5_500_000,
  suggestedSide: 2048,
};

/** A picture of a message, without its content: that is asked for by `id` when it is shown. */
export interface Picture {
  readonly id: string;
  readonly name: string;
  readonly width?: number;
  readonly height?: number;
  readonly bytes?: number;
  /** The program no longer has it. */
  readonly missing?: boolean;
}

/** Something that waits at the prompt to go with the next message. */
export interface Pending {
  readonly id: string;
  readonly kind: 'image' | 'file';
  readonly name: string;
  readonly bytes?: number;
  readonly width?: number;
  readonly height?: number;
  /** Where a file lies, as the user knows it. */
  readonly where?: string;
}

const MAGIC: readonly (readonly [string, readonly (number | undefined)[]])[] = [
  ['image/png', [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]],
  ['image/jpeg', [0xff, 0xd8, 0xff]],
  ['image/gif', [0x47, 0x49, 0x46, 0x38]],
  ['image/webp', [0x52, 0x49, 0x46, 0x46, undefined, undefined, undefined, undefined, 0x57, 0x45, 0x42, 0x50]],
  ['image/bmp', [0x42, 0x4d]],
  ['image/avif', [undefined, undefined, undefined, undefined, 0x66, 0x74, 0x79, 0x70, 0x61, 0x76, 0x69, 0x66]],
];

/** How many of the first bytes say what a file is. */
export const SNIFF_BYTES = 16;

/**
 * The kind of image the bytes begin as, or `undefined`. Never by a name or a type somebody
 * claims, and never SVG: that is a text, and a text that can carry a script.
 */
export function imageType(start: Uint8Array): string | undefined {
  return MAGIC.find(([, magic]) => start.length >= magic.length && magic.every((byte, index) => byte === undefined || start[index] === byte))?.[0];
}

/** The size of an image whose longer side is brought down to `side`. One that is smaller stays. */
export function fitted(width: number, height: number, side: number): { readonly width: number; readonly height: number } {
  const longer = Math.max(width, height);
  if (longer <= side || longer === 0) {
    return { width, height };
  }
  const by = side / longer;
  return { width: Math.max(1, Math.round(width * by)), height: Math.max(1, Math.round(height * by)) };
}

/** A size for a reader: `812 B`, `48 kB`, `1.2 MB`. */
export function sizeText(bytes: number): string {
  if (bytes < 1000) {
    return `${bytes} B`;
  }
  if (bytes < 999_500) {
    return `${Math.round(bytes / 1000)} kB`;
  }
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

/** The bytes a Base64 text stands for. */
export function decodedBytes(base64: string): number {
  const padding = base64.endsWith('==') ? 2 : base64.endsWith('=') ? 1 : 0;
  return Math.max(0, Math.floor((base64.length * 3) / 4) - padding);
}

/** The address of something that has no path. Its last segment is the name the model reads. */
export function attachmentUri(name: string): string {
  return `attachment:///${encodeURIComponent(name.replaceAll('/', '_')) || 'attachment'}`;
}

/**
 * Why one more image cannot go with the message, or `undefined` if it can. `waiting` is
 * what is there already.
 */
export function imageRefusal(limits: Limits['images'], waiting: readonly Pending[], bytes: number): string | undefined {
  const images = waiting.filter((entry) => entry.kind === 'image');
  if (images.length >= limits.maxCount) {
    return `A message takes ${plural(limits.maxCount, 'image')} at most.`;
  }
  if (bytes > limits.maxBytes) {
    return `This image is ${sizeText(bytes)} even scaled down; ${sizeText(limits.maxBytes)} is the most for one.`;
  }
  const total = images.reduce((sum, entry) => sum + (entry.bytes ?? 0), bytes);
  if (total > limits.maxTotalBytes) {
    return `The images of a message can have ${sizeText(limits.maxTotalBytes)} together. Send this one with the next message.`;
  }
  return undefined;
}

/**
 * The content of pictures for as long as a chat is on screen, by their id. It has an end:
 * what was put in first goes first, and is then drawn as a picture that is not there.
 */
export class Pictures {
  private readonly kept = new Map<string, { readonly mimeType: string; readonly data: string }>();
  private size = 0;

  constructor(private readonly most = 96 * 1024 * 1024) {}

  put(id: string, mimeType: string, data: string): void {
    this.drop(id);
    this.kept.set(id, { mimeType, data });
    this.size += data.length;
    for (const [oldest, entry] of this.kept) {
      if (this.size <= this.most || oldest === id) {
        break;
      }
      this.kept.delete(oldest);
      this.size -= entry.data.length;
    }
  }

  get(id: string): { readonly mimeType: string; readonly data: string } | undefined {
    return this.kept.get(id);
  }

  drop(id: string): void {
    const entry = this.kept.get(id);
    if (entry !== undefined) {
      this.kept.delete(id);
      this.size -= entry.data.length;
    }
  }
}
