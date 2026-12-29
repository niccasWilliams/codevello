import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ConnectionClosed, ErrorCode, type Handlers, RpcError, RpcPeer } from '../../src/agent/rpc';

function peer(handlers: Partial<Handlers> = {}): { peer: RpcPeer; sent: unknown[]; notes: string[] } {
  const sent: unknown[] = [];
  const notes: string[] = [];
  const made = new RpcPeer(
    (text) => {
      sent.push(JSON.parse(text));
      return true;
    },
    {
      request: handlers.request ?? (() => Promise.reject(new RpcError(ErrorCode.MethodNotFound, 'no'))),
      notification: handlers.notification ?? (() => undefined),
      malformed: (reason) => notes.push(reason),
    },
  );
  return { peer: made, sent, notes };
}

const settled = (): Promise<void> => new Promise((resolve) => setImmediate(resolve));

test('an answer reaches the request it belongs to', async () => {
  const { peer: rpc, sent } = peer();
  const first = rpc.request('a', { n: 1 });
  const second = rpc.request('b', { n: 2 });
  assert.deepEqual(sent, [
    { jsonrpc: '2.0', id: 1, method: 'a', params: { n: 1 } },
    { jsonrpc: '2.0', id: 2, method: 'b', params: { n: 2 } },
  ]);
  rpc.receive('{"jsonrpc":"2.0","id":2,"result":"two"}');
  rpc.receive('{"jsonrpc":"2.0","id":1,"result":"one"}');
  assert.deepEqual(await Promise.all([first, second]), ['one', 'two']);
});

test('an error answer rejects with its code and message', async () => {
  const { peer: rpc } = peer();
  const failing = rpc.request('a', {});
  rpc.receive('{"jsonrpc":"2.0","id":1,"error":{"code":-32002,"message":"gone","data":{"x":1}}}');
  await assert.rejects(failing, (error: unknown) => {
    assert.ok(error instanceof RpcError);
    assert.deepEqual([error.code, error.message, error.data], [-32002, 'gone', { x: 1 }]);
    return true;
  });
});

test('what is told right behind an answer is heard after the answer was taken up', async () => {
  const heard: string[] = [];
  const { peer: rpc } = peer({ notification: (method) => heard.push(method) });
  const asking = rpc.request('list', {}).then(() => heard.push('the answer'));
  rpc.receive('{"jsonrpc":"2.0","method":"before"}');
  rpc.receive('{"jsonrpc":"2.0","id":1,"result":{}}');
  rpc.receive('{"jsonrpc":"2.0","method":"behind"}');
  await asking;
  await settled();
  assert.deepEqual(heard, ['before', 'the answer', 'behind']);
});

test('lines behind several answers keep their order, and none is lost when the program ends', async () => {
  const heard: string[] = [];
  const { peer: rpc } = peer({ notification: (method) => heard.push(method) });
  const first = rpc.request('a', {}).then(() => heard.push('first'));
  const second = rpc.request('b', {}).then(() => heard.push('second'));
  rpc.receive('{"jsonrpc":"2.0","id":1,"result":{}}');
  rpc.receive('{"jsonrpc":"2.0","method":"one"}');
  rpc.receive('{"jsonrpc":"2.0","id":2,"result":{}}');
  rpc.receive('{"jsonrpc":"2.0","method":"two"}');
  await Promise.all([first, second]);
  await settled();
  assert.deepEqual(heard, ['first', 'one', 'second', 'two']);

  const third = rpc.request('c', {});
  const fourth = rpc.request('d', {});
  rpc.receive('{"jsonrpc":"2.0","id":3,"result":3}');
  rpc.receive('{"jsonrpc":"2.0","id":4,"result":4}');
  rpc.receive('{"jsonrpc":"2.0","method":"last"}');
  rpc.close('gone');
  assert.deepEqual(await Promise.all([third, fourth]), [3, 4]);
  assert.equal(heard.at(-1), 'last');
});

test('a request of the agent is answered, with an error if it cannot be handled', async () => {
  const { peer: rpc, sent } = peer({
    request: (method) =>
      method === 'ok' ? Promise.resolve({ fine: true }) : Promise.reject(new Error('internal detail')),
  });
  rpc.receive('{"jsonrpc":"2.0","id":"r1","method":"ok","params":{}}');
  rpc.receive('{"jsonrpc":"2.0","id":7,"method":"broken"}');
  await settled();
  assert.deepEqual(sent, [
    { jsonrpc: '2.0', id: 'r1', result: { fine: true } },
    // What went wrong inside the editor is not the agent's business.
    { jsonrpc: '2.0', id: 7, error: { code: -32603, message: 'The editor could not handle the request.' } },
  ]);
});

test('notifications are delivered and never answered', async () => {
  const seen: [string, unknown][] = [];
  const { peer: rpc, sent } = peer({ notification: (method, params) => seen.push([method, params]) });
  rpc.receive('{"jsonrpc":"2.0","method":"session/update","params":{"a":1}}');
  await settled();
  assert.deepEqual(seen, [['session/update', { a: 1 }]]);
  assert.deepEqual(sent, []);
});

test('what is no message is noted and otherwise ignored', () => {
  const { peer: rpc, sent, notes } = peer();
  for (const text of ['not json', '[]', '42', '{"id":1,"result":1}', '{"jsonrpc":"2.0","id":{},"method":"x"}', '{"jsonrpc":"2.0"}']) {
    rpc.receive(text);
  }
  rpc.receive('');
  rpc.receive('{"jsonrpc":"2.0","id":99,"result":"nobody asked"}');
  assert.equal(notes.length, 6);
  assert.deepEqual(sent, []);
});

test('closing rejects what is open and everything asked afterwards', async () => {
  const { peer: rpc } = peer();
  const open = rpc.request('a', {});
  rpc.close('The agent ended.');
  await assert.rejects(open, ConnectionClosed);
  await assert.rejects(rpc.request('b', {}), ConnectionClosed);
});

test('a request that cannot be written fails at once', async () => {
  const rpc = new RpcPeer(() => false, {
    request: () => Promise.resolve(null),
    notification: () => undefined,
    malformed: () => undefined,
  });
  await assert.rejects(rpc.request('a', {}), ConnectionClosed);
});
