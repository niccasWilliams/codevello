// Folders as the window and the program name them, which need not be the same words.

import { realpathSync } from 'node:fs';
import { resolve } from 'node:path';
import { samePath } from '../shared/paths';

/** Where a folder really lies, or as it is named if nobody can say. */
function real(folder: string): string {
  try {
    return realpathSync.native(folder);
  } catch {
    return resolve(folder);
  }
}

/**
 * Whether two paths lead to the same folder. The program names one with every link in it
 * followed, and the window as it was opened: through a link, or a drive that stands for a share.
 */
export function sameFolder(one: string, other: string): boolean {
  return samePath(one, other) || samePath(real(one), real(other));
}
