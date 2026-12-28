// Numbers and times the way the views say them: short, and never more exact than they are.

/** Tokens as `840`, `4.2k`, `128k`, `1.2M`. */
export function tokens(value: number): string {
  const whole = Number.isFinite(value) ? Math.max(0, Math.round(value)) : 0;
  if (whole < 1000) {
    return String(whole);
  }
  const short = (amount: number, unit: string): string => `${(amount < 10 ? Math.round(amount * 10) / 10 : Math.round(amount)).toString()}${unit}`;
  return whole < 999_500 ? short(whole / 1000, 'k') : short(whole / 1_000_000, 'M');
}

/** `1 file`, `3 files`. */
export function plural(amount: number, one: string, many = `${one}s`): string {
  return `${amount.toLocaleString('en-US')} ${amount === 1 ? one : many}`;
}

/**
 * How long something took, for a reader: nothing under five seconds, which nobody waits
 * for, then whole seconds and minutes.
 */
export function took(ms: number | undefined): string | undefined {
  if (ms === undefined || !(ms >= 5000)) {
    return undefined;
  }
  const seconds = Math.round(ms / 1000);
  if (seconds < 60) {
    return `${seconds} s`;
  }
  return seconds % 60 === 0 ? `${seconds / 60} min` : `${Math.floor(seconds / 60)} min ${seconds % 60} s`;
}

/** A share as a whole percentage; anything above nothing is at least `<1%`. */
export function share(part: number, whole: number): string {
  if (!(whole > 0) || !(part > 0)) {
    return '0%';
  }
  const percent = (part / whole) * 100;
  return percent < 1 ? '<1%' : `${Math.round(percent)}%`;
}
