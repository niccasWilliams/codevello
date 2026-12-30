// What a file holds as the user sees it: which files are shown to the program at all.

import '../standin/editor';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import * as vscode from 'vscode';
import { readOpenFile } from '../../src/chat/openFiles';

test('a file is read in every folder that is open, with what is not saved, and in no other', async (context) => {
  const root = mkdtempSync(join(tmpdir(), 'codevello-files-'));
  context.after(() => rmSync(root, { recursive: true, force: true }));
  const [app, sdk, other] = ['app', 'sdk', 'sdk-private'].map((name) => {
    mkdirSync(join(root, name));
    writeFileSync(join(root, name, 'a.txt'), `saved in ${name}`);
    return join(root, name);
  }) as [string, string, string];
  const file = join(sdk, 'a.txt');
  const read = (path: string): Promise<{ content: string }> => readOpenFile(path, [app, sdk]);

  assert.deepEqual(await read(file), { content: 'saved in sdk' });
  await assert.rejects(read(join(other, 'a.txt')), /no folder that is open/);
  await assert.rejects(read(join(sdk, '..', 'sdk-private', 'a.txt')), /no folder that is open/);

  const documents = vscode.workspace.textDocuments as unknown as unknown[];
  documents.push({ isDirty: true, uri: vscode.Uri.file(file), getText: () => 'typed' });
  context.after(() => void documents.splice(0));
  assert.deepEqual(await read(file), { content: 'typed' });
});
