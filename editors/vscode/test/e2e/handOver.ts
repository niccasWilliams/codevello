// What the launcher and the suite tell each other are files that the other side waits for.

import { renameSync, writeFileSync } from 'node:fs';

/** Writes such a file: it appears with all of its text, never while it is still being written. */
export function handOver(file: string, text: string): void {
  const part = `${file}.part`;
  writeFileSync(part, text);
  renameSync(part, file);
}
