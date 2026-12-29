// JSON-RPC 2.0 between the extension and the program: requests in both directions,
// notifications in both directions, nothing else.

import { isRecord } from '../shared/read';
import { encodeLine } from './framing';

export { isRecord };

export const enum ErrorCode {
  ParseError = -32700,
  InvalidRequest = -32600,
  MethodNotFound = -32601,
  InvalidParams = -32602,
  InternalError = -32603,
}

/** An error the other side answered with, or one this side answers with. */
export class RpcError extends Error {
  constructor(
    readonly code: number,
    message: string,
    readonly data?: unknown,
  ) {
    super(message);
    this.name = 'RpcError';
  }
}

/** The connection ended before the answer came. */
export class ConnectionClosed extends Error {
  constructor(reason: string) {
    super(reason);
    this.name = 'ConnectionClosed';
  }
}

export interface Handlers {
  /** Answers a request of the program. Throwing an `RpcError` answers with that error. */
  request(method: string, params: unknown): Promise<unknown>;
  notification(method: string, params: unknown): void;
  /** A line that is no message, which is worth a log entry and nothing more. */
  malformed(reason: string): void;
}

type Id = number | string;

interface Pending {
  resolve(value: unknown): void;
  reject(error: Error): void;
}

function isId(value: unknown): value is Id {
  return typeof value === 'string' || (typeof value === 'number' && Number.isFinite(value));
}

export class RpcPeer {
  private nextId = 1;
  private readonly pending = new Map<Id, Pending>();
  private closed: string | undefined;
  /** What came right behind an answer, until whoever waited for that has taken it up. */
  private behind: string[] | undefined;

  /** `write` puts one line on the wire and says whether it could. */
  constructor(
    private readonly write: (line: string) => boolean,
    private readonly handlers: Handlers,
  ) {}

  /**
   * Sends a request. If `calledOff` fires while the answer is awaited, the other side is told
   * that nobody waits any more; the request still ends with whatever it answers then.
   */
  request(method: string, params: unknown, calledOff?: AbortSignal): Promise<unknown> {
    if (this.closed !== undefined) {
      return Promise.reject(new ConnectionClosed(this.closed));
    }
    const id = this.nextId++;
    const line = encodeLine({ jsonrpc: '2.0', id, method, params });
    if (line === undefined) {
      return Promise.reject(new RpcError(ErrorCode.InvalidRequest, 'The message is too large to send.', { reason: 'too_large' }));
    }
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      if (!this.write(line)) {
        this.pending.delete(id);
        reject(new ConnectionClosed('The agent is not running.'));
        return;
      }
      const tell = (): void => {
        if (this.pending.has(id)) {
          this.notify('$/cancel_request', { requestId: id });
        }
      };
      if (calledOff?.aborted === true) {
        tell();
      } else {
        calledOff?.addEventListener('abort', tell, { once: true });
      }
    });
  }

  notify(method: string, params: unknown): void {
    const line = encodeLine({ jsonrpc: '2.0', method, params });
    if (line !== undefined && this.closed === undefined) {
      this.write(line);
    }
  }

  /**
   * Takes one line from the program. An answer is taken up only after the code at hand, so a
   * line that was read together with it waits that long: otherwise what was told after an
   * answer would be heard before it, and the older one would win.
   */
  receive(text: string): void {
    if (this.behind !== undefined) {
      this.behind.push(text);
      return;
    }
    this.take(text);
  }

  private goOn(): void {
    const lines = this.behind ?? [];
    this.behind = undefined;
    for (const line of lines) {
      this.receive(line);
    }
  }

  private take(text: string): void {
    if (text.trim() === '') {
      return;
    }
    let message: unknown;
    try {
      message = JSON.parse(text);
    } catch {
      this.handlers.malformed('a line that is not JSON');
      return;
    }
    if (!isRecord(message) || message['jsonrpc'] !== '2.0') {
      this.handlers.malformed('a line that is not a JSON-RPC 2.0 message');
      return;
    }
    const { id, method } = message;
    if (typeof method === 'string') {
      if (id === undefined) {
        this.handlers.notification(method, message['params']);
      } else if (isId(id)) {
        void this.answer(id, method, message['params']);
      } else {
        this.handlers.malformed('a request with an unusable id');
      }
      return;
    }
    if (isId(id)) {
      this.settle(id, message);
      return;
    }
    // An error without an id answers a line of ours the program could not read.
    const error = message['error'];
    this.handlers.malformed(
      isRecord(error) && typeof error['message'] === 'string'
        ? `the agent rejected a message: ${error['message']}`
        : 'a message that is neither request nor answer',
    );
  }

  private settle(id: Id, message: Record<string, unknown>): void {
    const waiting = this.pending.get(id);
    if (waiting === undefined) {
      return;
    }
    this.pending.delete(id);
    this.behind = [];
    setImmediate(() => this.goOn());
    const error = message['error'];
    if (isRecord(error)) {
      const code = typeof error['code'] === 'number' ? error['code'] : ErrorCode.InternalError;
      const text = typeof error['message'] === 'string' ? error['message'] : 'The request failed.';
      waiting.reject(new RpcError(code, text, error['data']));
    } else {
      waiting.resolve(message['result']);
    }
  }

  private async answer(id: Id, method: string, params: unknown): Promise<void> {
    let reply: Record<string, unknown>;
    try {
      reply = { jsonrpc: '2.0', id, result: (await this.handlers.request(method, params)) ?? {} };
    } catch (error) {
      const known = error instanceof RpcError;
      const code = known ? error.code : ErrorCode.InternalError;
      const message = known ? error.message : 'The editor could not handle the request.';
      reply = { jsonrpc: '2.0', id, error: { code, message } };
    }
    const line = encodeLine(reply);
    if (line !== undefined && this.closed === undefined) {
      this.write(line);
    }
  }

  /** Ends every open request; nothing is sent or awaited afterwards. */
  close(reason: string): void {
    if (this.closed !== undefined) {
      return;
    }
    // What was read before the end is still heard.
    while (this.behind !== undefined) {
      this.goOn();
    }
    this.closed = reason;
    const waiting = [...this.pending.values()];
    this.pending.clear();
    for (const request of waiting) {
      request.reject(new ConnectionClosed(reason));
    }
  }
}
