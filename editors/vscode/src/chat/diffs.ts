// Shows a file change in the editor's own diff view. Both sides are read-only documents
// served from memory: nothing is written to disk to compare.

import * as vscode from 'vscode';
import type { FileDiff } from '../agent/protocol';

export const DIFF_SCHEME = 'codevello-diff';
/** The diff of a change that still waits for its approval, which can be answered there. */
export const REVIEW_SCHEME = 'codevello-review';
/** Comparisons kept in memory; older ones can be opened again from the chat. */
const KEPT = 40;

export class DiffDocuments implements vscode.TextDocumentContentProvider {
  private readonly contents = new Map<string, string>();
  /** The item of the chat a diff under review shows, by the path of its new side. */
  private readonly reviews = new Map<string, string>();
  private serial = 0;

  provideTextDocumentContent(uri: vscode.Uri): string {
    return this.contents.get(uri.path) ?? '';
  }

  /** The item whose waiting change `uri` shows, if it is the new side of a diff under review. */
  item(uri: vscode.Uri): string | undefined {
    return uri.scheme === REVIEW_SCHEME ? this.reviews.get(uri.path) : undefined;
  }

  private document(scheme: string, side: 'before' | 'after', fileName: string, content: string): vscode.Uri {
    // The file name stays last, so the editor picks the language by its extension.
    const path = `/${this.serial}/${side}/${fileName}`;
    this.contents.set(path, content);
    return vscode.Uri.from({ scheme, path });
  }

  /** Opens the comparison. `waiting` names the item whose approval it is still open for. */
  async open(diff: FileDiff, label: string, waiting?: string): Promise<void> {
    this.serial += 1;
    const scheme = waiting === undefined ? DIFF_SCHEME : REVIEW_SCHEME;
    const fileName = diff.path.split(/[\\/]/).pop() ?? 'file';
    const before = this.document(scheme, 'before', fileName, diff.before ?? '');
    const after = this.document(scheme, 'after', fileName, diff.after);
    if (waiting !== undefined) {
      this.reviews.set(after.path, waiting);
    }
    while (this.contents.size > KEPT * 2) {
      const oldest = this.contents.keys().next();
      if (oldest.done === true) {
        break;
      }
      this.contents.delete(oldest.value);
      this.reviews.delete(oldest.value);
    }
    const what = diff.before === undefined ? 'new file' : 'proposed change';
    await vscode.commands.executeCommand('vscode.diff', before, after, `${label} (${what})`, {
      preview: true,
    });
  }
}
