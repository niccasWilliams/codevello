import assert from 'node:assert/strict';
import { test } from 'node:test';
import { highlight, isShell, languageLabel, MAX_HIGHLIGHT_CHARS, type Token } from '../../src/shared/highlight';

const kinds = (tokens: readonly Token[]): string[] => tokens.filter((token) => token.kind !== undefined).map((token) => `${token.kind}:${token.text}`);
const joined = (tokens: readonly Token[]): string => tokens.map((token) => token.text).join('');

test('the pieces of a block are the block, whatever is in it', () => {
  const samples: [string, string][] = [
    ['ts', 'const a: Map<string, number> = new Map(); // why\nexport function run(x = `a${b}`) { return x?.y ?? 1e3; }'],
    ['rust', 'fn main() -> Result<(), Error> {\n    let mut n = 0x1f_u32; /* open'],
    ['python', 'def f(x):\n    """doc"""\n    return f"{x!r}" # done'],
    ['bash', 'cargo test --workspace && echo "$HOME" # all\n'],
    ['json', '{ "name": "codevello", "n": [1, 2.5, true, null] }'],
    ['yaml', 'name: codevello\nitems:\n  - a: 1\n  - b: "two" # x'],
    ['sql', "SELECT id, name FROM users WHERE name = 'a' -- all"],
    ['css', '.a > b { color: #fff; margin: 0 auto; } /* x */'],
    ['html', '<a href="x" class=\'y\'>text "quoted" & more</a><!-- open'],
    ['diff', '--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n same'],
    ['', 'no language at all'],
    ['brainfuck', '++[>+<-]'],
    ['ts', '"unterminated\n\'also\n`and this'],
  ];
  for (const [lang, source] of samples) {
    assert.equal(joined(highlight(source, lang)), source, `${lang}: nothing is lost or added`);
  }
  assert.deepEqual(highlight('', 'ts'), []);
});

test('what makes code readable at a glance is told apart', () => {
  assert.deepEqual(kinds(highlight('const n = count(items) + 42; // total', 'ts')), ['keyword:const', 'function:count', 'number:42', 'comment:// total']);
  assert.deepEqual(kinds(highlight('let s: String = "a\\"b";', 'rust')), ['keyword:let', 'type:String', 'string:"a\\"b"']);
  assert.deepEqual(kinds(highlight('{"key": "value", "on": true}', 'json')), ['property:"key"', 'string:"value"', 'property:"on"', 'literal:true']);
  assert.deepEqual(kinds(highlight('select Name from T where n is null', 'sql')), ['keyword:select', 'keyword:from', 'keyword:where', 'keyword:is', 'literal:null']);
  assert.deepEqual(kinds(highlight('timeout: 30 # seconds', 'yaml')), ['property:timeout', 'number:30', 'comment:# seconds']);
  assert.deepEqual(kinds(highlight('-old\n+new\n same', 'diff')), ['removed:-old\n', 'added:+new\n']);
  assert.deepEqual(kinds(highlight('<p class="a">if</p>', 'html')), ['keyword:<p', 'property:class', 'string:"a"', 'keyword:>', 'keyword:</p>']);
});

test('a word inside a string or a comment is not a keyword', () => {
  assert.deepEqual(kinds(highlight('"return if" // const let', 'js')), ['string:"return if"', 'comment:// const let']);
});

test('an unknown language, and code too long to colour while it is written, stay as they are', () => {
  assert.deepEqual(highlight('if (a) { b(); }', 'nonsense'), [{ text: 'if (a) { b(); }' }]);
  const long = 'const a = 1;\n'.repeat(MAX_HIGHLIGHT_CHARS / 10);
  assert.deepEqual(highlight(long, 'ts'), [{ text: long }]);
});

test('hostile code costs no more than its length', () => {
  const started = Date.now();
  for (const source of ['"'.repeat(15000), '/*'.repeat(9000), '`\\'.repeat(9000), '<'.repeat(15000), 'a='.repeat(9000), `${'('.repeat(9000)}x`]) {
    for (const lang of ['ts', 'python', 'html', 'yaml', 'css', 'bash']) {
      assert.equal(joined(highlight(source, lang)), source);
    }
  }
  assert.ok(Date.now() - started < 2000, `took ${Date.now() - started} ms`);
});

test('a block of a shell is a command a terminal can take, and every block is headed by its language', () => {
  assert.deepEqual(['bash', 'SH', 'zsh', 'powershell', 'console'].map(isShell), [true, true, true, true, true]);
  assert.deepEqual(['', 'ts', 'python', 'dockerfile', 'makefile'].map(isShell), [false, false, false, false, false]);
  assert.deepEqual(['', 'TS', 'rust'].map(languageLabel), ['text', 'ts', 'rust']);
});
