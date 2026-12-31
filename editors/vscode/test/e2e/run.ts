// Starts a real VS Code with this extension and the built program, once per scenario.
//
// Nothing of the developer's machine is used: settings, extensions, the program's
// configuration and the project all live in a temporary folder, and the model is the
// scripted one in model.ts. The keychain is never touched, since that model needs no key.

import { downloadAndUnzipVSCode } from '@vscode/test-electron';
import { spawn, spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { BEFORE, FOLDER, GUIDE, MODEL, MODELS, OTHER, SAMPLE, startModel } from './model';
import { serve } from './shots';

/** The extension to run: this checkout, or a folder an editor installed a package into. */
const EXTENSION = resolve(process.env['CODEVELLO_E2E_EXTENSION'] ?? join(__dirname, '../..'));
/** What `npm run test:e2e` runs. `readme` only takes the picture for the README, when named. */
const SCENARIOS = ['turn', 'changes', 'settings', 'chats', 'several', 'elsewhere', 'untrusted', 'noFolder', 'gitlab', 'workbench', 'world', 'worldFlat', 'pyproject', 'reload'] as const;
/** How many editors one scenario may start, one after the other, on the same folder. */
const MAX_STARTS = 2;
/** Which editor to download: `stable`, or a version such as the oldest the manifest allows. */
const EDITOR = process.env['CODEVELLO_E2E_VSCODE'] ?? 'stable';
/** Where the downloaded editor is kept between runs; by default next to the extension. */
const CACHE = process.env['CODEVELLO_E2E_CACHE'];

/** The program to test: the one named, or the one packed into the extension. */
function program(): string | undefined {
  const named = process.env['CODEVELLO_E2E_PROGRAM'];
  if (named !== undefined && named !== '') {
    if (!existsSync(named)) {
      throw new Error(`CODEVELLO_E2E_PROGRAM names no file: ${named}`);
    }
    return resolve(named);
  }
  const packed = join(EXTENSION, 'bin', process.platform === 'win32' ? 'codevello.exe' : 'codevello');
  if (!existsSync(packed)) {
    throw new Error('Build the program and set CODEVELLO_E2E_PROGRAM to it, or put it into bin/.');
  }
  return undefined;
}

function settings(scenario: string, executable: string | undefined): Record<string, unknown> {
  return {
    ...(executable === undefined ? {} : { 'codevello.executablePath': executable }),
    // The untrusted scenario wants the restricted window itself, not the question about it.
    'security.workspace.trust.enabled': scenario === 'untrusted',
    'security.workspace.trust.startupPrompt': 'never',
    'security.workspace.trust.banner': 'never',
    'telemetry.telemetryLevel': 'off',
    'update.mode': 'none',
    'extensions.autoUpdate': false,
    'workbench.startupEditor': 'none',
    // The editor's own assistant would open beside the view under test.
    'chat.disableAIFeatures': true,
    'workbench.secondarySideBar.defaultVisibility': 'hidden',
    'workbench.tips.enabled': false,
    'window.restoreWindows': 'none',
    // The picture is narrow, and the strips beside the text would cover the end of its lines.
    ...(scenario === 'readme' ? { 'editor.minimap.enabled': false, 'diffEditor.renderOverviewRuler': false } : {}),
  };
}

/** A port of this machine that nothing listens on, for the editor's debugging port. */
function freePort(): Promise<number> {
  return new Promise((done, failed) => {
    const probe = createServer();
    probe.on('error', failed);
    probe.listen(0, '127.0.0.1', () => {
      const address = probe.address();
      probe.close(() => (typeof address === 'object' && address !== null ? done(address.port) : failed(new Error('no port'))));
    });
  });
}

/** More than any scenario takes on a slow machine. */
const EDITOR_TIMEOUT_MS = 8 * 60_000;
/** What an editor gets to close once the steps have ended. */
const CLOSING_TIMEOUT_MS = 30_000;

/** Where a process that does not end is waiting; only macOS brings a tool for that along. */
function whereItWaits(pid: number | undefined): string {
  if (process.platform !== 'darwin' || pid === undefined) {
    return '';
  }
  const seen = spawnSync('sample', [String(pid), '2', '-mayDie'], { encoding: 'utf8', timeout: 30_000 });
  const lines = (seen.stdout ?? '').split('\n');
  const from = lines.findIndex((line) => line.startsWith('Call graph'));
  return lines.slice(Math.max(from, 0), Math.max(from, 0) + 60).join('\n');
}

/**
 * Starts the editor and waits for its end. The usual test launcher always switches
 * workspace trust off, which is the very thing one scenario is about.
 *
 * What the steps came to is in the file `result`. On macOS the editor now and then stays open
 * although its extension host has ended; it is closed then, and says where it was waiting.
 */
async function launch(editor: string, args: string[], env: Record<string, string>, result: string): Promise<void> {
  rmSync(result, { force: true });
  const inherited = { ...process.env };
  // Set inside an editor's own terminal, it would make the editor start as plain Node.
  delete inherited['ELECTRON_RUN_AS_NODE'];
  const child = spawn(editor, args, { env: { ...inherited, ...env, CODEVELLO_E2E_RESULT: result }, stdio: 'inherit' });
  const started = Date.now();
  let ended: number | undefined;
  let closed: 'late' | 'stuck' | undefined;
  const timer = setInterval(() => {
    if (closed !== undefined) {
      return;
    }
    if (ended === undefined && existsSync(result)) {
      ended = Date.now();
    }
    if (ended !== undefined && Date.now() - ended > CLOSING_TIMEOUT_MS) {
      closed = 'stuck';
      console.log(`  --  the editor did not close within ${CLOSING_TIMEOUT_MS / 1000} seconds after the steps\n${whereItWaits(child.pid)}`);
      child.kill('SIGKILL');
    } else if (Date.now() - started > EDITOR_TIMEOUT_MS) {
      closed = 'late';
      child.kill('SIGKILL');
    }
  }, 500);
  const code = await new Promise<number | null>((done, failed) => {
    child.on('error', failed);
    child.on('exit', done);
  }).finally(() => clearInterval(timer));
  if (closed === 'late') {
    throw new Error(`the editor was still open after ${EDITOR_TIMEOUT_MS / 60_000} minutes; what failed is above`);
  }
  const said = existsSync(result) ? readFileSync(result, 'utf8') : 'nothing';
  if (said !== 'passed' || (closed === undefined && code !== 0)) {
    throw new Error(`the run in the editor failed (exit code ${String(code)}, the steps said: ${said})`);
  }
}

/** Puts the steps that outlive a reload into an extension of their own; see reload.ts. */
function driver(folder: string): string {
  mkdirSync(folder, { recursive: true });
  copyFileSync(join(__dirname, 'reload.js'), join(folder, 'reload.js'));
  writeFileSync(join(folder, 'package.json'), JSON.stringify({ name: 'reload-steps', publisher: 'example', version: '0.0.0', engines: { vscode: '^1.90.0' }, activationEvents: ['onStartupFinished'], main: './reload.js' }));
  return folder;
}

async function scenario(name: string, baseUrl: string, editor: string, executable: string | undefined): Promise<void> {
  // The path as the system spells it: on macOS the temporary folder is reached through a
  // link, and on Windows its name may be given in the short 8.3 form.
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), 'codevello-e2e-')));
  const at = (...parts: string[]): string => join(root, ...parts);
  // The picture for the README shows a project one could have, under a name one could give it.
  const readme = name === 'readme';
  const project = readme ? SAMPLE.folder : FOLDER;
  for (const dir of ['user/User', 'extensions', 'config', project]) {
    mkdirSync(at(dir), { recursive: true });
  }
  writeFileSync(at('user/User/settings.json'), JSON.stringify(settings(name, executable), null, 2));
  if (readme) {
    for (const [file, content] of Object.entries(SAMPLE.files)) {
      mkdirSync(dirname(at(project, file)), { recursive: true });
      writeFileSync(at(project, file), content);
    }
  } else {
    writeFileSync(at(project, GUIDE), `# Guide\n\n${BEFORE}\n`);
  }
  if (name === 'elsewhere') {
    // Another repository beside the project, which nobody has opened.
    mkdirSync(at(OTHER.folder, '.git'), { recursive: true });
    writeFileSync(at(OTHER.folder, OTHER.file), OTHER.text);
  }
  const connection = SAMPLE.connection;
  writeFileSync(
    at('config/config.toml'),
    [
      `active_profile = "${connection}"`,
      '',
      `[profiles.${connection}]`,
      'provider = "openai_compatible"',
      `base_url = "${baseUrl}"`,
      `model = "${MODEL}"`,
      'auth_type = "none"',
      '',
    ].join('\n'),
  );
  const shots = process.env['CODEVELLO_E2E_SHOTS'];
  // Loopback only, on a port of its own, and gone with the editor.
  const port = await freePort();
  const stopServing = serve(at('asked'), port, shots === undefined ? undefined : resolve(shots));
  // A scenario that is about what outlives the editor asks for another one when it ends.
  const again = at('again');
  try {
    for (let starts = 0; starts === 0 || (existsSync(again) && starts < MAX_STARTS); starts += 1) {
      rmSync(again, { force: true });
      await launch(
        editor,
        [
          ...(name === 'noFolder' ? [] : [at(project)]),
          `--user-data-dir=${at('user')}`,
          `--extensions-dir=${at('extensions')}`,
          `--extensionDevelopmentPath=${EXTENSION}`,
          ...(name === 'reload' ? [`--extensionDevelopmentPath=${driver(at('driver'))}`] : [`--extensionTestsPath=${join(__dirname, 'suite.js')}`]),
          // The untrusted scenario needs a window that really is restricted.
          ...(name === 'untrusted' ? [] : ['--disable-workspace-trust']),
          '--no-sandbox',
          // The world of the map is the one thing drawn in three dimensions. One editor draws it
          // with a graphics system made of software, as every machine has one, and one is
          // started without any, as far as the system lets it, to see the words in its place.
          ...(name === 'world' ? ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'] : name === 'worldFlat' ? ['--disable-gpu', '--disable-3d-apis'] : ['--disable-gpu']),
          '--disable-gpu-sandbox',
          '--disable-updates',
          '--skip-welcome',
          '--skip-release-notes',
          '--no-cached-data',
          `--remote-debugging-port=${port}`,
          // The picture has two device pixels to the point. The view is a page of its own,
          // which a density only emulated for the window around it does not reach.
          ...(readme ? ['--force-device-scale-factor=2'] : []),
        ],
        {
          CODEVELLO_CONFIG_DIR_PATH: at('config'),
          CODEVELLO_E2E_SCENARIO: name,
          CODEVELLO_E2E_PROJECT: at(project),
          CODEVELLO_E2E_MODEL_URL: baseUrl,
          CODEVELLO_E2E_ASKED: at('asked'),
          CODEVELLO_E2E_NODE: process.execPath,
          CODEVELLO_E2E_PACKED: executable === undefined ? 'yes' : 'no',
          ...(shots === undefined ? {} : { CODEVELLO_E2E_SHOTS: resolve(shots) }),
        },
        at('result'),
      );
    }
    if (existsSync(again)) {
      throw new Error(`the scenario ${name} asked for more than ${MAX_STARTS} editors`);
    }
  } finally {
    stopServing();
    try {
      rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    } catch {
      // On Windows the editor may still hold a file for a moment; the system clears the rest.
    }
  }
}

async function main(): Promise<void> {
  const executable = program();
  const chosen = process.argv.slice(2);
  const editor = await downloadAndUnzipVSCode({
    version: EDITOR,
    ...(CACHE === undefined ? {} : { cachePath: resolve(CACHE) }),
  });
  // The picture shows a model that names its context window, as most endpoints do.
  const model = await startModel(MODELS);
  try {
    for (const name of chosen.length === 0 ? SCENARIOS : chosen) {
      console.log(`\n=== scenario: ${name} ===`);
      await scenario(name, model.baseUrl, editor, executable);
    }
  } finally {
    model.close();
  }
}

main().catch((error: unknown) => {
  console.error(error);
  process.exit(1);
});

