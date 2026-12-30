// Help with GitLab pipeline files, in the editor: a project, and beside it the repository its
// jobs come from. No model is asked and no chat is opened.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import * as vscode from 'vscode';

/** What this scenario uses of the suite. */
export interface Tools {
  readonly until: <T>(what: string, probe: () => T | undefined | false | Promise<T | undefined | false>) => Promise<T>;
  readonly shot: (name: string, size?: { width: number; height: number; scale: number; withoutTitle?: boolean }) => Promise<void>;
  /** Presses a key where the focus is. */
  readonly key: (name: string) => Promise<unknown>;
  /** Presses the pointer on something of the window. */
  readonly click: (selector: string) => Promise<unknown>;
  readonly theme: (name: string) => Promise<void>;
}

const SIZE = { width: 1180, height: 720, scale: 2, withoutTitle: true };

const PYTHON = `# Jobs for Python projects.
variables:
  PIP_CACHE_DIR: "$CI_PROJECT_DIR/.cache/pip"

# Installs the packages a project names, then runs what the job says.
.python:
  image: registry.example.com/python:3.12
  before_script:
    - pip install -r requirements.txt

# Runs the tests and keeps the report.
.python-test:
  extends: .python
  stage: test
  script:
    - pytest --junitxml=report.xml
  artifacts:
    reports:
      junit: report.xml
`;

const DEPLOY = `spec:
  inputs:
    environment:
      description: "Where to deploy to"
      options: [staging, production]
    replicas:
      type: number
      default: 2
---
"deploy-$[[ inputs.environment ]]":
  stage: deploy
  script:
    - ./deploy --to $[[ inputs.environment ]] --replicas $[[ inputs.replicas ]]
`;

const PIPELINE = `stages: [build, test, deploy]

include:
  - project: platform/ci-modules
    ref: v1.0.0
    file: /python.yml
  - project: platform/ci-modules
    ref: v1.0.0
    file: /deploy.yml
    inputs:
      environment: staging

variables:
  APP: storefront

package:
  stage: build
  script:
    - |
      if [ -n "$CI_COMMIT_TAG" ]; then
        echo "Release $APP $CI_COMMIT_TAG"
      fi
    - python -m build && ls -l dist

unit:
  extends: .python-test
  needs: [package]
`;

function git(folder: string, ...args: string[]): void {
  execFileSync('git', ['-C', folder, '-c', 'user.name=Test', '-c', 'user.email=test@example.com', '-c', 'commit.gpgsign=false', ...args], { stdio: 'ignore' });
}

function repository(folder: string, address: string, files: Readonly<Record<string, string>>): void {
  mkdirSync(folder, { recursive: true });
  git(folder, 'init', '--quiet', '--initial-branch=main');
  git(folder, 'remote', 'add', 'origin', address);
  for (const [name, content] of Object.entries(files)) {
    writeFileSync(join(folder, name), content);
  }
  git(folder, 'add', '--', ...Object.keys(files));
  git(folder, 'commit', '--quiet', '--message', 'First');
}

const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));
const labels = (list: vscode.CompletionList): string[] => list.items.map((entry) => (typeof entry.label === 'string' ? entry.label : entry.label.label));

export async function gitlab({ until, shot, key, click, theme }: Tools): Promise<void> {
  const project = process.env['CODEVELLO_E2E_PROJECT'] ?? '';
  const beside = join(dirname(project), 'repos');
  repository(join(beside, 'ci-modules'), 'https://git.example.com/platform/ci-modules.git', { 'python.yml': PYTHON, 'deploy.yml': DEPLOY });
  git(join(beside, 'ci-modules'), 'tag', 'v1.0.0');
  // The next version needs one more input, which must not be offered for the one asked for.
  writeFileSync(join(beside, 'ci-modules', 'deploy.yml'), DEPLOY.replace('    replicas:', '    region:\n    replicas:'));
  git(join(beside, 'ci-modules'), 'commit', '--quiet', '--all', '--message', 'Second');
  git(join(beside, 'ci-modules'), 'tag', 'v1.1.0');
  repository(project, 'git@git.example.com:shop/storefront.git', { '.gitlab-ci.yml': PIPELINE });
  const uri = vscode.Uri.file(join(project, '.gitlab-ci.yml'));
  const hints = (): string[] => vscode.languages.getDiagnostics(uri).map((entry) => JSON.stringify(entry.code).replaceAll('"', ''));

  const document = await vscode.workspace.openTextDocument(uri);
  const editor = await vscode.window.showTextDocument(document);
  // The modules are nowhere the program looks yet: that is said, and nothing is called wrong.
  await until('the hint about the missing repository', () => hints().length > 0);
  assert.deepEqual(hints(), ['include-not-read', 'include-not-read']);
  const settings = vscode.workspace.getConfiguration('codevello.gitlab');
  await settings.update('roots', [beside], vscode.ConfigurationTarget.Global);
  await until('no hint once the folder is named', () => hints().length === 0);

  const at = (what: string, after = 0): vscode.Position => document.positionAt(document.getText().indexOf(what) + after);
  const suggested = async (place: vscode.Position): Promise<vscode.CompletionList> =>
    vscode.commands.executeCommand<vscode.CompletionList>('vscode.executeCompletionItemProvider', uri, place);
  const goTo = async (place: vscode.Position): Promise<void> => {
    editor.selection = new vscode.Selection(place, place);
    editor.revealRange(new vscode.Range(place, place), vscode.TextEditorRevealType.InCenterIfOutsideViewport);
    // The window takes the place over a moment later, and a key must not come before that.
    await pause(300);
  };

  const refill = async (text: string): Promise<void> => {
    await editor.edit((change) => change.replace(new vscode.Range(new vscode.Position(0, 0), document.positionAt(document.getText().length)), text));
  };
  // Under `inputs`, a new line is enough for a list. Whoever wants a blank line presses Enter
  // twice and gets one: nothing is taken that nobody chose.
  const inputs = 'environment: staging';
  await goTo(at(inputs, inputs.length));
  await vscode.commands.executeCommand('workbench.action.focusActiveEditorGroup');
  await key('Enter');
  await pause(1500);
  await shot('list-dark', SIZE);
  await key('Enter');
  await until('a blank line', () => /environment: staging\n *\n *\n/.test(document.getText()));
  await pause(1500);
  await key('Escape');
  assert.ok(!document.getText().includes('replicas'), 'nothing was taken');
  await refill(PIPELINE);
  // An arrow key chooses, first the name of the input and then its value.
  await goTo(at(inputs, inputs.length));
  await key('Enter');
  await pause(1500);
  await key('ArrowDown');
  await key('Enter');
  await until('the name of the input', () => document.getText().includes('environment: staging\n      replicas: '));
  await pause(1500);
  await key('ArrowDown');
  await key('Enter');
  await until('its value', () => document.getText().includes('environment: staging\n      replicas: 2\n'));
  await refill(PIPELINE);
  // So does a letter.
  await goTo(at(inputs, inputs.length));
  await key('Enter');
  await pause(1500);
  await vscode.commands.executeCommand('type', { text: 'r' });
  await pause(900);
  await key('Enter');
  await until('the input that was typed', () => document.getText().includes('environment: staging\n      replicas: '));
  await key('Escape');
  await refill(PIPELINE);
  // A list that was closed and then asked for has its first entry selected, as always.
  await goTo(at(inputs, inputs.length));
  await key('Enter');
  await pause(1500);
  await key('Escape');
  await vscode.commands.executeCommand('editor.action.triggerSuggest');
  await pause(1500);
  await key('Enter');
  await until('the first entry of a list that was asked for', () => document.getText().includes('environment: staging\n      replicas: '));
  await key('Escape');

  // A click into an empty line opens the list as well, and a click takes an entry of it.
  await refill('x:\n  script: [y]\n  \n');
  await goTo(new vscode.Position(0, 0));
  await pause(900);
  await click('.editor-instance .view-line:nth-child(3)');
  await until('the cursor where the click was', () => editor.selection.active.line === 2);
  await pause(1500);
  await shot('click-dark', SIZE);
  await click('.suggest-widget .monaco-list-row[data-index="2"]');
  await until('the keyword that was clicked', () => /\n {2}[a-z_]+/.test(document.getText().split('[y]')[1] ?? ''));
  await key('Escape');

  // The light bulb at a version offers the others.
  await refill(PIPELINE);
  await goTo(at('v1.0.0', 2));
  await pause(1500);
  await click('.editor-instance .lightBulbWidget');
  await pause(900);
  await key('Enter');
  await pause(1500);
  await shot('versions-dark', SIZE);
  await key('Enter');
  await until('the other version', () => document.getText() === PIPELINE.replace('v1.0.0', 'v1.1.0'));
  await refill(PIPELINE);

  // In a job, the list has its keywords.
  await goTo(at('needs: [package]', 'needs: [package]'.length));
  await key('Enter');
  await pause(1500);
  await shot('job-dark', SIZE);
  await key('Escape');
  await refill(PIPELINE);
  // What is missing stands above the include, and a click makes fields of it.
  await refill(PIPELINE.replace('    inputs:\n      environment: staging\n', ''));
  const lenses = async (): Promise<vscode.Command[]> => {
    const found = await vscode.commands.executeCommand<vscode.CodeLens[]>('vscode.executeCodeLensProvider', uri);
    return found.flatMap((lens) => (lens.command === undefined ? [] : [lens.command]));
  };
  const titled = async (title: string): Promise<vscode.Command | undefined> => (await lenses()).find((command) => command.title === title);
  await until('the missing input', async () => (await titled('1 required input missing: environment')) !== undefined);
  await pause(1500);
  await goTo(at('/deploy.yml'));
  await shot('missing-dark', SIZE);
  const missing = await titled('1 required input missing: environment');
  await vscode.commands.executeCommand(missing?.command ?? '', ...((missing?.arguments ?? []) as unknown[]));
  await until('the field with its first value', () => document.getText().includes('file: /deploy.yml\n    inputs:\n      environment: staging\n'));
  await shot('fields-dark', SIZE);
  await key('Escape');
  await vscode.commands.executeCommand('leaveSnippet');
  await refill(PIPELINE);
  // A new line in a script opens nothing, or the next Enter would write what nobody wanted.
  await goTo(at('ls -l dist', 'ls -l dist'.length));
  await key('Enter');
  await pause(1000);
  await key('Enter');
  await until('two empty lines', () => /ls -l dist\n[ -]*\n[ -]*\n/.test(document.getText()));
  await refill(PIPELINE);

  // Typed the way a hand does, so that the list opens by itself and keeps up with the word.
  const end = document.positionAt(document.getText().length);
  await goTo(end);
  for (const letter of '\nsmoke:') {
    await vscode.commands.executeCommand('type', { text: letter });
  }
  await vscode.commands.executeCommand('editor.action.insertLineAfter');
  if (!document.getText().endsWith('\n  ')) {
    await vscode.commands.executeCommand('type', { text: '  ' });
  }
  for (const letter of 'extends: .py') {
    await vscode.commands.executeCommand('type', { text: letter });
  }
  const offered = labels(await suggested(editor.selection.active));
  assert.ok(offered.includes('.python') && offered.includes('.python-test'), offered.join(' '));
  // The list is open by itself, and Enter takes its first entry.
  await pause(1500);
  await key('Enter');
  await until('the chosen template', () => document.getText().endsWith('  extends: .python'));

  for (const [name, look] of [['light', 'Default Light Modern'], ['dark', 'Default Dark Modern']] as const) {
    await theme(look);
    // Back to the half word, whose list is what the picture is to show.
    const last = document.positionAt(document.getText().length);
    const word = document.positionAt(document.getText().lastIndexOf('.py'));
    await editor.edit((change) => change.replace(new vscode.Range(word, last), '.py'));
    await goTo(document.positionAt(document.getText().length));
    editor.revealRange(editor.selection, vscode.TextEditorRevealType.InCenter);
    await pause(1500);
    await vscode.commands.executeCommand('editor.action.triggerSuggest');
    await pause(900);
    if (name === 'light') {
      await vscode.commands.executeCommand('toggleSuggestionDetails');
    }
    await shot(`suggest-${name}`, SIZE);
  }
  await editor.edit((change) => change.insert(document.positionAt(document.getText().length), 'thon'));

  // Another extension may explain the same place: each of them is read.
  const hovers = await vscode.commands.executeCommand<vscode.Hover[]>('vscode.executeHoverProvider', uri, at('unit:', 1));
  const shown = hovers.flatMap((hover) => hover.contents.map((part) => (part as vscode.MarkdownString).value)).join('\n');
  assert.match(shown, /before_script: +# platform\/ci-modules python\.yml:8/);
  for (const [name, look] of [['light', 'Default Light Modern'], ['dark', 'Default Dark Modern']] as const) {
    await theme(look);
    await goTo(at('unit:', 1));
    await vscode.commands.executeCommand('editor.action.showHover');
    await pause(900);
    await shot(`hover-${name}`, SIZE);
  }

  await vscode.commands.executeCommand('editor.action.hideHover');

  // A mistake is marked where it is, and says what was probably meant.
  await editor.edit((change) => change.replace(new vscode.Range(at('.python-test'), at('.python-test', 12)), '.python-tets'));
  await until('the hint about the unknown template', () => hints().includes('unknown-job'));
  await goTo(at('.python-tets', 3));
  await vscode.commands.executeCommand('editor.action.marker.next');
  await pause(900);
  await shot('hint-dark', SIZE);
  await theme('Default Light Modern');
  await shot('hint-light', SIZE);
  await vscode.commands.executeCommand('closeMarkersNavigation');
  const wrong = new vscode.Range(at('.python-tets'), at('.python-tets', 3));
  const actions = await vscode.commands.executeCommand<vscode.CodeAction[]>('vscode.executeCodeActionProvider', uri, wrong);
  const right = actions.find((action) => action.title === 'Change to ".python-test"')?.command;
  await vscode.commands.executeCommand(right?.command ?? '', ...((right?.arguments ?? []) as unknown[]));
  await until('the name that was meant', () => !document.getText().includes('.python-tets'));
  // What was typed above is no whole job: the template leaves the script to it, and that is said.
  await until('only the hint about the other job', () => hints().join() === 'job-without-script');

  // The definition is in a tag of another repository, shown as it is there.
  await goTo(at('.python-test', 3));
  await vscode.commands.executeCommand('editor.action.revealDefinition');
  await until('the module', () => vscode.window.activeTextEditor?.document.uri.scheme === 'codevello-gitlab');
  assert.equal(vscode.window.activeTextEditor?.document.getText(), PYTHON);
  await pause(900);
  await shot('definition-light', SIZE);
  await theme('Default Dark Modern');
  await shot('definition-dark', SIZE);

  await settings.update('enabled', false, vscode.ConfigurationTarget.Global);
  await until('no suggestion with the help switched off', async () => !(await suggested(at('.python-test', 3))).items.some((entry) => typeof entry.label !== 'string' && entry.label.label === '.python'));
  console.log('  ok  gitlab');
}
