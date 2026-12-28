import assert from 'node:assert/strict';
import { test } from 'node:test';
import { type Block, type Inline, inline, parse } from '../../src/shared/markdown';

/** The tree in a compact form that reads like the text it came from. */
function show(nodes: readonly Inline[]): string {
  return nodes
    .map((node) => {
      switch (node.t) {
        case 'text':
          return node.text;
        case 'code':
          return `<code:${node.text}>`;
        case 'break':
          return '<br>';
        case 'link':
          return `<a:${node.href}:${show(node.children)}>`;
        default:
          return `<${node.t}:${show(node.children)}>`;
      }
    })
    .join('');
}

function outline(blocks: readonly Block[]): string[] {
  return blocks.map((block) => {
    switch (block.t) {
      case 'paragraph':
        return `p ${show(block.children)}`;
      case 'heading':
        return `h${block.level} ${show(block.children)}`;
      case 'code':
        return `code[${block.lang}] ${block.text}`;
      case 'list':
        return `${block.ordered ? `ol@${block.start}` : 'ul'} ${block.items.map((item) => `(${outline(item).join(' | ')})`).join('')}`;
      case 'quote':
        return `quote (${outline(block.children).join(' | ')})`;
      case 'rule':
        return 'rule';
      case 'table':
        return `table ${block.head.map(show).join(',')} / ${block.rows.map((row) => row.map(show).join(',')).join(';')}`;
    }
  });
}

test('inline marks', () => {
  // (source, tree)
  const cases: [string, string][] = [
    ['plain', 'plain'],
    ['**bold** and *it* and ~~gone~~', '<strong:bold> and <em:it> and <del:gone>'],
    ['__bold__ _it_', '<strong:bold> <em:it>'],
    ['**a *b* c**', '<strong:a <em:b> c>'],
    ['`a * b` then `` c`d ``', '<code:a * b> then <code:c`d>'],
    ['snake_case_name and 2 * 3 * 4', 'snake_case_name and 2 * 3 * 4'],
    ['**open only', '**open only'],
    ['a \\* b \\_ c', 'a * b _ c'],
    ['one\ntwo', 'one<br>two'],
    ['[docs](https://example.com/a_b)', '<a:https://example.com/a_b:docs>'],
    ['see https://example.com/x, then', 'see <a:https://example.com/x:https://example.com/x>, then'],
  ];
  for (const [source, tree] of cases) {
    assert.equal(show(inline(source)), tree, source);
  }
});

test('a link leads only to the web or a mailbox', () => {
  const cases: [string, string][] = [
    ['[x](javascript:alert(1))', 'x (javascript:alert(1))'],
    ['[x](command:workbench.action.terminal.new)', 'x (command:workbench.action.terminal.new)'],
    ['[x](vscode://file/etc/passwd)', 'x (vscode://file/etc/passwd)'],
    ['[x](file:///etc/passwd)', 'x (file:///etc/passwd)'],
    ['[x](data:text/html,hi)', 'x (data:text/html,hi)'],
    ['[mail](mailto:a@example.com)', '<a:mailto:a@example.com:mail>'],
  ];
  for (const [source, tree] of cases) {
    assert.equal(show(inline(source)), tree, source);
  }
});

test('markup in an answer stays text', () => {
  const blocks = parse('<img src=x onerror=alert(1)>\n\n<script>alert(1)</script>');
  assert.deepEqual(outline(blocks), ['p <img src=x onerror=alert(1)>', 'p <script>alert(1)</script>']);
});

test('blocks', () => {
  const source = [
    '# Title',
    'First line',
    'second line',
    '',
    '- one',
    '- two',
    '  - nested',
    '',
    '3. three',
    '4. four',
    '',
    '> quoted',
    '> more',
    '',
    '---',
    '```rust',
    'fn main() {}',
    '```',
    '| a | b |',
    '|---|---|',
    '| 1 | `2` |',
  ].join('\n');
  assert.deepEqual(outline(parse(source)), [
    'h1 Title',
    'p First line<br>second line',
    'ul (p one)(p two | ul (p nested))',
    'ol@3 (p three)(p four)',
    'quote (p quoted<br>more)',
    'rule',
    'code[rust] fn main() {}',
    'table a,b / 1,<code:2>',
  ]);
});

test('a fence that is still open, as while streaming, runs to the end', () => {
  assert.deepEqual(outline(parse('Look:\n```ts\nconst a = 1;\n**not bold**')), [
    'p Look:',
    'code[ts] const a = 1;\n**not bold**',
  ]);
  assert.deepEqual(outline(parse('~~~\na\n```\nb\n~~~\nafter')), ['code[] a\n```\nb', 'p after']);
});

test('hostile nesting and length end as text instead of deep recursion', () => {
  const deep = `${'> '.repeat(500)}x`;
  assert.equal(JSON.stringify(parse(deep)).includes('x'), true);
  const stars = '*a '.repeat(20_000);
  assert.equal(show(inline(stars)).length, stars.length);
  assert.deepEqual(parse(''), []);
});

test('a list of tasks says which are done, and a plain item among them is neither', () => {
  const [list] = parse(['- [x] Raise the timeout', '- [ ] Update the guide', '- [X] Tell the team', '- plain', '- [y] not a box'].join('\n'));
  assert.ok(list?.t === 'list');
  assert.deepEqual(list.tasks, [true, false, true, null, null]);
  assert.deepEqual(outline([list]), ['ul (p Raise the timeout)(p Update the guide)(p Tell the team)(p plain)(p [y] not a box)']);
  const [plain] = parse('- one\n- two');
  assert.ok(plain?.t === 'list');
  assert.equal(plain.tasks, undefined, 'a list without boxes carries none');
});

test('the columns of a table stand where its second line puts them', () => {
  const [table] = parse(['| File | Lines | State |', '|:---|---:|:---:|', '| a.rs | 120 | ok |'].join('\n'));
  assert.ok(table?.t === 'table');
  assert.deepEqual(table.align, ['left', 'right', 'center']);
  const [unset] = parse(['| a | b |', '|---|---|', '| 1 | 2 |'].join('\n'));
  assert.ok(unset?.t === 'table');
  assert.equal(unset.align, undefined);
});
