// How much of the model's context window a chat has used, as the prompt shows it. Three
// things can be true and each is said as it is: the provider counted, the program
// estimated, or nobody knows how long the window is.

import { tokens } from './format';

export interface Usage {
  /** Tokens the chat takes up now. */
  readonly used: number;
  /** Tokens the model can take. 0 where nobody knows. */
  readonly size: number;
  /** The number is the program's estimate, not what the provider counted. */
  readonly estimated?: boolean;
}

export type UsageLevel = 'calm' | 'near' | 'high' | 'full';

export interface UsageShown {
  /** The few characters beside the prompt. */
  readonly text: string;
  /** The same in words, for a pointer that rests on it and for a screen reader. */
  readonly title: string;
  /** The part of the window that is used, 0 to 1; `undefined` where its length is unknown. */
  readonly part: number | undefined;
  readonly level: UsageLevel;
  /** The window is nearly full. */
  readonly high: boolean;
  /** That the window fills up, in a few words, once it does. */
  readonly notice?: string;
  /** What to do about it. */
  readonly advice?: string;
}

/**
 * From here on compacting is recommended above the prompt. The program does it by itself
 * at 80 %, wherever the conversation then stands; this leaves room for a long answer to
 * end first, and for the user to choose the moment.
 */
export const NEAR_PERCENT = 65;
/** From here on the program compacts by itself where it can. */
export const HIGH_PERCENT = 80;
export const FULL_PERCENT = 92;

/** A share of the window where its length is known, the tokens themselves where it is not. */
export function usageShown(usage: Usage): UsageShown {
  const used = Math.max(0, Math.round(usage.used));
  const about = usage.estimated === true;
  const exact = used.toLocaleString('en-US');
  if (!(usage.size > 0)) {
    return {
      text: `${about ? '~' : ''}${tokens(used)}`,
      title: `${about ? 'About ' : ''}${exact} tokens in the context. The connection does not say how long the context window of the model is.`,
      part: undefined,
      level: 'calm',
      high: false,
    };
  }
  const percent = Math.min(100, Math.round((used / usage.size) * 100));
  const level: UsageLevel = percent >= FULL_PERCENT ? 'full' : percent >= HIGH_PERCENT ? 'high' : percent >= NEAR_PERCENT ? 'near' : 'calm';
  const advice =
    level === 'full'
      ? 'The context window is almost full. Compact the conversation or start a new chat.'
      : level === 'high'
        ? 'The context window is filling up. Compact the conversation to make room.'
        : level === 'near'
          ? 'Compact now, at a moment that suits you. Later the program does it by itself, in the middle of an answer.'
          : undefined;
  return {
    text: `${about ? '~' : ''}${percent}%`,
    title: `${about ? 'About ' : ''}${exact} of ${usage.size.toLocaleString('en-US')} tokens of the context window used${about ? ' (estimated)' : ''}`,
    part: Math.min(1, used / usage.size),
    level,
    high: percent >= HIGH_PERCENT,
    ...(advice === undefined ? {} : { advice, notice: `Context ${percent}% full` }),
  };
}
