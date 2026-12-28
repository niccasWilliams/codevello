#!/usr/bin/env node
// Launches the native binary that npm installed for this platform as an optional dependency.
'use strict';

const { spawn } = require('node:child_process');

// Windows on ARM has no build of its own and runs the x64 one through emulation.
const EMULATED = { 'win32-arm64': 'win32-x64' };
const platform = `${process.platform}-${process.arch}`;
const platformPackage = `@niccaswilliams/codevello-${EMULATED[platform] ?? platform}`;
const executable = process.platform === 'win32' ? 'codevello.exe' : 'codevello';

let binary;
try {
  binary = require.resolve(`${platformPackage}/bin/${executable}`);
} catch {
  console.error(
    `codevello: the package "${platformPackage}" is not installed.\n` +
      'Either this platform has no prebuilt binary, or optional dependencies were skipped\n' +
      '(npm --omit=optional). Reinstall without that flag, or use the installer from\n' +
      'https://github.com/niccasWilliams/codevello#install',
  );
  process.exit(1);
}

const child = spawn(binary, process.argv.slice(2), { stdio: 'inherit' });

// A signal sent to this process alone would otherwise end the launcher and leave the agent
// running. Ctrl+C reaches the agent from the terminal itself; the launcher only has to outlive it.
const forward = (signal) => child.kill(signal);
process.on('SIGTERM', forward);
process.on('SIGHUP', forward);
process.on('SIGINT', () => {});

child.on('error', (error) => {
  console.error(`codevello: cannot start ${binary}: ${error.message}`);
  process.exit(1);
});
child.on('exit', (code, signal) => {
  if (signal) {
    // Ends the same way the agent did, so a calling shell sees the signal.
    process.removeAllListeners(signal);
    process.kill(process.pid, signal);
  } else {
    process.exit(code ?? 1);
  }
});
