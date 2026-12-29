// What is known about one thing that is asked for and also told of. An answer says how things
// were when it was made, so it must never replace what was told while it was on its way.

export class Latest {
  private asked = 0;
  private told = 0;

  /** Something was told: an answer that is still awaited may be older than that. */
  tell(): void {
    this.told += 1;
  }

  /**
   * Hands the answer to `ask` to `take`, unless a later reading has begun meanwhile. Where
   * something was told meanwhile it is asked again. A failure is thrown under the same rule.
   */
  async read<T>(ask: () => Promise<T>, take: (answer: T) => void): Promise<void> {
    this.asked += 1;
    const mine = this.asked;
    for (;;) {
      const before = this.told;
      let answer: T;
      try {
        answer = await ask();
      } catch (error) {
        if (mine === this.asked) {
          throw error;
        }
        return;
      }
      if (mine !== this.asked) {
        return;
      }
      if (before === this.told) {
        return take(answer);
      }
    }
  }
}
