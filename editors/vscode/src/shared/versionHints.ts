// What is said beside a line of a pipeline file that takes something from elsewhere, when
// its version is worth a look: it is behind, it does not exist, or it changes by itself.

import type { VersionUse } from './workbench';
import { inVariable, pinWords } from './workbenchWords';

export interface VersionHint {
  /** The line, counted from 1 as the program counts. */
  readonly line: number;
  readonly text: string;
  /** What the command behind it is called. */
  readonly action: string;
  readonly use: string;
}

/** The hints for the file at `path`, one for each line at most: the first use on a line speaks. */
export function versionHints(uses: readonly VersionUse[], path: string, same: (one: string, other: string) => boolean = (one, other) => one === other): VersionHint[] {
  const hints = new Map<number, VersionHint>();
  for (const use of uses) {
    const line = use.place.line;
    if (line === undefined || hints.has(line) || !same(use.place.path, path) || inVariable(use)) {
      continue;
    }
    const text =
      use.state === 'outdated'
        ? use.newest === undefined
          ? `${use.written ?? 'This version'} is behind`
          : `${use.written ?? 'This version'} is behind: ${use.newest} is out`
        : use.state === 'missing'
          ? use.kind === 'provider'
            ? `${use.written ?? 'This provider'} is not what the lock file has`
            : `${use.written ?? 'This version'} does not exist`
          : use.state === 'moving'
            ? `Not pinned: ${pinWords(use)}`
            : undefined;
    if (text !== undefined) {
      hints.set(line, { line, text, action: use.state === 'moving' ? 'Pin it' : 'Change version', use: use.id });
    }
  }
  return [...hints.values()].sort((a, b) => a.line - b.line);
}
