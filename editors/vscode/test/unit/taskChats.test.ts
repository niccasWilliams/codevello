import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { Task } from '../../src/shared/workbench';
import { handedOf, partOfAction } from '../../src/shared/workbenchMessages';
import { askCodevello } from '../../src/workbench/taskChats';

const HERE = process.platform === 'win32' ? 'C:\\work\\shop\\checkout-service' : '/work/shop/checkout-service';
const THERE = process.platform === 'win32' ? 'C:\\work\\shop\\storefront' : '/work/shop/storefront';

function task(title: string, cwd: string): Task {
  return { title, prompt: `Do: ${title}`, cwd };
}

test('without chats of their own, the task for this folder goes into the prompt unsent and the others wait', async () => {
  const composed: string[] = [];
  const chats = askCodevello({ project: () => HERE, compose: (request) => void composed.push(request) });
  const handed = await chats.start([task('Add lint to storefront', THERE), task('Add lint here', HERE), task('Add lint here again', HERE)]);
  // One window has one prompt: only the first task for its folder is put there.
  assert.deepEqual(handed, ['waiting', 'composed', 'waiting']);
  assert.deepEqual(composed, ['Do: Add lint here']);
});

test('a task for another folder is never put into the prompt of this one', async () => {
  const composed: string[] = [];
  const chats = askCodevello({ project: () => HERE, compose: (request) => void composed.push(request) });
  assert.deepEqual(await chats.start([task('Add lint to storefront', THERE)]), ['waiting']);
  assert.deepEqual(await askCodevello({ project: () => undefined, compose: (request) => void composed.push(request) }).start([task('Add lint here', HERE)]), ['waiting']);
  assert.deepEqual(composed, []);
});

test('what the host says about a task is read strictly: an unknown word means it waits', () => {
  assert.deepEqual(handedOf({ text: 'Done.', handed: ['started', 'composed', 'sent', 7] }), ['started', 'composed', 'waiting', 'waiting']);
  assert.deepEqual(handedOf({ text: 'Done.' }), []);
  assert.deepEqual(handedOf(undefined), []);
});

test('a change is shown in the part where its result is seen', () => {
  assert.equal(partOfAction('repo.align'), 'template');
  assert.equal(partOfAction('repo.keepDifference'), 'template');
  assert.equal(partOfAction('repo.install'), 'map');
  assert.equal(partOfAction('repo.addInclude'), 'map');
  assert.equal(partOfAction('repo.changeVersion'), 'versions');
  assert.equal(partOfAction('repo.saveEnvironment'), 'environment');
  assert.equal(partOfAction('gitlab.retryJob'), 'pipeline');
  assert.equal(partOfAction('git.newBranch'), 'branches');
  assert.equal(partOfAction('gitlab.createMergeRequest'), 'branches');
});
