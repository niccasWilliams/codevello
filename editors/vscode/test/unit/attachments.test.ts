import assert from 'node:assert/strict';
import { test } from 'node:test';
import { attachmentUri, decodedBytes, fitted, imageRefusal, imageType, type Pending, Pictures, sizeText, USUAL_IMAGES } from '../../src/shared/attachments';

const bytes = (...values: number[]): Uint8Array => new Uint8Array([...values, ...new Array<number>(16).fill(0)]);
const ascii = (text: string): Uint8Array => Uint8Array.from(Buffer.from(text, 'latin1'));

test('what an image is, its first bytes say, and an SVG is never one', () => {
  assert.equal(imageType(bytes(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)), 'image/png');
  assert.equal(imageType(bytes(0xff, 0xd8, 0xff, 0xe0)), 'image/jpeg');
  assert.equal(imageType(ascii('GIF89a..........')), 'image/gif');
  assert.equal(imageType(ascii('RIFF\u0010\u0000\u0000\u0000WEBPVP8 ')), 'image/webp');
  assert.equal(imageType(ascii('RIFF\u0010\u0000\u0000\u0000WAVEfmt ')), undefined);
  assert.equal(imageType(ascii('<svg xmlns="http://www.w3.org/2000/svg">')), undefined);
  assert.equal(imageType(ascii('<?xml version="1.0"?><svg>')), undefined);
  assert.equal(imageType(ascii('%PDF-1.7 .......')), undefined);
  assert.equal(imageType(new Uint8Array()), undefined);
  // A name or a claimed type plays no part: only bytes are asked.
  assert.equal(imageType(bytes(0x89, 0x50)), undefined);
});

test('an image is scaled by its longer side and never made larger', () => {
  assert.deepEqual(fitted(4096, 2048, 2048), { width: 2048, height: 1024 });
  assert.deepEqual(fitted(1000, 3000, 2048), { width: 683, height: 2048 });
  assert.deepEqual(fitted(800, 600, 2048), { width: 800, height: 600 });
  assert.deepEqual(fitted(20_000, 1, 2048), { width: 2048, height: 1 });
  assert.deepEqual(fitted(0, 0, 2048), { width: 0, height: 0 });
});

test('sizes are said as a reader counts them', () => {
  assert.deepEqual([0, 812, 48_211, 999_400, 999_600, 1_240_000, 5_500_000].map(sizeText), ['0 B', '812 B', '48 kB', '999 kB', '1.0 MB', '1.2 MB', '5.5 MB']);
  assert.equal(decodedBytes('iVBORw0KGgo='), 8);
  assert.equal(decodedBytes('AAAA'), 3);
  assert.equal(decodedBytes('AA=='), 1);
  assert.equal(decodedBytes(''), 0);
});

test('what has no path gets an address whose last part is its name', () => {
  assert.equal(attachmentUri('Screenshot 1.png'), 'attachment:///Screenshot%201.png');
  assert.equal(attachmentUri('a/b?.log'), 'attachment:///a_b%3F.log');
  assert.equal(attachmentUri(''), 'attachment:///attachment');
});

test('an image that is one too many, too large or too much together is refused with the reason', () => {
  const image = (size: number, id = 'a'): Pending => ({ id, kind: 'image', name: 'a.png', bytes: size });
  const file: Pending = { id: 'f', kind: 'file', name: 'a.log', bytes: 9_000_000 };
  assert.equal(imageRefusal(USUAL_IMAGES, [], 1000), undefined);
  // Files count neither as images nor into what the images weigh.
  assert.equal(imageRefusal(USUAL_IMAGES, [file, image(1_000_000)], 3_000_000), undefined);
  assert.match(imageRefusal(USUAL_IMAGES, [], 3_750_001) ?? '', /3\.8 MB is the most for one/);
  assert.match(imageRefusal(USUAL_IMAGES, [image(3_000_000), image(2_000_000)], 600_000) ?? '', /5\.5 MB together/);
  const ten = Array.from({ length: 10 }, (_, index) => image(10, `a${index}`));
  assert.match(imageRefusal(USUAL_IMAGES, ten, 10) ?? '', /10 images at most/);
});

test('kept pictures have an end: the oldest go first, the newest always stays', () => {
  const kept = new Pictures(10);
  kept.put('a', 'image/png', 'aaaa');
  kept.put('b', 'image/png', 'bbbb');
  assert.equal(kept.get('a')?.data, 'aaaa');
  kept.put('c', 'image/png', 'cccc');
  assert.equal(kept.get('a'), undefined);
  assert.equal(kept.get('b')?.data, 'bbbb');
  kept.put('huge', 'image/png', 'x'.repeat(50));
  assert.equal(kept.get('b'), undefined);
  assert.equal(kept.get('huge')?.data.length, 50);
  kept.drop('huge');
  kept.put('d', 'image/jpeg', 'dd');
  assert.deepEqual(kept.get('d'), { mimeType: 'image/jpeg', data: 'dd' });
});
