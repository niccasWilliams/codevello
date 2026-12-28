# Codevello for VS Code

A coding agent for **your own model endpoint**. It reads your project, proposes changes
and runs commands, and it asks first: every file change is a diff you approve, every
command is shown in full before it runs.

> **Preview.** This is the first public version of the extension. The agent underneath is
> the same program as the [`codevello`](https://github.com/niccasWilliams/codevello)
> terminal agent; the editor integration is new. Expect rough edges, and please
> [report them](https://github.com/niccasWilliams/codevello/issues).

![A proposed change waits in the chat while its diff is open in the editor](https://raw.githubusercontent.com/niccasWilliams/codevello/main/editors/vscode/art/review.png)

## What you need

- A model endpoint you are allowed to use: anything that speaks the OpenAI chat
  completions API (a company gateway, vLLM, LiteLLM, LM Studio and others), Azure OpenAI,
  Anthropic, or a local Ollama.
- Nothing else. The extension contains the `codevello` program for your platform; there is
  nothing to install in a terminal.

Without a connection the built-in demo answers, offline, so you can look around first.

## Getting started

1. Open a folder and choose **Codevello** in the activity bar.
2. Choose **Set up a model connection**, enter the address of your endpoint, the key and a
   model, and press **Test connection**.
3. Ask for a change.

The key is handed to the program once and stored in the credential store of your operating
system (Keychain, Credential Manager, Secret Service). It is never written to VS Code
settings, a file of the project or a log.

## How it asks

| The agent wants to | What happens |
| --- | --- |
| read or search files | allowed; files such as `.env` and keys stay closed |
| change or create a file | the change waits; **Review diff** opens it in the diff editor |
| run a shell command | the command is shown in full and waits |
| know something from you | it asks, with options or a free answer |

You answer with **Allow once** or **Deny**, and where it would spare you the next question
with **Allow for this session**. That covers every later call of the tool, not only the one
on screen, and takes two presses. Three modes decide how often you are asked:

- **Read-only**: reading and searching. File changes are refused; every shell command asks.
- **Ask** (default): every file change is shown as a diff and waits for you. A shell command
  asks until you allow it for the session.
- **Auto-edit**: file changes too can be allowed for the session, and are then applied
  without asking again.

These rules are enforced by the program, not by the view. An organisation can ship
connections and security settings that users cannot loosen; see
[Configuration](https://github.com/niccasWilliams/codevello#configuration).

Text that comes from a model or a tool is never trusted. Characters that hide or reorder
text are written out in what you approve, and an approval can only be given once it has
been on screen for a moment.

## What it does not do

- **No telemetry.** The extension collects nothing and contains no code to do so.
- **No connections of its own.** The extension opens none. The program talks to the model
  endpoint you configured and to the MCP servers you configured, and to nothing else.
- **Nothing in a workspace you have not trusted.** The program is not started there.

## Working with it

- The open file and the current selection are offered above the prompt; one press leaves
  them out.
- `@` in the prompt searches the files of the project.
- `Enter` sends, `Shift+Enter` starts a new line, `Esc` on an approval denies it.
- **Stop** ends an answer and everything it started.
- `Ctrl+Alt+C` (`Cmd+Alt+C` on macOS) puts the cursor into the prompt.

The project's own instructions (`AGENTS.md`), your connections and your MCP servers are
shared with the terminal agent: what you set up in one works in the other.

## Settings

| Setting | Meaning |
| --- | --- |
| `codevello.executablePath` | Use another `codevello` program instead of the one in the extension. Absolute path; machine setting, ignored in workspace settings. |

## Known limits of the preview

- One conversation at a time, and it is not kept when the window is reloaded.
- The output of a running command appears when the command has finished.
- Remote workspaces (SSH, containers, WSL) run the program on the remote side, where the
  package for that platform is installed. The key is then stored there.
- Packages exist for Windows (x64, and ARM through emulation), macOS (Apple silicon and
  Intel) and Linux (x64 and ARM64, glibc 2.28 or newer).

## License

Either [MIT](https://github.com/niccasWilliams/codevello/blob/main/LICENSE-MIT) or
[Apache-2.0](https://github.com/niccasWilliams/codevello/blob/main/LICENSE-APACHE), at your
option.
