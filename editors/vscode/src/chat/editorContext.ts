// The file and the selection in the active editor, offered to a prompt as context.

import * as vscode from 'vscode';
import { selectedLines } from '../shared/lines';
import type { EditorContext } from '../shared/model';
import { countIn } from './problems';

/** Unsaved text up to this size is sent along; beyond it the agent reads the saved file. */
const MAX_SUPPLIED_CHARS = 256 * 1024;

export interface PromptBlock {
  readonly [key: string]: unknown;
}

function fileEditor(): vscode.TextEditor | undefined {
  const editor = vscode.window.activeTextEditor;
  return editor?.document.uri.scheme === 'file' ? editor : undefined;
}

function label(uri: vscode.Uri): string {
  return vscode.workspace.asRelativePath(uri, false).replace(/\\/g, '/');
}

export function current(): EditorContext {
  const editor = fileEditor();
  if (editor === undefined) {
    return {};
  }
  const file = label(editor.document.uri);
  const found = countIn(editor.document.uri);
  const context = { file, ...(found === 0 ? {} : { fileProblems: found }) };
  if (editor.selection.isEmpty) {
    return context;
  }
  const [first, last] = selectedLines(editor.selection);
  return { ...context, selection: first === last ? `${file}:${first}` : `${file}:${first}-${last}` };
}

/**
 * The blocks that carry the chosen context. A selection travels as text, because it is what
 * the user sees; a whole file travels as a link, which the agent reads under its own rules,
 * unless it has unsaved changes.
 */
export function blocks(withFile: boolean, withSelection: boolean): { blocks: PromptBlock[]; labels: string[] } {
  const editor = fileEditor();
  const result: PromptBlock[] = [];
  const labels: string[] = [];
  if (editor === undefined) {
    return { blocks: result, labels };
  }
  const { document, selection } = editor;
  const uri = document.uri.toString();
  const context = current();
  if (withSelection && !selection.isEmpty && context.selection !== undefined) {
    const [first, last] = selectedLines(selection);
    const selected = document.getText(selection);
    if (selected.length <= MAX_SUPPLIED_CHARS) {
      result.push({ type: 'resource', resource: { uri: `${uri}#L${first}-L${last}`, text: selected } });
      labels.push(context.selection);
    }
  }
  if (withFile && context.file !== undefined) {
    const unsaved = document.isDirty ? document.getText() : undefined;
    if (unsaved !== undefined && unsaved.length <= MAX_SUPPLIED_CHARS) {
      result.push({ type: 'resource', resource: { uri, text: unsaved } });
      labels.push(`${context.file} (unsaved)`);
    } else {
      result.push({ type: 'resource_link', uri, name: context.file });
      labels.push(context.file);
    }
  }
  return { blocks: result, labels };
}
