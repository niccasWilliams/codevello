// The same file has more than one spelling: the editor writes the drive of Windows in lower
// case and the program as the system does, and there and on macOS capitals make no difference.

/** Whether two absolute paths name the same file on `platform`. */
export function samePath(one: string, other: string, platform: string = process.platform): boolean {
  const spelled = (path: string): string => {
    const plain = platform === 'win32' ? path.replaceAll('/', '\\') : path;
    return platform === 'win32' || platform === 'darwin' ? plain.toLowerCase() : plain;
  };
  return spelled(one) === spelled(other);
}
