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
2. Press the gear in the title bar of the view. Under **Connections**, choose your provider,
   enter the address and the key, and press **Test Connection**: it loads the models of the
   endpoint. Choose one and save.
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

What waits says what is asked, what it touches and why: a command is shown in full, a
change with its file and its lines, and below it the program's own reason for asking. You
answer with **Allow once** (`Ctrl+Enter`) or **Deny** (`Esc`).

Where it would spare you the next question, answers for the rest of the session stand below
those two: for this exact step, and for an everyday command also for commands that begin
like it. Each covers more than the step on screen, so each takes two presses, and a press on
one never confirms the other.

A change can also be answered where you read it: the diff of a change that waits has
**Allow Once** and **Deny** in its title bar, and closes once the change is answered.

While something waits for you, the Codevello icon carries a number and the status bar says
so. If the chat is not in sight at that moment, a notification leads to it.

Four modes decide how often you are asked:

- **Read-only**: reading and searching. File changes are refused; every shell command asks.
- **Ask** (default): every file change is shown as a diff and waits for you. A shell command
  asks until you allow it for the session.
- **Auto-edit**: file changes too can be allowed for the session, and are then applied
  without asking again.
- **Auto**: changes and everyday commands in the project run without asking. Anything that
  reaches further, deletes much or publishes still asks. It is never one press away: the
  warning of the program is shown first and has to be confirmed. While it is on, a line above
  the prompt says so and switches it off. It holds for the chat it was switched on in.

These rules are enforced by the program, not by the view. An organisation can ship
connections and security settings that users cannot loosen; see
[Configuration](https://github.com/niccasWilliams/codevello#configuration).

Text that comes from a model or a tool is never trusted. Characters that hide or reorder
text are written out in what you approve, and an approval can only be given once it has
been on screen for a moment, in the chat as at the diff.

## Changes

Below an answer that changed files stands one line: how many files, how many lines came and
went, and **View Changes**. It opens all changes of that answer in one editor, file below
file. A file in the list opens its own diff.

**Undo** beside it takes the changes of that answer back. You are first shown what happens to
each file, and only your yes starts it. A file goes back only while it holds exactly what the
agent wrote, and a file the agent created is deleted only then; every other file is named and
left alone. What commands and MCP tools did is not undone. The agent hears of it with your
next message.

The agent reads a file with the changes you have not saved yet. Before it changes such a file
it stops and asks: **Save and Continue** saves it, and the usual approval follows. Saving or
reverting the file in the editor answers the question too.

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
you wrote, and stands above the chat.

- The chat a folder was last in is back when the window is reloaded or VS Code is started
  again, with everything that was said, and goes on from there. **New Chat** begins another
  one, which stays new.
- **Codevello: Open Previous Chat**, the clock in the title bar of the view, lists the chats
  of the folder with the newest first, those held with the terminal agent included. Type to
  search, `Enter` opens a chat, and the bin in its row deletes it after a question. With the
  keyboard, `Tab` leads from the search to the list and on to the bin.
- The empty chat offers the last three, each with when it was last used.
- Leaving a chat while an answer is written or an approval waits asks first, and stops it.
  What you had typed and a message that was waiting are back in the prompt.
- A chat that is opened again asks again: its earlier approvals cannot be pressed. **View
  Changes** and **Undo** work there too, as long as the program has kept what a change
  replaced. It keeps that with the chat up to a limit, and never for text that looks like it
  holds a credential; without it a change shows only how many lines it was.
- A request that failed has **Try again**. It repeats that request alone: your message is not
  sent twice, and steps that were done are not done again.
- A chat is open in one place at a time. If the last one is open in another window or in a
  terminal, the window starts a new chat and says why. So it does if the file of the chat
  is gone or damaged.
- If the program ends unexpectedly, it is started again and the chat is opened again.

VS Code remembers only which chat a folder was in, never what was said. The program keeps
the newest 200 chats, across all projects; `codevello config path` names the folder. An
older `codevello` program named in `codevello.executablePath` may keep no chats, or not be able
to undo or try again: that is then not offered, and everything else works as before.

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
- Below the prompt are the mode, the model and, where the model has one, the thinking level.
  Each opens a list that says what an entry means. The list of models names the size of each
  context window, can be searched, and marks models the endpoint offers since you last
  looked; **Refresh list** asks the endpoint now.
- The ring beside the send button shows how full the context window is. Pressed, it shows
  what takes the room and offers **Compact conversation**. The number is the provider's
  count where there is one and an estimate otherwise, and says which. Where the window of a
  model is not known, tokens are shown without a share. A line above the prompt warns before
  the window is full.
- A block of code in an answer can be copied or inserted at the cursor. A shell command can
  be put into the terminal, where it waits for your `Enter`: it is never run for you. The
  whole answer can be copied below it.
- A question of the agent is answered with the digit of an option, or in your own words.
- A message sent while an answer is written waits above the prompt, where it can be taken
  back, and is sent when the answer is done. It never answers an approval or a question,
  and it is not sent after you stopped the answer: then it is back in the prompt.
- **Stop** or `Esc` ends an answer and everything it started. On an approval `Esc` denies
  it, on a question it skips it.
- The row of a command shows what the command writes while it runs; open the row to read
  it. Long output is cut in the view.
- `Ctrl+Alt+C` (`Cmd+Alt+C` on macOS) puts the cursor into the prompt.

## GitLab pipelines

In `.gitlab-ci.yml` and the files it includes, Codevello helps while you type. It works from the
files on your machine, without a model and without the network, and needs no connection set up.

- Templates for `extends`, jobs for `needs`, stages, inputs, variables and images are suggested
  with what they do and where they come from, across all repositories you have checked out.
- Pointing at a job shows it as GitLab puts it together, and the file and line of every value.
- **Go to Definition** opens the template in the version your pipeline includes.
- What is certain to fail is marked. What is not on your machine is a note, not an error.

Set `codevello.gitlab.roots` to the folder that holds your repositories, or run **Codevello: Add
Folder with GitLab Repositories…**.
[The documentation](https://github.com/niccasWilliams/codevello/blob/main/docs/gitlab.md) has the
other settings, what cannot be known this way, and how it goes with the extensions of Red Hat and
GitLab.

## In the terminal

**Codevello: Open in Terminal** starts the same program as a terminal agent in the folder
of the project, in a terminal of VS Code. In the other terminals of VS Code `codevello` is
a command too: the folder of the program is added to the end of their search path, so a
`codevello` you installed yourself is found first. `codevello.terminal.addToPath` switches
that off. For a terminal outside VS Code, install the program as its
[README](https://github.com/niccasWilliams/codevello#install) describes.

The project's own instructions (`AGENTS.md`), your connections and your MCP servers are
shared with the terminal agent: what you set up in one works in the other.

## The settings tab

The gear in the title bar of the view, or **Codevello: Open Settings**, opens the settings
in a tab of their own. What is set there is kept by the program and shared with the terminal
agent.

- **Connections**: where the answers come from. A connection is tested before it is saved,
  check by check, with the next step where one fails. A key goes into the credential store
  of the system and is never shown again; it can be replaced or removed. A connection your
  organisation provides is marked, and says what can still be changed.
- **MCP Servers**: tools from outside the editor, each with its state, its tools and the
  room they take in every request. Add one by a form or by pasting the JSON other programs
  use, with a preview of what was found. Before a local program is started for the first
  time, the editor shows its command, its arguments and the file behind it, and starts it
  only after your yes. A bare command such as `npx` or `uvx` is also found where nvm, Volta,
  asdf, Homebrew and other usual installers put it. A sign-in opens in your browser.
- **Behavior** and **Project context**: every setting with where its value comes from and
  when a change applies. A change is saved at once. What your organisation has set is
  locked and says so. The files Codevello reads (your instructions, the rules of the
  project, your notes) open in the editor from there.
- **About**: versions, the log, a restart of the program.

## Settings of the editor

These belong to VS Code and are found in its own settings.

| Setting | Meaning |
| --- | --- |
| `codevello.executablePath` | Use another `codevello` program instead of the one in the extension. Absolute path; machine setting, ignored in workspace settings. |
| `codevello.autoContext` | What of the editor goes with a prompt by default: `fileAndSelection` (default), `selection`, or `never`. |
| `codevello.quickFixes` | Offer **Fix with Codevello** and **Explain with Codevello** for problems. On by default. |
| `codevello.terminal.addToPath` | Make `codevello` a command in the terminals of VS Code. On by default. |
| `codevello.gitlab.*` | Help with GitLab pipelines, see above. |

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
