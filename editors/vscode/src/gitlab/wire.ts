// The form of messages in the Language Server Protocol: a header with the length, then JSON.
// The part of the program that helps with GitLab files speaks it, so that any editor can use it.

/** Far more than an answer about a pipeline file needs; the program has the same limit. */
const MAX_BODY_BYTES = 32 * 1024 * 1024;
const MAX_HEADER_BYTES = 4096;
const HEADER_END = Buffer.from('\r\n\r\n');

export function encode(message: Readonly<Record<string, unknown>>): Buffer {
  const body = Buffer.from(JSON.stringify({ jsonrpc: '2.0', ...message }), 'utf8');
  return Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, 'ascii'), body]);
}

/** Cuts a byte stream into the texts of messages. Throws where the stream is none. */
export class Decoder {
  private kept: Buffer = Buffer.alloc(0);
  /** Bytes the message being read still waits for, so that a long one is put together once. */
  private parts: Buffer[] = [];
  private missing = 0;

  push(chunk: Buffer): string[] {
    this.parts.push(chunk);
    this.missing -= chunk.length;
    if (this.missing > 0) {
      return [];
    }
    this.kept = Buffer.concat([this.kept, ...this.parts]);
    this.parts = [];
    this.missing = 0;
    const messages: string[] = [];
    for (;;) {
      const end = this.kept.indexOf(HEADER_END);
      if (end === -1 ? this.kept.length > MAX_HEADER_BYTES : end > MAX_HEADER_BYTES) {
        throw new Error('the header of a message has no end');
      }
      if (end === -1) {
        return messages;
      }
      const length = Number(/^content-length: *(\d+)$/im.exec(this.kept.toString('ascii', 0, end))?.[1]);
      if (!Number.isSafeInteger(length) || length > MAX_BODY_BYTES) {
        throw new Error('a message names no usable length');
      }
      const start = end + HEADER_END.length;
      if (this.kept.length < start + length) {
        this.missing = start + length - this.kept.length;
        return messages;
      }
      messages.push(this.kept.toString('utf8', start, start + length));
      this.kept = this.kept.subarray(start + length);
    }
  }
}
