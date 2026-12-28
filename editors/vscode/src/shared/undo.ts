// What the user reads before the changes of an answer are taken back.

import type { UndoReport } from '../agent/protocol';
import { visible } from './untrusted';

/** A file that is left alone, and why. */
export function kept(file: UndoReport['files'][number]): string {
  return `${visible(file.path)}: ${visible(file.reason)}`;
}

export function undoDetail(report: UndoReport): string {
  const of = (action: string): string[] => report.files.filter((file) => file.action === action).map((file) => visible(file.path));
  const part = (title: string, lines: readonly string[]): string[] => (lines.length === 0 ? [] : [[title, ...lines].join('\n')]);
  return [
    ...part('These files hold again what they held before:', of('restore')),
    ...part('These files were created by the answer and are deleted:', of('delete')),
    ...part('These files are not touched:', report.files.filter((file) => file.action === 'keep').map(kept)),
    ...(report.commands ? ['The answer also ran commands or tools. What those did is not undone.'] : []),
  ].join('\n\n');
}
