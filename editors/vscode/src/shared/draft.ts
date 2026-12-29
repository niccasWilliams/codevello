// What a command puts into the prompt. The prompt belongs to the user: nothing written
// there is replaced, and nothing is sent.

/** `draft` with `request` below it. An empty draft becomes the request; a repeat adds nothing. */
export function withRequest(draft: string, request: string): string {
  const written = draft.trimEnd();
  if (request === '' || written === request || written.endsWith(`\n\n${request}`)) {
    return draft;
  }
  return written === '' ? request : `${written}\n\n${request}`;
}

/** `draft` with a mention of each path it does not name yet, ready for the next word. */
export function withMentions(draft: string, paths: readonly string[]): string {
  const named = new Set(draft.split(/\s+/));
  // A mention ends at the first blank, so a path with one cannot be named this way.
  const fresh = [...new Set(paths)].filter((path) => path !== '' && !/\s/.test(path) && !named.has(`@${path}`));
  if (fresh.length === 0) {
    return draft;
  }
  const gap = draft === '' || /\s$/.test(draft) ? '' : ' ';
  return `${draft}${gap}${fresh.map((path) => `@${path}`).join(' ')} `;
}
