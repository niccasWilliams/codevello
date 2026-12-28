#!/usr/bin/env node
// Wraps each release binary in a platform-specific npm package. The main `codevello` package
// lists them as optional dependencies, so npm installs exactly the one matching the machine.
//   usage: node scripts/build-npm-packages.mjs <binaries-dir> <output-dir>
// expects <binaries-dir>/<rust-target>/ with codevello[.exe] and the licence files of the archive
import { chmodSync, copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { TARGETS, executableName, npmPackage } from './release-targets.mjs';

const [binariesDir, outputDir] = process.argv.slice(2);
if (!binariesDir || !outputDir) {
  console.error('usage: build-npm-packages.mjs <binaries-dir> <output-dir>');
  process.exit(1);
}

const main = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
// Our own licences and those of everything the binary contains ask for their text to travel with
// every copy of the program.
const LICENCES = [
  'LICENSE-MIT',
  'LICENSE-APACHE',
  'THIRD-PARTY-LICENSES.txt',
  'RUST-STANDARD-LIBRARY-LICENSES.html',
];

for (const target of TARGETS) {
  const [os, cpu] = target.npm.split('-');
  const name = npmPackage(target);
  const executable = executableName(target);
  const packageDir = join(outputDir, target.npm);

  mkdirSync(join(packageDir, 'bin'), { recursive: true });
  copyFileSync(join(binariesDir, target.rust, executable), join(packageDir, 'bin', executable));
  chmodSync(join(packageDir, 'bin', executable), 0o755);
  for (const licence of LICENCES) {
    copyFileSync(join(binariesDir, target.rust, licence), join(packageDir, licence));
  }
  writeFileSync(
    join(packageDir, 'package.json'),
    `${JSON.stringify(
      {
        name,
        version: main.version,
        description: `The ${target.npm} binary of ${main.name}. Install "${main.name}" instead.`,
        license: main.license,
        repository: main.repository,
        os: [os],
        cpu: [cpu, ...(target.emulatedOn ?? [])],
        // The Linux builds link against glibc; without this npm would install them on Alpine.
        ...(os === 'linux' ? { libc: ['glibc'] } : {}),
        files: ['bin', ...LICENCES],
      },
      null,
      2,
    )}\n`,
  );
  console.log(`built ${name}@${main.version}`);
}
