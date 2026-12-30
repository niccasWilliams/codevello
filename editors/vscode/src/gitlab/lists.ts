// When somebody comes to a place where a list of suggestions could open by itself: with a new
// line, or with a click. Whether it helps at the place is for the program to say.

/** A line break with the indentation an editor adds, and nothing else. */
const NEW_LINE = /^\r?\n[ \t]*$/;

export class Lists {
  /** The file whose last change was a new line. */
  private lined: string | undefined;
  /** The last place a list was opened at, in the text as it was then. */
  private last: string | undefined;
  /** The place a list is being opened at without the user asking for it. */
  private unasked: string | undefined;
  /** Where the list last shown was opened that way. */
  private shown: string | undefined;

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

  /** Notes that the list about to open at `place` was not asked for. */
  opens(file: string, place: string): void {
    this.unasked = `${file}:${place}`;
  }

  /** The same for a list that is made anew, if the one before was not asked for either. */
  opensAgain(file: string, place: string): void {
    this.unasked = this.shown === `${file}:${place}` ? this.shown : undefined;
  }

  /**
   * Whether nobody asked for the list being made at `place`. True once: whoever then asks for
   * one gets it as always.
   */
  isUnasked(file: string, place: string): boolean {
    const is = this.unasked === `${file}:${place}`;
    this.shown = is ? this.unasked : undefined;
    this.unasked = undefined;
    return is;
  }
}
