/** First and last line of a selection, counted from 1, without a line it merely touches. */
export function selectedLines(selection: {
  readonly start: { readonly line: number };
  readonly end: { readonly line: number; readonly character: number };
}): [number, number] {
  const first = selection.start.line + 1;
  const touchesOnly = selection.end.character === 0 && selection.end.line > selection.start.line;
  return [first, Math.max(first, selection.end.line + (touchesOnly ? 0 : 1))];
}
