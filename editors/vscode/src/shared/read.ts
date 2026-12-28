// Reading values that came over a wire: a field that is missing or of another type is
// treated as absent, never trusted. Used by the extension host and by both pages.

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

export function text(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined;
}

export function count(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : undefined;
}

export function record(value: unknown): Record<string, unknown> {
  return isRecord(value) ? value : {};
}

export function list(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

export function defined<T>(value: T | undefined): value is T {
  return value !== undefined;
}

export function texts(value: unknown): string[] {
  return list(value).map(text).filter(defined);
}
