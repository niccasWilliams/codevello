# Codevello for VS Code

A coding agent for **your own model endpoint**. It reads your project, proposes changes
and runs commands, and it asks first: every file change is a diff you approve, every
command is shown in full before it runs.

> **Preview.** This is the first public version of the extension. The agent underneath is
> the same program as the [`codevello`](https://github.com/niccasWilliams/codevello)
> terminal agent; the editor integration is new. Expect rough edges, and please
> [report them](https://github.com/niccasWilliams/codevello/issues).

![A proposed change waits in the chat while its diff is open in the editor](https://raw.githubusercontent.com/niccasWilliams/codevello/main/editors/vscode/art/overview.png)

## What you need

- A model endpoint you are allowed to use: anything that speaks the OpenAI chat
  completions API (a company gateway, vLLM, LiteLLM, LM Studio and others), Azure OpenAI,
  Anthropic, or a local Ollama.
- Nothing else. The extension contains the `codevello` program for your platform.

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
on screen, and takes two presses. A change can also be answered where you read it: the
diff of a change that waits has **Allow Once** and **Deny** in its title bar, and closes
once the change is answered.

While something waits for you, the Codevello icon carries a number and the status bar says
so. If the chat is not in sight at that moment, a notification leads to it.

Three modes decide how often you are asked:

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
been on screen for a moment, in the chat as at the diff.

## Problems

What the language tools of the editor report can be handed to the chat:

- **Fix with Codevello** and **Explain with Codevello** at the light bulb of a problem, and
  in the menu of an entry in the Problems view.
- **Codevello: Add All Problems to Chat** in the title bar of the Problems view, and
  **Codevello: Add Problems of This File to Chat** in the menu of the editor.

Each of them puts the problems above the prompt, as a mark you can remove, and writes a
request into the prompt. Nothing is sent until you send it, and what you had already
written stays. Errors come first; at most 40 problems go along, each with its file, line,
source and code, and they reach the model as output of a tool, not as instructions.

## Chats

A chat is saved while it runs, by the program, on your machine. Its title is the first line
you wrote, and stands in the title bar of the view.

- The chat a folder was last in is back when the window is reloaded or VS Code is started
  again, with everything that was said, and goes on from there. **New Chat** begins another
  one, which stays new.
- **Codevello: Open Previous Chat**, the clock in the title bar of the view, lists the chats
  of the folder with the newest first, those held with the terminal agent included. Type to
  search, `Enter` opens a chat, and the bin in its row deletes it after a question. With the
  keyboard, `Tab` leads from the search to the list and on to the bin.
- The empty chat offers the last three.
- Leaving a chat while an answer is written or an approval waits asks first, and stops it.
  What you had typed and a message that was waiting are back in the prompt.
- A chat that is opened again asks again. Its earlier approvals cannot be pressed, and an
  earlier change shows how many lines it was, not its diff: the texts of a change are not
  kept.
- A chat is open in one place at a time. If the last one is open in another window or in a
  terminal, the window starts a new chat and says why. So it does if the file of the chat
  is gone or damaged.
- If the program ends unexpectedly, it is started again and the chat is opened again.

VS Code remembers only which chat a folder was in, never what was said. The program keeps
the newest 200 chats, across all projects; `codevello config path` names the folder. An
older `codevello` program named in `codevello.executablePath` may keep no chats: the list is
then not offered, and everything else works as before.

## What it does not do

- **No telemetry.** The extension collects nothing and contains no code to do so.
- **No connections of its own.** The extension opens none. The program talks to the model
  endpoint you configured and to the MCP servers you configured, and to nothing else.
- **Nothing in a workspace you have not trusted.** The program is not started there, in
  the chat or in a terminal, and no quick fix is offered.

## Working with it

- The open file and the current selection are offered above the prompt; one press leaves
  them out. `codevello.autoContext` decides what goes along without that press.
- `@` in the prompt searches the files of the project. **Add File to Chat** in the Explorer
  and **Add Selection to Chat** in the editor do the same from there.
- `Enter` sends, `Shift+Enter` starts a new line.
- A message sent while an answer is written waits above the prompt, where it can be taken
  back, and is sent when the answer is done. It never answers an approval or a question,
  and it is not sent after you stopped the answer: then it is back in the prompt.
- **Stop** or `Esc` ends an answer and everything it started. On an approval `Esc` denies
  it, on a question it skips it.
- The row of a command shows what the command writes while it runs; open the row to read
  it. Long output is cut in the view.
- `Ctrl+Alt+C` (`Cmd+Alt+C` on macOS) puts the cursor into the prompt.

## In the terminal

**Codevello: Open in Terminal** starts the same program as a terminal agent in the folder
of the project, in a terminal of VS Code. In the other terminals of VS Code `codevello` is
a command too: the folder of the program is added to the end of their search path, so a
`codevello` you installed yourself is found first. `codevello.terminal.addToPath` switches
that off. For a terminal outside VS Code, install the program as its
[README](https://github.com/niccasWilliams/codevello#install) describes.

The project's own instructions (`AGENTS.md`), your connections and your MCP servers are
shared with the terminal agent: what you set up in one works in the other.

## Settings

| Setting | Meaning |
| --- | --- |
| `codevello.executablePath` | Use another `codevello` program instead of the one in the extension. Absolute path; machine setting, ignored in workspace settings. |
| `codevello.autoContext` | What of the editor goes with a prompt by default: `fileAndSelection` (default), `selection`, or `never`. |
| `codevello.quickFixes` | Offer **Fix with Codevello** and **Explain with Codevello** for problems. On by default. |
| `codevello.terminal.addToPath` | Make `codevello` a command in the terminals of VS Code. On by default. |

## Known limits of the preview

- A window shows one chat at a time, and an answer is not written on in a chat you left.
- Remote workspaces (SSH, containers, WSL) run the program on the remote side, where the
  package for that platform is installed. The key is then stored there.
- Packages exist for Windows (x64, and ARM through emulation), macOS (Apple silicon and
  Intel) and Linux (x64 and ARM64, glibc 2.28 or newer).

## License

Either [MIT](https://github.com/niccasWilliams/codevello/blob/main/LICENSE-MIT) or
[Apache-2.0](https://github.com/niccasWilliams/codevello/blob/main/LICENSE-APACHE), at your
option.
