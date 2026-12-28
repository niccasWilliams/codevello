// The editor's problems, read for the chat, and the two entries at the light bulb that
// hand one over. Nothing here answers a problem: it is put next to the prompt, and the
// user sends it or not.

import * as vscode from 'vscode';
import type { Problem, Severity } from '../shared/problems';

export const FIX_COMMAND = 'codevello.fixProblems';
export const EXPLAIN_COMMAND = 'codevello.explainProblems';

/** Hints are not listed in the Problems view, so they are not problems here either. */
function severity(diagnostic: vscode.Diagnostic): Severity | undefined {
  switch (diagnostic.severity) {
    case vscode.DiagnosticSeverity.Error:
      return 'error';
    case vscode.DiagnosticSeverity.Warning:
      return 'warning';
    case vscode.DiagnosticSeverity.Information:
      return 'info';
    default:
      return undefined;
  }
}

function code(diagnostic: vscode.Diagnostic): string | undefined {
  const value = typeof diagnostic.code === 'object' ? diagnostic.code.value : diagnostic.code;
  return value === undefined || value === '' ? undefined : String(value);
}

/** The problems among `diagnostics` of one file, which `shown` names for the user. */
export function problems(
  uri: vscode.Uri,
  diagnostics: readonly vscode.Diagnostic[],
  shown: (file: string) => string,
): Problem[] {
  if (uri.scheme !== 'file') {
    return [];
  }
  const file = shown(uri.fsPath);
  return diagnostics.flatMap((diagnostic): Problem[] => {
    const kind = severity(diagnostic);
    const tool = code(diagnostic);
    return kind === undefined
      ? []
      : [
          {
            file,
            line: diagnostic.range.start.line + 1,
            column: diagnostic.range.start.character + 1,
            severity: kind,
            message: diagnostic.message,
            ...(diagnostic.source === undefined || diagnostic.source === '' ? {} : { source: diagnostic.source }),
            ...(tool === undefined ? {} : { code: tool }),
          },
        ];
  });
}

/** How many problems the Problems view lists for a file. */
export function countIn(uri: vscode.Uri): number {
  return problems(uri, vscode.languages.getDiagnostics(uri), (file) => file).length;
}

/**
 * "Fix with Codevello" and "Explain with Codevello" for the problems under the cursor. As
 * quick fixes they are also in the menu of an entry of the Problems view. Choosing one
 * runs a command of this extension that fills the prompt; it edits nothing.
 */
export class ProblemActions implements vscode.CodeActionProvider {
  static readonly kinds = [vscode.CodeActionKind.QuickFix];

  provideCodeActions(
    document: vscode.TextDocument,
    _range: vscode.Range,
    context: vscode.CodeActionContext,
  ): vscode.CodeAction[] {
    const offered = vscode.workspace.getConfiguration('codevello').get<boolean>('quickFixes', true);
    const listed = context.diagnostics.filter((diagnostic) => severity(diagnostic) !== undefined);
    const inProject = vscode.workspace.getWorkspaceFolder(document.uri) !== undefined;
    // Not in a workspace that is not trusted: the chat does not start there.
    if (!offered || listed.length === 0 || !inProject || document.uri.scheme !== 'file' || !vscode.workspace.isTrusted) {
      return [];
    }
    const action = (title: string, command: string): vscode.CodeAction => {
      const entry = new vscode.CodeAction(title, vscode.CodeActionKind.QuickFix);
      entry.diagnostics = listed;
      entry.command = { title, command, arguments: [document.uri, listed] };
      return entry;
    };
    return [action('Fix with Codevello', FIX_COMMAND), action('Explain with Codevello', EXPLAIN_COMMAND)];
  }
}
