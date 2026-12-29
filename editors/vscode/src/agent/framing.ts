// Messages travel one per line. A line has a size limit on both sides, so that neither a
// broken program nor a hostile file can make the other side buffer without end.

/** The largest message either side accepts, in bytes; the program has the same limit. */
export const MAX_MESSAGE_BYTES = 8 * 1024 * 1024;

export type Frame = { readonly kind: 'line'; readonly text: string } | { readonly kind: 'tooLong' };

const NEWLINE = 0x0a;
const CARRIAGE_RETURN = 0x0d;

/** Cuts a byte stream into lines. A line over the limit is dropped and reported once. */
export class LineDecoder {
  private pending: Buffer[] = [];
  private pendingBytes = 0;
  /** Set while the rest of an over-long line is still arriving. */
  private skipping = false;

  constructor(private readonly limit: number = MAX_MESSAGE_BYTES) {}

  push(chunk: Buffer): Frame[] {
    const frames: Frame[] = [];
    let start = 0;
    for (;;) {
      const end = chunk.indexOf(NEWLINE, start);
      if (end === -1) {
        this.keep(chunk.subarray(start), frames);
        return frames;
      }
      this.keep(chunk.subarray(start, end), frames);
      if (this.skipping) {
        this.skipping = false;
      } else {
        frames.push({ kind: 'line', text: this.take() });
      }
      start = end + 1;
    }
  }

  private keep(part: Buffer, frames: Frame[]): void {
    if (this.skipping || part.length === 0) {
      return;
    }
    if (this.pendingBytes + part.length > this.limit) {
      this.pending = [];
      this.pendingBytes = 0;
      this.skipping = true;
      frames.push({ kind: 'tooLong' });
      return;
    }
    this.pending.push(part);
    this.pendingBytes += part.length;
  }

  private take(): string {
    let line = this.pending.length === 1 ? this.pending[0] : Buffer.concat(this.pending);
    this.pending = [];
    this.pendingBytes = 0;
    if (line === undefined) {
      return '';
    }
    // A program on Windows may end its lines with CR LF.
    if (line.length > 0 && line[line.length - 1] === CARRIAGE_RETURN) {
      line = line.subarray(0, line.length - 1);
    }
    return line.toString('utf8');
  }
}

/** One message as the line to write, or `undefined` when it is over the limit. */
export function encodeLine(message: unknown, limit: number = MAX_MESSAGE_BYTES): string | undefined {
  // JSON.stringify escapes line breaks inside strings, so the line has none.
  const line = JSON.stringify(message);
  // The program counts the line break as well.
  return Buffer.byteLength(line, 'utf8') + 1 > limit ? undefined : `${line}\n`;
}
