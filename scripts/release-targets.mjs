// Single source of truth for the platforms a release is built for.
// `npm` is the `${process.platform}-${process.arch}` pair Node reports on that platform;
// `emulatedOn` names further processors whose systems run this build through emulation.
export const TARGETS = [
  { rust: 'aarch64-apple-darwin', npm: 'darwin-arm64' },
  { rust: 'x86_64-apple-darwin', npm: 'darwin-x64' },
  { rust: 'aarch64-unknown-linux-gnu', npm: 'linux-arm64' },
  { rust: 'x86_64-unknown-linux-gnu', npm: 'linux-x64' },
  { rust: 'x86_64-pc-windows-msvc', npm: 'win32-x64', emulatedOn: ['arm64'] },
];

// Under the scope of the npm account: the registry refused a Windows package without one as spam.
// The launcher in npm/bin builds the same name from what Node reports.
export const npmPackage = (target) => `@niccaswilliams/codevello-${target.npm}`;

export const executableName = (target) =>
  target.npm.startsWith('win32') ? 'codevello.exe' : 'codevello';
