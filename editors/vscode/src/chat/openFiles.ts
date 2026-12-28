// What a file holds as the user sees it, for a program that asks: the text of the editor
// where it has unsaved changes, and the saved file otherwise.

import { promises as fs } from 'node:fs';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { ErrorCode, RpcError } from '../agent/rpc';

/** The program takes messages of 8 MiB, and characters can take several bytes in one. */
const MAX_TEXT_CHARS = 1024 * 1024;

/** The place of a file with every link in it followed, which is how the program names it. */
async function real(file: string): Promise<string> {
  try {
    return await fs.realpath(file);
  } catch {
    // Not saved yet, or gone: then its folder says where it would be.
    const folder = path.dirname(file);
    return folder === file ? file : path.join(await real(folder), path.basename(file));
  }
}

/** The document with unsaved changes to `file`, if there is one. */
export async function unsaved(file: string): Promise<vscode.TextDocument | undefined> {
  const edited = vscode.workspace.textDocuments.filter((document) => document.isDirty && document.uri.scheme === 'file');
  if (edited.length === 0) {
    return undefined;
  }
  const wanted = await real(file);
  for (const document of edited) {
    if ((await real(document.uri.fsPath)) === wanted) {
      return document;
    }
  }
  return undefined;
}

/**
 * The answer to `fs/read_text_file`. A file nobody has unsaved changes to is read only in the
 * project, as the program can do that for itself just as well.
 */
export async function readOpenFile(file: string, project: string): Promise<{ content: string }> {
  const edited = await unsaved(file);
  if (edited !== undefined) {
    const content = edited.getText();
    // Too long to be sent, it must still not pass for the saved file.
    return { content: content.length <= MAX_TEXT_CHARS ? content : `${content.slice(0, MAX_TEXT_CHARS)}\n[The rest of this unsaved file is not shown.]\n` };
  }
  const inside = path.relative(await real(project), await real(file));
  if (inside === '' || inside.startsWith('..') || path.isAbsolute(inside)) {
    throw new RpcError(ErrorCode.InvalidParams, 'The file is not in the project.');
  }
  let content: string;
  try {
    content = await fs.readFile(file, 'utf8');
  } catch {
    throw new RpcError(ErrorCode.InvalidParams, 'The file cannot be read.');
  }
  if (content.length > MAX_TEXT_CHARS) {
    throw new RpcError(ErrorCode.InvalidParams, 'The file is too large to be sent, and has no unsaved changes.');
  }
  return { content };
}
