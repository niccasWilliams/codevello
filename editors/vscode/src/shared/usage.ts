// How much of the model's context window a chat has used, as the prompt shows it.

export interface Usage {
  /** Tokens the chat takes up now. */
  readonly used: number;
  /** Tokens the model can take. 0 where the connection does not say. */
  readonly size: number;
}

export interface UsageShown {
  /** The few characters beside the prompt. */
  readonly text: string;
  /** The same in words, for a pointer that rests on it and for a screen reader. */
  readonly title: string;
  /** The window is nearly full. */
  readonly high: boolean;
}

const HIGH_PERCENT = 80;

/** A share of the window where its length is known, the tokens themselves where it is not. */
export function usageShown(usage: Usage): UsageShown {
  const used = Math.max(0, Math.round(usage.used));
  if (!(usage.size > 0)) {
    const text = used < 1000 ? String(used) : `${Math.round(used / 1000)}k`;
    return { text, title: `${used.toLocaleString('en-US')} tokens used. The connection does not say how long the context window of the model is.`, high: false };
  }
  const percent = Math.min(100, Math.round((used / usage.size) * 100));
  return {
    text: `${percent}%`,
    title: `${used.toLocaleString('en-US')} of ${usage.size.toLocaleString('en-US')} tokens of the context window used`,
    high: percent >= HIGH_PERCENT,
  };
}
