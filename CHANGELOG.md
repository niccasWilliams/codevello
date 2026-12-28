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
- OpenAI's Responses API for `openai_compatible` and `azure_openai`. A model that refuses tools on
  `/chat/completions` is asked on `/responses` instead, once, and the program remembers it.
  `wire_api` of a connection fixes the route. Conversations are not stored at the provider.
- `reasoning_effort` of a connection, also in the settings of the terminal and as an option of a
  session in editors. Only levels the model knows are offered.
- The context window is read from the endpoint or known by the model's name. `context_window` is
  needed only for other models, and the status bar no longer assumes 128,000 tokens for them.
- `idle_timeout_secs` of a connection. Local models get 20 minutes unless it says otherwise.
- The test of a connection also checks whether the model calls tools, in `setup`, `doctor` and
  editors, and says what to do if it does not.
- Editors can change every setting of a connection, and rename, delete and choose connections.
  Connections of the organisation are marked and stay as they are.
- `<think>` text in an answer is shown as the model's reasoning.

### Changed

- At most 200 conversations are kept, those of the terminal included. Saving another one removes
  the one that was not written to for the longest time.
- The directory of saved conversations can be opened by its owner only.
- A command that starts something in the background, such as `server &`, returns when the shell
  ends instead of at the timeout. What it left running keeps running, and the model is told.

### Fixed

- A request the endpoint refuses as too long is summarised and sent once more instead of ending
  the turn.
- Requests are also repeated after 408, 500 and connections that break before an answer begins,
  and wait as long as `Retry-After` asks, up to 20 seconds. An answer that has begun is never requested again.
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
