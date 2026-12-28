// The program this window uses, as the settings and the package say.

import { existsSync, statSync } from 'node:fs';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { type Located, locate } from './locate';

export function program(extensionDir: string): Located {
  const configured = vscode.workspace.getConfiguration('codevello').get<string>('executablePath', '');
  return locate(configured, extensionDir, {
    os: process.platform,
    join: (...parts) => path.join(...parts),
    isAbsolute: (file) => path.isAbsolute(file),
    isFile: (file) => existsSync(file) && statSync(file).isFile(),
  });
}
