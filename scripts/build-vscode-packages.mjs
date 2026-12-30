#!/usr/bin/env node
// Packs the VS Code extension once per platform, each with that platform's release binary
// inside: the same files the npm packages are made from, licences included.
//   usage: node scripts/build-vscode-packages.mjs <binaries-dir> <output-dir> [<platform>...]
// expects <binaries-dir>/<rust-target>/ with codevello[.exe] and the licence files of the
// archive, and `npm ci` done in editors/vscode. Without platforms, all are packed.
// Run it on Linux or macOS: a package made on Windows loses the executable bit of the program.
import { spawnSync } from 'node:child_process';
import { appendFileSync, chmodSync, copyFileSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { TARGETS, executableName } from './release-targets.mjs';

const [binariesArg, outputArg, ...only] = process.argv.slice(2);
if (!binariesArg || !outputArg) {
  console.error('usage: build-vscode-packages.mjs <binaries-dir> <output-dir> [<platform>...]');
  process.exit(1);
}
if (process.platform === 'win32') {
  console.error('build-vscode-packages: run on Linux or macOS, where the executable bit survives');
  process.exit(1);
}

const binariesDir = resolve(binariesArg);
const outputDir = resolve(outputArg);
const extensionDir = fileURLToPath(new URL('../editors/vscode/', import.meta.url));
const manifest = JSON.parse(readFileSync(join(extensionDir, 'package.json'), 'utf8'));
const LICENCES = [
  'LICENSE-MIT',
  'LICENSE-APACHE',
  'THIRD-PARTY-LICENSES.txt',
  'RUST-STANDARD-LIBRARY-LICENSES.html',
];
// What the extension itself contains beside the program: libraries bundled into its pages.
// Their licences join the list of the program's in every package.
const BUNDLED = [{ name: 'three', licence: 'MIT License', used: 'dist/world.js, the world view of the map' }];

/** The licence texts of the bundled libraries, in the form of the list they are added to. */
function bundledLicences() {
  const rule = '-'.repeat(80);
  const entries = BUNDLED.map(({ name, licence, used }) => {
    const from = join(extensionDir, 'node_modules', name);
    const { version } = JSON.parse(readFileSync(join(from, 'package.json'), 'utf8'));
    const text = readFileSync(join(from, 'LICENSE'), 'utf8').trim();
    return `\n${rule}\n${licence}\n\n  ${name} ${version} (${used})\n${rule}\n\n${text}\n`;
  });
  return [
    '',
    '',
    'Third-party software in the Codevello extension',
    '===============================================',
    '',
    'The extension contains the libraries below, each under the licence that follows it. The',
    'source of every library is at https://www.npmjs.com/package/<name>/v/<version>.',
    ...entries,
  ].join('\n');
}

// VS Code names its platforms like Node does. A system that runs another processor's build
// through emulation gets a package of its own with that build, since the editor offers a
// package only to the platform it names.
const platforms = TARGETS.flatMap((target) => {
  const [os] = target.npm.split('-');
  const emulated = (target.emulatedOn ?? []).map((cpu) => ({ platform: `${os}-${cpu}`, target }));
  return [{ platform: target.npm, target }, ...emulated];
}).filter(({ platform }) => only.length === 0 || only.includes(platform));
const unknown = only.filter((name) => !platforms.some(({ platform }) => platform === name));
if (unknown.length > 0 || platforms.length === 0) {
  console.error(`build-vscode-packages: no such platform: ${unknown.join(', ') || '(none)'}`);
  process.exit(1);
}

function run(args) {
  // No shell: the arguments are paths, and a path is not a command line.
  const done = spawnSync(process.execPath, args, { cwd: extensionDir, stdio: 'inherit' });
  if (done.status !== 0) {
    console.error(`build-vscode-packages: ${args[0]} failed`);
    process.exit(done.status ?? 1);
  }
}

/** Names and Unix modes of the files in a package, read from the end of the archive. */
function packed(file) {
  const zip = readFileSync(file);
  const end = zip.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]));
  const entries = [];
  let at = zip.readUInt32LE(end + 16);
  for (let left = zip.readUInt16LE(end + 10); left > 0; left -= 1) {
    const nameLength = zip.readUInt16LE(at + 28);
    const name = zip.toString('utf8', at + 46, at + 46 + nameLength);
    entries.push({ name, mode: zip.readUInt32LE(at + 38) >>> 16 });
    at += 46 + nameLength + zip.readUInt16LE(at + 30) + zip.readUInt16LE(at + 32);
  }
  return entries;
}

/**
 * Stops unless the package holds exactly what a user needs. A program that lost its
 * executable bit does not start, and a file too many may be one that was never meant to
 * leave the machine that built it.
 */
function verify(file, executable) {
  const expected = new Set([
    'extension/dist/extension.js',
    ...['webview', 'settings', 'workbench', 'pyproject'].flatMap((page) => [
      `extension/dist/${page}.js`,
      `extension/dist/${page}.css`,
    ]),
    // The world of the map: a script the workbench page fetches when it is first chosen.
    'extension/dist/world.js',
    ...['icon.png', 'sidebar.svg', 'mark-dark.svg', 'mark-light.svg', 'gitlab-shell.tmLanguage.json'].map(
      (name) => `extension/media/${name}`,
    ),
    ...['package.json', 'readme.md', 'changelog.md', 'LICENSE.md', ...LICENCES].map(
      (name) => `extension/${name}`,
    ),
    `extension/bin/${executable}`,
    'extension.vsixmanifest',
    '[Content_Types].xml',
  ]);
  const entries = packed(file);
  const names = new Set(entries.map((entry) => entry.name));
  const problems = [
    ...[...names].filter((name) => !expected.has(name)).map((name) => `unexpected file ${name}`),
    ...[...expected].filter((name) => !names.has(name)).map((name) => `missing file ${name}`),
  ];
  const program = entries.find((entry) => entry.name === `extension/bin/${executable}`);
  if (program !== undefined && !executable.endsWith('.exe') && (program.mode & 0o111) !== 0o111) {
    problems.push(`${program.name} is not executable`);
  }
  if (problems.length > 0) {
    console.error(problems.map((problem) => `build-vscode-packages: ${file}: ${problem}`).join('\n'));
    process.exit(1);
  }
}

// Links in the README and the changelog are resolved against the extension's own folder.
const repository = manifest.repository.url.replace(/^git\+/, '').replace(/\.git$/, '');
const folder = manifest.repository.directory;
const vsce = join(extensionDir, 'node_modules', '@vscode', 'vsce', 'vsce');

run([join(extensionDir, 'scripts', 'bundle.mjs')]);
mkdirSync(outputDir, { recursive: true });

for (const { platform, target } of platforms) {
  const executable = executableName(target);
  const from = join(binariesDir, target.rust);

  rmSync(join(extensionDir, 'bin'), { recursive: true, force: true });
  mkdirSync(join(extensionDir, 'bin'));
  copyFileSync(join(from, executable), join(extensionDir, 'bin', executable));
  chmodSync(join(extensionDir, 'bin', executable), 0o755);
  for (const licence of LICENCES) {
    copyFileSync(join(from, licence), join(extensionDir, licence));
  }
  appendFileSync(join(extensionDir, 'THIRD-PARTY-LICENSES.txt'), bundledLicences());

  const out = join(outputDir, `${manifest.name}-${platform}-${manifest.version}.vsix`);
  run([
    vsce,
    'package',
    '--target',
    platform,
    '--out',
    out,
    // Everything is bundled; without this the development tools would be looked through.
    '--no-dependencies',
    '--baseContentUrl',
    `${repository}/blob/main/${folder}`,
    '--baseImagesUrl',
    `${repository}/raw/main/${folder}`,
    // A preview goes to the Marketplace's pre-release channel; the package itself says so.
    ...(manifest.preview === true ? ['--pre-release'] : []),
  ]);
  verify(out, executable);
  console.log(`built ${out}`);
}

// What was copied in belongs to one package each and to no checkout.
rmSync(join(extensionDir, 'bin'), { recursive: true, force: true });
for (const licence of LICENCES) {
  rmSync(join(extensionDir, licence), { force: true });
}
