import assert from 'node:assert/strict';
import { test } from 'node:test';
import { encodeLine, type Frame, LineDecoder } from '../../src/agent/framing';

const line = (text: string): Frame => ({ kind: 'line', text });

test('lines arrive whole however the bytes are cut', () => {
  const decoder = new LineDecoder();
  const bytes = Buffer.from('{"a":1}\n{"b":"\u00fc"}\r\n\n{"c":3}\n', 'utf8');
  for (let cut = 1; cut < bytes.length; cut += 1) {
    const frames = [...decoder.push(bytes.subarray(0, cut)), ...decoder.push(bytes.subarray(cut))];
    assert.deepEqual(frames, [line('{"a":1}'), line('{"b":"\u00fc"}'), line(''), line('{"c":3}')], `cut at ${cut}`);
  }
});

test('a line that is not finished is not delivered', () => {
  const decoder = new LineDecoder();
  assert.deepEqual(decoder.push(Buffer.from('{"a":')), []);
  assert.deepEqual(decoder.push(Buffer.from('1}\n')), [line('{"a":1}')]);
});

test('a line over the limit is dropped once and the next one is read', () => {
  const decoder = new LineDecoder(8);
  const frames = [
    ...decoder.push(Buffer.from('0123456')),
    ...decoder.push(Buffer.from('789')),
    ...decoder.push(Buffer.from('more of the same line')),
    ...decoder.push(Buffer.from('\nok\n')),
  ];
  assert.deepEqual(frames, [{ kind: 'tooLong' }, line('ok')]);
});

test('a message is one line, and one over the limit is not sent', () => {
  assert.equal(encodeLine({ text: 'a\nb' }), '{"text":"a\\nb"}\n');
  assert.equal(encodeLine({ text: 'x'.repeat(20) }, 16), undefined);
  // The program counts the line break as well, and would answer nothing to a line it dropped.
  assert.equal(encodeLine('x'.repeat(13), 16)?.length, 16);
  assert.equal(encodeLine('x'.repeat(14), 16), undefined);
});
