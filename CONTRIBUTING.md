# Contributing

Thanks for taking the time. Bug reports, fixes and focused improvements are welcome.

## Getting started

You need [rustup](https://rustup.rs); the toolchain version is pinned in `rust-toolchain.toml` and
installed automatically.

```sh
cargo run                 # starts the agent with the offline demo provider
cargo test --workspace
```

## Before you open a pull request

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The VS Code extension in `editors/vscode` has its own tools (Node 22 or newer):

```sh
cd editors/vscode
npm ci
npm run check             # types, lint, unit tests, bundle
cargo build --bin codevello
CODEVELLO_E2E_PROGRAM=../../target/debug/codevello npm run test:e2e
```

`test:e2e` downloads VS Code, starts it with the extension and the program you built, and has a
scripted model propose a change: it must wait for approval, write nothing when denied and write
the file when allowed. Some steps press and select in the view as a user would, through the
debugging port of the editor, which is open on this machine only for the run. On Linux without
a display, put `xvfb-run -a` in front. The picture in the extension's README comes from the same
run: `CODEVELLO_E2E_SHOTS=art npm run test:e2e -- readme` writes `art/overview.png`. To try the
extension by hand, run `npm run bundle`, start `code --extensionDevelopmentPath="$PWD"` and set
`codevello.executablePath` to the program you built.

The run never reads or writes your own settings and chats: it points the program at a folder
of its own with `CODEVELLO_CONFIG_DIR_PATH` and stops if that is not set. The scenario about
saved chats ends the editor and starts a second one on the same folders, where the chat has to
be on offer and whole. A reload of the window is not in it, because VS Code ends a test run
when the window reloads and keeps what an extension remembers in memory meanwhile. What a
reload does to the extension is tested by having it start over in the same window. Questions
VS Code would put in front of everything are answered by a stand-in for the same reason.
`npm run test:e2e -- older` is for a program from before chats were kept, named in
`CODEVELLO_E2E_PROGRAM`: it has to work as it did, with nothing leading to chats.
The editor of the run is started without a graphics card. Two scenarios are about the world view
of the map, which is drawn in three dimensions: `world` starts an editor that draws it with a
software renderer, `worldFlat` one that cannot draw it at all and has to show the words that
stand in its place. `CODEVELLO_E2E_SHOTS=<folder> npm run test:e2e -- world worldFlat` writes
pictures of both; the large ones want a screen of 1920 by 1080 pixels or more, such as
`xvfb-run -a -s "-screen 0 2560x1440x24"`.

The extension draws and asks; it runs nothing, and writes a project file only by having the
editor save it when the user asks for that. What may happen is
decided by the program, so a change to the rules belongs in the Rust crates. Its icon is
`media/icon.png` (Marketplace) and `media/sidebar.svg` (activity bar, one colour); the drawings
they come from are in `art/`.

CI checks the formatting once and runs clippy and the tests on Linux, macOS and Windows. On the
same three systems it checks the extension and runs it in VS Code. A pull request skips macOS,
for which GitHub is often short of machines: there it runs on `main`, or on any branch when
started by hand (Actions, CI, "Run workflow"). A job GitHub gives up without having found a
machine is started again by `rerun.yml`; one that failed stays failed. CI also
builds with the oldest supported toolchain (`rust-version` in `Cargo.toml`) and runs
[cargo-deny](https://github.com/EmbarkStudios/cargo-deny): a dependency with a licence or from a
source that `deny.toml` does not allow stops it. Published advisories are looked up by
`advisories.yml`, every day and when the dependencies change, because a new one appears without a
commit here. Update the crate; where no fixed version exists and Codevello is not affected, say
why in `deny.toml`. A release stops at an open advisory.

- Keep a pull request to one topic and explain the why in its description.
- Add a test for changed behaviour.
- [AGENTS.md](AGENTS.md) describes the code style and the crate layout.
- For larger changes, open an issue first so the direction is agreed before you invest time.
- The [code of conduct](CODE_OF_CONDUCT.md) applies to everyone here.

## Releases

The version lives in `Cargo.toml` (`[workspace.package]`), `package.json` and
`editors/vscode/package.json`. `cargo test` fails
when versions, npm package names, release targets or install addresses drift apart
(`crates/codevello-cli/tests/release_consistency.rs`); `node scripts/check-version.mjs vX.Y.Z`
also compares them with the release tag. Pushing a tag `vX.Y.Z` on a commit of `main` that has
passed CI, macOS included, runs the
tests, builds all platforms, creates the GitHub release and publishes the npm packages. A tag
with a suffix, such as `v1.2.0-rc.1`, becomes a pre-release on GitHub and the `next` tag on npm.
Every archive and platform package carries the licences of all dependencies, collected by
`scripts/third-party-licenses.sh`. The extension packages add the licence of every library that
is bundled into the extension itself (`BUNDLED` in `scripts/build-vscode-packages.mjs`). The Linux binaries are built in a container with glibc 2.28
(`scripts/build-linux.sh <target>` does the same locally).

Started by hand on `main` (Actions, Publish, "Run workflow"), the same workflow is a rehearsal: it
builds and packs everything, keeps the archives and the extension packages as artifacts of the
run, and releases and publishes nothing.

"Release immutability" has to be on in the repository settings, so that files and tag of a
published release cannot be replaced. A faulty release gets a new version.

The publishing job runs in the GitHub environment `npm`, which is where the registry token and
the rules for who may release belong. The program comes as one package per platform,
`@niccaswilliams/codevello-<platform>`, and `codevello` is the launcher that depends on them. It is
published last and only once the file of every one of them can be fetched, which npm allows some
minutes after an upload. When npm refuses a package or takes too long, the job says which; run it
again, and what is published already is skipped.

The VS Code extension is packed once per platform from the same binaries
(`scripts/build-vscode-packages.mjs`) and kept as an artifact of the workflow run. Two further
jobs publish these packages, and neither holds back the release or npm:

| Job | Runs | GitHub environment | Signs in with |
| --- | --- | --- | --- |
| `vscode-marketplace` | with every release | `vscode-marketplace` | the workflow's identity (trusted publishing); no token is stored |
| `open-vsx` | when the repository variable `PUBLISH_OPEN_VSX` is `true` | `open-vsx` | the secret `OVSX_PAT` for the first version, the workflow's identity afterwards |

The publisher is named in `editors/vscode/package.json` and nowhere else. While `preview` is
`true` there, the packages go to the Marketplace's pre-release channel, where the plain install
button does not find them. A tag with a suffix
publishes no extension: both registries take versions of the form `X.Y.Z` only.

The Marketplace can lose packages that arrive while it still checks the first one of a version,
although `vsce` reports them as published. `scripts/publish-vscode-packages.mjs` therefore uploads
one package first, the others once it is offered, and ends only when every platform is. If it
names missing platforms, run the job again.

GitHub Actions are pinned to a commit, with the version as a comment; Dependabot proposes the
updates.

## License

Contributions are accepted under the project's dual license, [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE), at the user's option.
