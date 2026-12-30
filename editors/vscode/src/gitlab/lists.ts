// When somebody comes to a place where a list of suggestions could open by itself: with a new
// line, or with a click. Whether it helps at the place is for the program to say.

/** A line break with the indentation an editor adds, and nothing else. */
const NEW_LINE = /^\r?\n[ \t]*$/;

export class Lists {
  /** The file whose last change was a new line. */
  private lined: string | undefined;
  /** The last place a list was opened at, in the text as it was then. */
  private last: string | undefined;

  /** Notes a change of a file. Texts that came back with undo are left out. */
  changed(file: string, texts: readonly string[]): void {
    this.lined = texts.length === 1 && NEW_LINE.test(texts[0] ?? '') ? file : undefined;
  }

  /**
   * Whether the cursor came to `place` in a way that asks for a list. Moving about with the arrow
   * keys does not, and whoever closed a list at a place is not shown it there again.
   */
  comes(file: string, place: string, isClick: boolean): boolean {
    const isNewLine = this.lined === file;
    this.lined = undefined;
    const key = `${file}:${place}`;
    if ((!isNewLine && !isClick) || key === this.last) {
      return false;
    }
    this.last = key;
    return true;
  }
}
