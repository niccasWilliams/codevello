// Whether another extension really explains the keywords in a file. The YAML extension does so
// only with a schema it has fetched from the internet: installed is not enough, and leaving the
// keywords to one that knows none would leave the user with nothing.

/** Keywords at the top of a file, which a schema for pipelines explains. */
const KEYWORD = /^(?:include|stages|default|variables|workflow|image)(?=:)/gm;
/** One keyword may have no description in a schema; three of them are enough to tell. */
const MAX_ASKED = 3;
/** The schema may arrive long after the file was opened. */
const AGAIN_MS = 10_000;

/** The places of a few keywords in a text, to point at. */
export function keywordPlaces(text: string): number[] {
  return [...text.matchAll(KEYWORD)].slice(0, MAX_ASKED).map((match) => match.index + 1);
}

/** Asks now and then until somebody answers. After that it is known for good. */
export class Elsewhere {
  private found = false;
  private asking = false;
  private asked = Number.NEGATIVE_INFINITY;

  constructor(private readonly now: () => number = Date.now) {}

  get explained(): boolean {
    return this.found;
  }

  /**
   * True once: when it turns out that another extension explains keywords.
   * `explains` says whether anybody but this one explains a place.
   */
  async look(text: string, explains: (offset: number) => Promise<boolean>): Promise<boolean> {
    const places = keywordPlaces(text);
    if (this.found || this.asking || places.length === 0 || this.now() - this.asked < AGAIN_MS) {
      return false;
    }
    this.asking = true;
    this.asked = this.now();
    try {
      for (const place of places) {
        if (await explains(place)) {
          this.found = true;
          return true;
        }
      }
      return false;
    } finally {
      this.asking = false;
    }
  }

  /** Extensions came or went. */
  forget(): void {
    this.found = false;
    this.asked = Number.NEGATIVE_INFINITY;
  }
}
