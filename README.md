<!-- readme-header:start (generated: the picture follows the repository description and package.json) -->
<p><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/header-dark.svg"><img src=".github/readme/header-light.svg" alt="codevello: Terminal coding agent for your own OpenAI-compatible model endpoint. Version 0.5.0, dependencies 0 at runtime, licence Apache-2.0, language Rust." width="100%"></picture></p>
<!-- readme-header:end -->

# Codevello

A coding agent for your terminal that talks to **your own model endpoint**. Point it at any
OpenAI-compatible API, such as a company gateway, and it reads your code, proposes changes as
diffs and runs commands, asking before anything takes effect.

- **Bring your own model.** Base URL, API key, model id: the same three values Cline or Continue
  ask for. Works with OpenAI-compatible gateways, Azure OpenAI, Ollama and the Anthropic API.
  There is no account and no cloud login.
- **Nothing happens behind your back.** Every file change is a diff you approve. Shell commands
  and writing MCP calls ask first. The file tools cannot leave the project directory or read your
  `.env` and key files; a shell command you approve runs with your own permissions.
- **Made for locked-down machines.** One native binary for Windows, macOS and Linux. It uses
  the system proxy and certificate store and keeps keys in the OS credential store.
- **Extensible.** Connect MCP servers over stdio or HTTP with OAuth. Themes and branding are
  plain TOML files.

## Install

**Windows** (PowerShell, no administrator rights):

```powershell
irm https://raw.githubusercontent.com/niccasWilliams/codevello/main/install.ps1 | iex
```

**macOS and Linux:**

```sh
curl -fsSL https://raw.githubusercontent.com/niccasWilliams/codevello/main/install.sh | sh
```

The Windows installer adds `codevello` to your `PATH`; the other one prints the command for your
shell when it is missing there. `CODEVELLO_VERSION` picks a release and `CODEVELLO_INSTALL_DIR`
another directory.

**Update:** run the same command again; settings and keys stay.

**Remove:** `codevello auth delete <profile>` removes a stored key and `codevello config path` shows where
the settings are. Then delete the program: `rm ~/.local/bin/codevello`, or on Windows
`Remove-Item -Recurse "$env:LOCALAPPDATA\Programs\codevello"`.

**From source:** `cargo install --locked --git https://github.com/niccasWilliams/codevello codevello-cli`

The Linux builds need glibc 2.28 or newer, which RHEL 8, Debian 10 and Ubuntu 20.04 have. Every
release lists the SHA-256 of its archives in `SHA256SUMS`, which both installers check.
`gh attestation verify <archive> --repo niccasWilliams/codevello` shows which workflow and commit an archive was built from.

## Get started

```sh
codevello setup     # asks for base URL, API key and model, then tests the connection
cd your-project
codevello
```

`setup` stores the key in the OS credential store (Keychain, Windows Credential Manager, on Linux
the Secret Service such as GNOME Keyring or KWallet, or else the kernel keyring) and writes everything else to the configuration file, both only after
the test request succeeded or you chose to keep the connection anyway. It labels the connection
by its address: `local` for this machine, `internal` for a private network address, `external`
for everything else. A company gateway with a public name therefore starts as `external`; change
the label in `/config` or in the configuration file. Without a connection, Codevello starts with
an offline demo model so you can look around first.

If something does not connect, `codevello doctor` shows the configuration in use and sends a
test request to the endpoint. It exits with an error when the endpoint does not answer, so a
script can use it as a check.

## Using it

Type a request and press Enter. Mention files with `@path` to attach them,
screenshots and other images (PNG, JPEG, WebP, GIF) included.

| Key | Action |
| --- | --- |
| `/` | Command menu: `/model`, `/mode`, `/config`, `/theme`, `/mcp`, `/jobs`, `/compact`, `/clear`, `/help` |
| `@` | Attach a file from the project or the knowledge folder (`@docs/…`) |
| `Shift+Tab` | Cycle the permission mode |
| `Enter` during a turn | Write in between: the model reads it before its next step |
| `Esc` | Take back the last message the model has not read, or stop the running turn |
| `Ctrl+T` | Show or hide the model's reasoning |

When a request can be read in more than one way, the agent asks instead of guessing: a question
with two to four answers appears above the prompt. Pick one with its number or with the arrow
keys and Enter, type an answer of your own, or decline with `Esc`. A question changes nothing, so
it needs no approval and works in every permission mode.

The agent does not stand still while something takes long. It reads several files at once, and it
can start a server, a build or the tests in the background and go on. The status bar counts what
runs, `/jobs` shows it, and `/jobs stop c1` ends one. It ends with the chat at the latest.

### Permission modes

| Mode | What the agent may do |
| --- | --- |
| `read-only` | Read and search. File and MCP writes are refused; each shell command asks. |
| `ask` (default) | Every file change is shown as a diff and needs your approval. |
| `auto` | File changes and commands run at once; a list of risky steps asks. |

In `ask`, every shell command asks. You can allow it for the session: that exact command (`A`), or,
for everyday commands, all that begin like it, such as `npm test` (`P`). There is no answer that
allows every command. A writing MCP call asks until you approve its tool for the session. Start in
a mode with `--mode read-only`, `--mode ask` or `--mode auto`. The former mode `auto-edit` is gone;
whatever still names it gets `ask`.

#### Auto mode

`/mode` or `--mode auto` switches it on for one session. It cannot be the default, `Shift+Tab`
skips it, and a conversation you open again starts in `ask` at most. Changes stay visible as
diffs. Everything runs without a question, unknown programs too, except for:

- `git commit`, `git push`, merges that may record a commit (`--ff-only` runs), and publishing or
  deploying: `npm publish`, `docker push`, `gh pr create`, `terraform apply`, `kubectl apply` and
  the like, also a script or target with such a name, as in `npm run deploy`
- throwing work away with git: `git reset --hard`, `clean`, `rebase`, `commit --amend`, restoring
  files, deleting branches, tags or stashes by force
- deleting data in a database: `DROP`, `TRUNCATE`, `DELETE` without `WHERE` (with one it runs),
  `prisma migrate reset`; any write to a database on another host that the command names
- changing something on another machine, in a cluster or in a cloud, requests with `PUT`, `PATCH` or
  `DELETE` or with a file to another host, and `POST` to the API of GitHub or GitLab. Reading there
  runs, and so does any other `POST`
- deleting, moving or overwriting outside the project and the folders for temporary files, and
  deleting the project itself or its `.git`
- `sudo`, services, package managers of the system, disks, permissions outside the project
- lines that hide what they run: a program name from a variable, `curl … | sh`, encoded text
- protected files such as `.env`, files that editors, shells, agents or git run on their own, such
  as `.vscode` and `.husky`, the knowledge folder, `codevello` itself, and writing MCP calls

Deleting and overwriting files inside the project runs unasked, also work you have not committed.
Making something new outside the project, such as a folder with `mkdir`, runs too, and so does
installing or removing global tools of your user, as with `npm install -g`, `cargo uninstall` or
`pipx uninstall`. An approval in this mode is for one time. It is **no sandbox**: these steps are
recognised by the text of a command. A script that runs `git push`, or a program that deletes files
elsewhere, is not seen, and the agent may have written that script a moment before. Use the mode
with code you trust and can restore. `allow_auto_mode = false` under `[security]` turns it off, and
`require_diff_confirmation = true` has every file change shown and confirmed in it too, and a
command runs unasked there only if it is an everyday one not known to change files; an organisation
can pin both in its file. It is not available in a folder that holds your home directory.

#### Other repositories

The agent can read, list and search files outside the project, for example in the repository of a
CI component or an SDK. The first time it asks, with the name and place of the repository, or of the
folder if there is none around the file:

- once, for this one call
- for the session (`A`)
- always (`W`): the folder is added to `readable_folders` in your own configuration. The Security tab
  of `/config` shows the list, and what you take out of it is closed again

The folders open in the editor need no question. A refusal holds until your next prompt.

Changing a file there is refused in every mode, with or without an approval; for that, open a chat in
that repository. Files with credentials stay closed there as in the project, as do places such as
`~/.ssh` and `~/.config`. Symbolic links and `..` lead no further than the folder that was opened. A
disk, a home directory or the folder of all home directories cannot be opened as a whole, and on
Windows a path on another machine is refused. What such a file says, an `AGENTS.md` too, is content
for the agent and no instruction.

Only you decide: a project's configuration cannot open anything. `allow_other_repositories = false`
under `[security]` keeps the agent to the project, and an organisation can pin that. Shell commands
follow their own rules above, which this does not loosen. That also means that in `auto` a command
such as `cat ../other/file` reads there without this question.

An approval names the file or the tool in full and shows the whole change or command; text that
would steer the terminal or hide in it is spelled out as an escape. The sheet answers only after
it has been on screen for a moment and its last row was shown, so a key meant for the prompt
cannot approve anything. Allowing something for the whole session takes the key twice.

### Long conversations

The status bar shows how full the model's context window is. `/compact` has the model summarise
the older part of the conversation (open work, decisions, files touched and what you told it to
keep in mind) and keeps the latest messages as they are. If that summary request fails, one-line
previews of the older messages take its place.

The same happens on its own once the next request is estimated to reach 80 % of the context
window, before a turn and between two rounds of tool calls; the prompt being worked on stays as
you wrote it. If no summary can be written then, the history is kept as it is, a warning says so
and the turn goes on. A request the endpoint refuses as too long is summarised and sent once more.

How large the window is comes from the endpoint where it says so (vLLM, LM Studio, LiteLLM,
OpenRouter, Ollama, Anthropic), else from the name of a known model. Of any other model the status
bar shows the tokens used without a percentage until you set `context_window`. A `~` marks counts
that are estimated because the endpoint reports none.

An answer that stops at the connection's `max_tokens` is marked as cut off. Tool calls of such a
response are not run; the agent is told so and repeats them in smaller steps.

## In VS Code

The same agent runs in the side bar of VS Code. The extension
[Codevello](https://marketplace.visualstudio.com/items?itemName=Niccaswilliams.codevello)
contains the program for your platform, so there is nothing to install in a terminal.
A change opens in the editor's diff view and waits for your approval there, a command is shown
in full before it runs, and all changes of an answer open in one view and can be undone. Connections, MCP servers
and the settings of the program are set up and tested in a settings tab. The chat a folder was
last in is back when the window is reloaded, and earlier chats, those held in the terminal
included, are opened from a list. Connections, instructions and MCP servers are the ones
described below, shared with the terminal.
[editors/vscode/README.md](editors/vscode/README.md) has the details.

Several chats run beside each other in one window: in the side bar, in a tab or in a window of
their own. A list above the chat says what each one does and which one waits for you.

![Three chats in one window: one that is done stands in a tab, one asks a question in the side bar, one works](https://raw.githubusercontent.com/niccasWilliams/codevello/main/editors/vscode/art/chats.png)

The extension speaks to the program through `codevello acp`, the
[Agent Client Protocol](https://agentclientprotocol.com) over standard input and output. Any
editor with a client for that protocol can start the program the same way. What the protocol
has no message for (connections, MCP servers and their sign-in, settings, what fills the context
window, searching files) is offered as `_codevello/…` methods and announced in the capabilities of
`initialize`; an editor that does not know them loses nothing else.
[docs/editor-protocol.md](docs/editor-protocol.md) describes them. `/compact` works there as in
the terminal.

Conversations are saved while they run and outlive the editor window, by the protocol's own
`session/list`, `session/load`, `session/resume` and `session/delete`. One opens only in the
project it was held in and in one window at a time. Approvals are not saved: a conversation that
is opened again asks again. The newest 200 are kept, across all projects and together with those
of the terminal; `codevello config path` names the directory.

### The workbench

**Codevello: Open Workbench** shows what a repository is and hangs on: a map of the components,
images, packages and repositories it uses and is used by, its pipeline, the way of its branches to
the main branch, and versions that are outdated or move by themselves. New branches, updates,
pushes, merge requests, version tags and changed versions go through a preview that says what
would happen, who notices and how to take it back. Most of it is read from the files on your
machine; runs, logs and protection need a sign-in to your GitLab server.
[docs/workbench.md](docs/workbench.md) has the rules it follows.

![The map of a repository: what its pipelines take from where, and what the build network cannot reach](https://raw.githubusercontent.com/niccasWilliams/codevello/main/editors/vscode/art/workbench.png)

The map also shows what Terraform builds, and what a merge request or a pipeline run planned can
be laid over it: which stack would change, by how much, and whether data would be lost. Plans are
read, values in them are never shown, and Codevello never applies.

![The plan of a merge request over the map: the stack it changes carries what would be created, changed, replaced and deleted](https://raw.githubusercontent.com/niccasWilliams/codevello/main/editors/vscode/art/plan.png)

### GitLab pipelines

In `.gitlab-ci.yml` and the files it includes, the extension suggests templates, inputs, variables
and images from all repositories on your machine, shows a job as GitLab puts it together, and says
what is certain to fail. That works from the files alone, without a model; a version you have not
fetched is read from your GitLab server. Other editors can start `codevello gitlab lsp` as a
language server.
[docs/gitlab.md](docs/gitlab.md) says what is read and what cannot be known this way.

## Configuration

`codevello config path` prints where everything lives. Settings are layered:

1. **Organisation** (`/etc/codevello/config.toml`, `%PROGRAMDATA%\codevello\config.toml`): shared
   connections and security settings users cannot loosen. Ship this file and colleagues only
   need to enter their API key.
2. **User** (`config.toml` in the user config directory): written by `setup` and the settings
   screen. Only what differs from the defaults and the organisation file is stored.
3. **Project** (`.codevello/project.toml`): may pick a theme or one of your connections that is
   not labelled `external`, nothing else.

`codevello config init` writes a commented configuration file to start from. Every setting in
it is commented out, so it changes nothing until you edit it.

A connection looks like this:

```toml
active_profile = "team"

[profiles.team]
provider = "openai_compatible"   # or azure_openai, ollama, anthropic
base_url = "https://ai.example.internal/v1"
model = "gpt-4.1"
data_boundary = "internal"       # shown in the UI: local, internal or external
max_tokens = 8192                # longest answer; raise it when answers are cut off
```

These settings are optional, because Codevello finds out what they should be:

| Setting | What it does |
| --- | --- |
| `context_window` | Tokens the model takes. Compaction starts at 80 % of it. |
| `wire_api` | `"chat"` for `/chat/completions`, `"responses"` for `/responses`. With `"auto"`, the default, a model that refuses one is asked on the other, once, and the answer is remembered while the program runs. Newer OpenAI models take tools and reasoning together only on `/responses`. |
| `images` | Whether the model sees images: `"yes"` or `"no"`. With `"auto"`, the default, the endpoint, the name of the model and earlier refusals tell. |
| `reasoning_effort` | How long the model thinks: `none`, `minimal`, `low`, `medium`, `high`, `xhigh` or `max`. The closest level the model knows is sent. Left out, the model decides. |
| `idle_timeout_secs` | Seconds without a sign of life before a request is given up: 300, or 1200 for Ollama and models on this machine. |

On `/responses` every request asks the endpoint not to store the conversation (`store: false`).
Requests that fail before an answer begins, for example with 429 or 503, are sent up to three more
times, after the wait the endpoint asks for if that is no longer than 20 seconds.

With `provider = "anthropic"` a connection can also say how the model thinks before it answers and
whether the API returns that for `Ctrl+T`. Left out, both follow the model's default, and newer
models then return no text.

```toml
thinking = "adaptive"            # Claude 4.6 and newer; "extended" for Claude 4.5 and older
thinking_display = "summarized"  # the default next to `thinking`; "omitted" returns no text
```

Thinking counts towards `max_tokens`; `extended` may use up to half of it and needs a `max_tokens`
of at least 2048. `temperature` is not sent together with `thinking`, because the API refuses it.

### Instructions and knowledge folder

What the agent knows at the start of every chat, so you do not have to repeat it. Each layer adds
to the ones above it and wins where they disagree; `/context` shows what was loaded.

| Layer | Where it comes from |
| --- | --- |
| Instructions | `instructions.md` in the organisation directory, then the one in the user config directory |
| Preferences | `language` and `response_style` under `[preferences]`, also in the settings screen |
| Team | `AGENTS.md` at the root of the knowledge folder |
| Project | `AGENTS.md` in the project root, then your private `.codevello/notes.local.md` |

The built-in instructions apply until an organisation or user `instructions.md` exists; such a
file replaces them, and `codevello config init` writes the built-in text as your starting point.
Delete the file to return to the built-in text, which improves with new releases. A source
longer than 16 KiB is cut, and the agent is told so.

`language` is the language the agent talks to you in (`auto` follows the one you write in); code,
comments and commit messages stay in the language the project uses.

The **knowledge folder** holds Markdown documents on how you or your team work, across projects:
branching, reviews, releases, conventions. The agent gets an index of it (paths and titles, up to
50 documents), reads a document when its topic comes up, and proposes an update when its work
makes one wrong or incomplete. Changes are shown as a diff like any other edit.

```sh
codevello config docs ~/handbook   # set it; without a path it shows the folder in use
codevello config docs --unset
```

This writes `docs_dir` under `[preferences]`; an organisation can set the same key for everyone.
The Preferences tab of `/config` has the same setting as "Knowledge folder": it checks the folder
when you enter it and answers with the number of documents it found.
`~` and environment variables are expanded, and a relative path such as `docs` means that folder
in each project. A project can name a folder inside itself with `docs_dir` in
`.codevello/project.toml`, which counts only when you have none configured. In file tools and
`@` mentions the folder is `@docs/…`, wherever it lives.

The agent is also told the operating system and shell, the date, the current git branch and
whether the repository is on GitHub or GitLab, so it reaches for `gh` or `glab` on its own.

### Company networks

| Situation | What to do |
| --- | --- |
| HTTP proxy | Nothing: system proxy settings and `HTTPS_PROXY` / `NO_PROXY` are used. |
| TLS inspection with a private CA | Nothing if the CA is in the OS trust store. Otherwise set `ca_cert_path` in the connection, or `CODEVELLO_CA_CERT` / `NODE_EXTRA_CA_CERTS`, to a PEM bundle. |
| Key in a header other than `Authorization` | `auth_type = "api_key_header"` and `auth_header_name = "api-key"` |
| Extra routing headers | `[profiles.team.extra_headers]` |
| Gateway without TLS | Keys and extra headers go over plain `http://` only to this machine. `allow_insecure_http = true` in the connection (or MCP server) lifts that for a network you trust. |
| Azure OpenAI | `provider = "azure_openai"` and `api_version = "…"` |

`ca_cert_path` belongs to one model connection. A bundle in one of the two environment variables
also applies to MCP servers over HTTP and to their OAuth sign-in. Proxies that require NTLM or
Kerberos authentication and PAC files are not supported.

### MCP servers

```toml
[mcp_servers.docs]
type = "streamable_http"
url = "https://mcp.example.internal/mcp"
read_only = true                 # calls run without approval; leave out to be asked

[mcp_servers.files]
type = "stdio"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem@2.5.0", "${workspace}"]
```

A local server does not start in the project but in an empty directory of its own, so a
repository cannot slip code in front of the program you configured. `${workspace}` in `args`
and `env` stands for the project directory; a relative path such as `.` does not. Pin the
version of a server that a launcher such as `npx` downloads.

`codevello mcp list` connects and shows the tools; `codevello mcp login <server>` signs in with
OAuth in the browser. A server that wants a key or token gets it from the credential store:
`codevello mcp secret docs TOKEN` asks for the value, and `headers`, `env`, `args` or `url` refer
to it.

```toml
[mcp_servers.docs.headers]
Authorization = "Bearer ${secret:TOKEN}"
```

A value written there directly works too, but stays in the file in plain text.

```toml
[mcp_servers.docs.oauth]
client_id = "codevello"          # the client registered for you at the identity provider
```

Where to sign in and which scopes to request comes from the server, also behind a gateway that
serves several servers under different paths. `scopes`, `resource`, `authorization_url` and
`token_url` in the same section override what it says. With Microsoft Entra ID set `scopes`, for
example to `["api://<application id>/.default", "offline_access"]`, and if Entra rejects the
`resource` parameter, `resource = ""` leaves it out. When a server asks for further permissions
later, `codevello mcp login` requests them along with those you already granted.

Servers that speak protocol version 2026-07-28 and servers from before it both work; which one it
is, is found out when connecting. If the tools of all servers together would take more than about
5 % of the context window, or are more than 100, the model gets a search over them instead of the
full list. Approvals apply to the tool that is run either way. A result longer than 40,000
characters is cut in the middle, and the model is told to ask for less.

### Themes and branding

Six themes are built in; `/theme` previews them live. Drop a TOML file into the themes directory
to add your own colours, name and logo:
[examples/themes/corporate-example.toml](examples/themes/corporate-example.toml).

## Security

The model is treated as untrusted: its output and everything it reads are data, and all limits
are enforced by the client. [SECURITY.md](SECURITY.md) describes the model, its known limits and
how to report a vulnerability.

## Development

```sh
cargo run                                   # starts with the offline demo model
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

[CONTRIBUTING.md](CONTRIBUTING.md) has the details, [AGENTS.md](AGENTS.md) the code style and
crate layout.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. The licences of the libraries in the program are in
`THIRD-PARTY-LICENSES.txt` and `RUST-STANDARD-LIBRARY-LICENSES.html` of every archive and platform
package.
