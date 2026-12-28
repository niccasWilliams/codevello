// Which program the extension starts: the one the user names, or the one it came with.
// Written against plain values so that the Windows rules are tested on every system.

export interface Platform {
  /** `process.platform` */
  readonly os: string;
  /** Joins path parts with the separator of `os`. */
  join(...parts: string[]): string;
  isAbsolute(path: string): boolean;
  /** Whether `path` is an existing regular file. */
  isFile(path: string): boolean;
}

export type Located =
  | { readonly kind: 'found'; readonly path: string; readonly source: 'setting' | 'bundled' }
  | { readonly kind: 'missing'; readonly reason: string };

export function executableName(os: string): string {
  return os === 'win32' ? 'codevello.exe' : 'codevello';
}

/** Batch files need a shell to start, and this extension never starts one. */
function needsShell(path: string, os: string): boolean {
  return os === 'win32' && /\.(cmd|bat|ps1)$/i.test(path);
}

/**
 * The program to start. A configured path wins and is never replaced silently: if it is
 * wrong, the user learns that instead of running a program they did not choose.
 */
export function locate(configured: string, extensionDir: string, platform: Platform): Located {
  const chosen = configured.trim();
  if (chosen !== '') {
    if (!platform.isAbsolute(chosen)) {
      return missing(`"codevello.executablePath" must be an absolute path, but is "${chosen}".`);
    }
    if (needsShell(chosen, platform.os)) {
      return missing(
        `"codevello.executablePath" names a script (${chosen}). Point it at codevello.exe itself.`,
      );
    }
    if (!platform.isFile(chosen)) {
      return missing(`"codevello.executablePath" names a file that does not exist: ${chosen}`);
    }
    return { kind: 'found', path: chosen, source: 'setting' };
  }
  const bundled = platform.join(extensionDir, 'bin', executableName(platform.os));
  if (platform.isFile(bundled)) {
    return { kind: 'found', path: bundled, source: 'bundled' };
  }
  return missing(
    'This build of the extension does not contain the codevello program for this system. ' +
      'Install codevello (see the README) and set "codevello.executablePath" to it.',
  );
}

function missing(reason: string): Located {
  return { kind: 'missing', reason };
}
