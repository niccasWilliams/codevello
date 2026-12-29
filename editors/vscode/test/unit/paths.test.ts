import assert from 'node:assert/strict';
import { test } from 'node:test';
import { samePath } from '../../src/shared/paths';

test('the editor and the program may spell the same file differently', () => {
  // [platform, as the program names it, as the editor does, the same file]
  const cases: readonly (readonly [string, string, string, boolean])[] = [
    ['win32', 'C:\\work\\app\\.gitlab-ci.yml', 'c:\\work\\app\\.gitlab-ci.yml', true],
    ['win32', 'C:/work/App/a.yml', 'c:\\work\\app\\a.yml', true],
    ['win32', 'C:\\work\\a.yml', 'd:\\work\\a.yml', false],
    ['darwin', '/Work/a.yml', '/work/a.yml', true],
    ['linux', '/Work/a.yml', '/work/a.yml', false],
    ['linux', '/work/a\\b.yml', '/work/a/b.yml', false],
  ];
  for (const [platform, one, other, same] of cases) {
    assert.equal(samePath(one, other, platform), same, `${platform}: ${one} and ${other}`);
  }
});
