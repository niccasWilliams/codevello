#!/usr/bin/env node
// Fails unless Cargo.toml, package.json, its platform packages, the VS Code extension and
// (optionally) a release tag all name the same version.   usage: node scripts/check-version.mjs [vX.Y.Z]
import { readFileSync } from 'node:fs';
import { TARGETS, npmPackage } from './release-targets.mjs';

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');

const cargoVersion = read('Cargo.toml').match(
  /\[workspace\.package\][^[]*?^version\s*=\s*"([^"]+)"/ms,
)?.[1];
const manifest = JSON.parse(read('package.json'));
const tag = process.argv[2];

const problems = [];
const expect = (what, actual) => {
  if (actual !== cargoVersion) {
    problems.push(`${what} is ${actual ?? 'missing'}, Cargo.toml says ${cargoVersion}`);
  }
};

if (!cargoVersion) {
  problems.push('no version found under [workspace.package] in Cargo.toml');
}
expect('package.json version', manifest.version);
for (const target of TARGETS) {
  const name = npmPackage(target);
  expect(`optionalDependencies["${name}"]`, manifest.optionalDependencies?.[name]);
}
// The extension contains the program, so one version names both.
expect('editors/vscode/package.json version', JSON.parse(read('editors/vscode/package.json')).version);
if (tag) {
  expect(`tag ${tag}`, tag.replace(/^v/, ''));
}

if (problems.length > 0) {
  console.error(problems.map((problem) => `version mismatch: ${problem}`).join('\n'));
  process.exit(1);
}
console.log(`version ${cargoVersion} is consistent`);
