// Shows a file change in the editor's own diff view. Both sides are read-only documents
// served from memory: nothing is written to disk to compare.

import * as vscode from 'vscode';
import type { FileDiff } from '../agent/protocol';

export const DIFF_SCHEME = 'codevello-diff';
/** Comparisons kept in memory; older ones can be opened again from the chat. */
const KEPT = 40;

export class DiffDocuments implements vscode.TextDocumentContentProvider {
  private readonly contents = new Map<string, string>();
  private serial = 0;

  provideTextDocumentContent(uri: vscode.Uri): string {
    return this.contents.get(uri.path) ?? '';
  }

  private document(side: 'before' | 'after', fileName: string, content: string): vscode.Uri {
    // The file name stays last, so the editor picks the language by its extension.
    const path = `/${this.serial}/${side}/${fileName}`;
    this.contents.set(path, content);
    return vscode.Uri.from({ scheme: DIFF_SCHEME, path });
  }

  async open(diff: FileDiff, label: string): Promise<void> {
    this.serial += 1;
    const fileName = diff.path.split(/[\\/]/).pop() ?? 'file';
    const before = this.document('before', fileName, diff.before ?? '');
    const after = this.document('after', fileName, diff.after);
    while (this.contents.size > KEPT * 2) {
      const oldest = this.contents.keys().next();
      if (oldest.done === true) {
        break;
      }
      this.contents.delete(oldest.value);
    }
    const what = diff.before === undefined ? 'new file' : 'proposed change';
    await vscode.commands.executeCommand('vscode.diff', before, after, `${label} (${what})`, {
      preview: true,
    });
  }
}
