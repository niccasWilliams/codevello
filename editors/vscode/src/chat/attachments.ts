// Images and files that wait at the prompt of one chat to go with its next message.
//
// What a message may carry is the program's call: its limits are read from what it said of
// itself, and it checks everything again when the message arrives.

import * as path from 'node:path';
import * as vscode from 'vscode';
import { attachmentUri, decodedBytes, imageRefusal, imageType, type Limits, type Pending, SNIFF_BYTES } from '../shared/attachments';
import type { FromView } from '../shared/messages';

/** Files the user chooses at once are read up to this size to see whether they are images. */
const MAX_IMAGE_FILE_BYTES = 40 * 1024 * 1024;

/** Something the user attached, with what is sent for it. */
export type Held = Pending &
  (
    | { readonly kind: 'image'; readonly mimeType: string; readonly data: string }
    /** A file with a path: the program reads it. */
    | { readonly kind: 'file'; readonly uri: string }
    | { readonly kind: 'file'; readonly text: string }
    | { readonly kind: 'file'; readonly blob: string }
  );

/** The chat the attachments belong to, as far as they need it. */
export interface Owner {
  /** What the program takes; nothing while it is not there or takes text alone. */
  limits(): Limits | undefined;
  /** A path as the user knows it. */
  shown(file: string): string;
  /** Where a dialog to choose files begins. */
  project(): vscode.Uri | undefined;
  /** What waits at the prompt changed. */
  changed(): void;
  /** Images read from files: the page scales them down, which only a page can. */
  scale(images: readonly { name: string; data: string }[]): void;
}

export class Attachments {
  /** What goes with the next prompt. It stays while the view is hidden. */
  pending: Held[] = [];
  /** Why the last thing was not attached, until something else is. */
  note: string | undefined;
  private next = 1;

  constructor(private readonly owner: Owner) {}

  /** Says why something was not attached, where the user looks: at the prompt. */
  private refuse(why: string): void {
    this.note = why;
    this.owner.changed();
  }

  private hold(entry: Held): void {
    this.pending.push(entry);
    this.note = undefined;
    this.owner.changed();
  }

  /** Takes what waits, for the message that is sent now. */
  take(): Held[] {
    const taken = this.pending;
    this.pending = [];
    this.note = undefined;
    return taken;
  }

  /** Puts back what a message carried that nobody read, in front of what was attached since. */
  giveBack(attachments: readonly Held[]): void {
    this.pending = [...attachments, ...this.pending];
  }

  drop(id: string): void {
    this.pending = this.pending.filter((entry) => entry.id !== id);
    this.note = undefined;
    this.owner.changed();
  }

  /** An image the view scaled down. What a message may carry is checked here once more. */
  image(image: Extract<FromView, { type: 'attach' }>): void {
    const limits = this.owner.limits()?.images;
    if (limits === undefined || this.pending.some((entry) => entry.id === image.id)) {
      return;
    }
    const bytes = decodedBytes(image.data);
    const start = Buffer.from(image.data.slice(0, 24), 'base64');
    const type = imageType(start);
    if (type !== image.mimeType || !limits.mimeTypes.includes(type)) {
      return this.refuse(`${image.name} is not an image the program takes.`);
    }
    const refused = imageRefusal(limits, this.pending, bytes);
    if (refused !== undefined) {
      return this.refuse(refused);
    }
    this.hold({ id: image.id, kind: 'image', name: image.name, bytes, width: image.width, height: image.height, mimeType: type, data: image.data });
  }

  /** Something without a path: a file dropped from another program, as its text or its bytes. */
  content(name: string, text: string | undefined, data: string | undefined): void {
    if (this.owner.limits()?.files === undefined) {
      return;
    }
    const id = `f${this.next++}`;
    if (text !== undefined) {
      return this.hold({ id, kind: 'file', name, bytes: Buffer.byteLength(text), text });
    }
    if (data !== undefined) {
      this.hold({ id, kind: 'file', name, bytes: decodedBytes(data), blob: data });
    }
  }

  /**
   * Files the user chose or dropped, by their place. An image among them goes to the view,
   * which scales it down and attaches it like one that was pasted. Anything else is named
   * to the program, which reads it when the message is sent.
   */
  async files(uris: readonly vscode.Uri[]): Promise<void> {
    const limits = this.owner.limits();
    if (limits === undefined) {
      return;
    }
    const images: { name: string; data: string }[] = [];
    let refused: string | undefined;
    for (const uri of uris) {
      const name = path.basename(uri.fsPath);
      try {
        const stat = await vscode.workspace.fs.stat(uri);
        if ((stat.type & vscode.FileType.File) === 0) {
          refused = `${name} is a folder. Name it with @ instead.`;
          continue;
        }
        const content = stat.size <= MAX_IMAGE_FILE_BYTES ? await vscode.workspace.fs.readFile(uri) : new Uint8Array();
        if (imageType(content.subarray(0, SNIFF_BYTES)) !== undefined) {
          images.push({ name, data: Buffer.from(content).toString('base64') });
        } else if (limits.files === undefined) {
          refused = `${name} is not an image, and this program takes no other files.`;
        } else if (this.pending.some((entry) => 'uri' in entry && entry.uri === uri.toString())) {
          continue;
        } else {
          this.pending.push({ id: `f${this.next++}`, kind: 'file', name, bytes: stat.size, where: this.owner.shown(uri.fsPath), uri: uri.toString() });
        }
      } catch {
        refused = `${name} could not be read.`;
      }
    }
    this.note = refused;
    this.owner.changed();
    if (images.length > 0) {
      this.owner.scale(images);
    }
  }

  /** Lets the user choose files and images to go with the next message. */
  async choose(): Promise<void> {
    const limits = this.owner.limits();
    if (limits === undefined) {
      return;
    }
    const project = this.owner.project();
    const chosen = await vscode.window.showOpenDialog({
      canSelectMany: true,
      canSelectFiles: true,
      canSelectFolders: false,
      openLabel: 'Attach',
      title: 'Attach to the message',
      ...(project === undefined ? {} : { defaultUri: project }),
      ...(limits.files === undefined ? { filters: { Images: ['png', 'jpg', 'jpeg', 'webp', 'gif'] } } : {}),
    });
    if (chosen !== undefined && chosen.length > 0) {
      await this.files(chosen);
    }
  }
}

/** What was attached, as the blocks of a prompt. Only these carry the mark of the user's own hand. */
export function blocks(attachments: readonly Held[]): Record<string, unknown>[] {
  return attachments.map((entry) => {
    if ('data' in entry) {
      return { type: 'image', mimeType: entry.mimeType, data: entry.data, uri: attachmentUri(entry.name) };
    }
    if ('uri' in entry) {
      return { type: 'resource_link', uri: entry.uri, name: entry.name, _meta: { 'codevello/byHand': true } };
    }
    const resource = 'text' in entry ? { text: entry.text } : { blob: entry.blob };
    return { type: 'resource', resource: { uri: attachmentUri(entry.name), ...resource } };
  });
}

/** What the view is told of something that waits at the prompt: all but its content. */
export function waiting(entry: Held): Pending {
  return {
    id: entry.id,
    kind: entry.kind,
    name: entry.name,
    ...(entry.bytes === undefined ? {} : { bytes: entry.bytes }),
    ...(entry.width === undefined ? {} : { width: entry.width }),
    ...(entry.height === undefined ? {} : { height: entry.height }),
    ...(entry.where === undefined ? {} : { where: entry.where }),
  };
}

/** The place of a file the view named, or nothing for any other address. */
export function fileUri(address: string): vscode.Uri | undefined {
  try {
    const uri = vscode.Uri.parse(address, true);
    return uri.scheme === 'file' ? uri : undefined;
  } catch {
    return undefined;
  }
}
