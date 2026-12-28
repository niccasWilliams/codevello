# Changelog

Notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `codevello acp` saves every conversation while it runs. An editor can list the conversations of
  a project (`session/list`), open one again with its messages and tool calls (`session/load`) or
  without them (`session/resume`), and delete one (`session/delete`). The title is the first line
  you wrote.
- The output of a command is shown while it runs and with its result, in the terminal and in
  editors. Before, only the exit code was.

### Changed

- At most 200 conversations are kept, those of the terminal included. Saving another one removes
  the one that was not written to for the longest time.
- The directory of saved conversations can be opened by its owner only.
- A command that starts something in the background, such as `server &`, returns when the shell
  ends instead of at the timeout. What it left running keeps running, and the model is told.

### Fixed

- What a command printed before it ran into its timeout or was stopped is kept, and the model is
  told that the command did not get to its end.
- On Windows, a command that times out or is stopped takes the processes it started with it.

## [0.1.0] - 2026-12-28

First public version.

### Added

- Terminal agent for an OpenAI-compatible endpoint, Azure OpenAI, Ollama or the Anthropic API,
  with an offline demo model for a first look.
- File tools confined to the project directory, with credential files out of reach; every change
  is a diff that is written only after approval.
- Shell commands with a scrubbed environment, a timeout and bounded output.
- Permission modes `read-only`, `ask` and `auto-edit`.
- With the Anthropic API, a model's signed thinking is sent back unchanged during tool use.
  `thinking` and `thinking_display` of a connection turn thinking and its text on.
- MCP servers over stdio and streamable HTTP, protocol version 2026-07-28 and earlier ones, with
  OAuth sign-in and an audit log. Many tools are searched instead of listed.
- Layered configuration for organisation, user and project; keys in the OS credential store,
  on Linux in the Secret Service or else the kernel keyring.
- Instructions, preferences and a knowledge folder that the agent reads and keeps current.
- Conversation compaction, by hand with `/compact` and on its own before the context is full.
- Themes and white-label branding as TOML files.
- `setup`, `doctor`, `config`, `auth` and `mcp` commands.
- `codevello acp` serves an editor over the Agent Client Protocol, with the same approvals and
  limits as the terminal.
- A VS Code extension (preview) built on it, packaged per platform with the program inside.
- Installers for Windows, macOS and Linux and an npm package with prebuilt binaries, which carry
  the licences of their dependencies. The Linux builds run with glibc 2.28 and newer.
