# Codevello for VS Code

A coding agent for **your own model endpoint**. It reads your project, proposes changes
and runs commands, and it asks first: every file change is a diff you approve, every
command is shown in full before it runs.

The agent underneath is the same program as the
[`codevello`](https://github.com/niccasWilliams/codevello) terminal agent. The extension is
young: please [report](https://github.com/niccasWilliams/codevello/issues) what does not work.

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
| change or create a file | the change waits with its lines in sight; **Open diff** opens it in the diff editor |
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
which chat it is; a press there leads to it. If that chat is not in sight at
that moment, a notification names it and leads to it. An approval says which chat it belongs
to, and in a window with several folders which project, and it can only be answered in its
own chat.

Three modes decide how often you are asked:

- **Read-only**: reading and searching. File changes are refused; every shell command asks.
- **Ask** (default): every file change is shown as a diff and waits for you. A shell command
  asks until you allow it for the session.
- **Auto**: file changes and commands run without asking, deleting inside the project too.
  Commits, publishing, throwing work away with git, changes outside the project and
  administrator rights still ask, as far as the text of a command shows them; this is no
  sandbox. It is never one press away: the
  warning of the program is shown first and has to be confirmed. While it is on, a line above
  the prompt says so and switches it off. It holds for the chat it was switched on in.

Codevello can also **read in other repositories**, such as the one of a CI component or an SDK.
The folders open in the window need no question. For any other place it asks once, with the
name and place of the repository: once, for this chat or always. What you allowed for good is
listed under **Behavior** in the settings, where you take it back or turn all of this off. It
never changes anything there, in no mode; for that, open a chat in that repository.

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

A step that changed a file opens to the lines it changed, right in the chat: what went and
what came, each with its sign and its line number, a few lines around every place, and the
part of a line that differs set off. A change that waits for your answer shows them without
being asked, and wraps the lines that changed: what you allow is in sight without moving
anything, and of a very long line it is the part with the change. Of a large change the
first lines are shown and the rest is counted; **Open diff** has all of it in the editor.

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

### Several chats at the same time

**New Chat** opens a chat beside the others. Nothing stops: an answer is written on, commands
in the background go on, and an approval waits until you come to it. Up to 12 chats can be
open in a window and 4 can answer at once; beyond that the program says so, and a message
that found no room is back in your prompt.

![Three chats in one window: one that is done stands in a tab, one asks a question in the side bar, one works](https://raw.githubusercontent.com/niccasWilliams/codevello/main/editors/vscode/art/chats.png)

- **Open Chats** appears above the chat once there is more than one. Each row has the title
  and, in a line, what the chat does right now: the step it is at, what it waits for, how many
  commands run in the background. A press shows the chat. `Ctrl+Alt+J` (`Cmd+Alt+J`) offers
  the same list from anywhere, with a chat that waits chosen already.
- What you wrote in the prompt stays with its chat, and so does what is attached there.
- A chat can move: **Move Chat into an Editor Tab**, from there **Move Chat into a New
  Window**, and **Move Chat into the Side Bar** to bring it back. It is the same chat, live
  in one place. Closing its tab only brings it back to the side bar.
- A chat ends with **Close Chat**. If an answer is being written, an approval waits or a
  command runs there, you are asked first. What was said is kept, and the chat can be opened
  again from the earlier ones.
- After a reload the open chats are back where they were, each with what waited in its
  prompt. A chat is read again from the program when you look at it, not before.
- If two chats change the same file, the approval of the second says so before you answer.
  A change is only written over the text it was made from: the one you allow first is
  written, the other is then refused and its chat reads the file again. Nothing is written
  over what another chat, or you, changed meanwhile.

A question of the agent stands in the chat once, with your answer set apart below it, also
when the chat is opened again.

VS Code remembers which chats were open, where, and what was in their prompts, never what
was said. The program keeps the newest 200 chats, across all projects; `codevello config path` names the folder. An
older `codevello` program named in `codevello.executablePath` may keep no chats, or not be able
to undo or try again: that is then not offered, and everything else works as before.

## What it does not do

- **No telemetry.** The extension collects nothing and contains no code to do so.
- **No connections of its own.** The extension opens none. The program talks to the model
  endpoint you configured, to the MCP servers you configured and to the GitLab server you signed
  in to, and to nothing else. Git talks to your remotes when you fetch or push.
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
  back, and reaches the agent before its next step. It never answers an approval or a question,
  and it is not sent after you stopped the answer: then it is back in the prompt.
- Images and files are pasted, dropped (from the Explorer while holding `Shift`) or chosen with
  the button at the prompt. The chat says before you send when the model sees no images.
- The agent can leave a server, a build or the tests running and go on. Each such command stands
  above the prompt, with its output and a way to stop it, and ends with the chat.
- **Stop** or `Esc` ends an answer and everything it started. On an approval `Esc` denies
  it, on a question it skips it.
- The row of a command shows what the command writes while it runs; open the row to read
  it. Long output is cut in the view.
- `Ctrl+Alt+C` (`Cmd+Alt+C` on macOS) puts the cursor into the prompt.

## The workbench

**Codevello: Open Workbench** shows what the repository of your folder is and hangs on, in a tab
of its own. A strip above the chat has the short form: the branch and how far it is from its base,
the last pipeline, and the one step that is sensible next. Without a model the workbench works all
the same.

![The map of a repository: what its pipelines take from where, and what the build network cannot reach](https://raw.githubusercontent.com/niccasWilliams/codevello/main/editors/vscode/art/workbench.png)

- **Map**: what the repository takes from where, drawn as works: the components and packages of
  other repositories at the top, the pipeline with its jobs below them and where it all runs
  beside it, and at the bottom a warehouse for every registry with its images. A component goes
  into exactly the jobs it brings, and an image that is built here stands in its registry. The
  picture is fitted into the window, and at rest only one way is strong: what the image is built
  on, the build, the push and the delivery. For a whole folder
  every shared part is a line through the repositories that use it, with the version at every stop.
  Pick one to see only its way, its versions, who depends on it, and whether your build network can
  reach it. **Use It in a
  Repository** shows what a component, a package or a Terraform module needs and who uses it, and
  leads to a preview for one repository or for several.
- **Terraform on the map**: every stack with its environments and the number of its resources,
  the modules it calls, and which stack reads the state of which, across repositories. **Look
  Inside** goes from the stack to its groups and on to every resource, with what it hangs on.
  **Plan…** lays what a merge request or a pipeline run planned over all of it.
- **Pipeline**: stages and jobs as the files say, and how a run goes, followed live while the
  tab is in sight. A pipeline somebody has just started is told above the stages, with who started
  it and on which branch. A job that waits for a press has the button **Start…** and a failed one
  **Run Again…**; if you may not start jobs, the reason stands there. A press on a job opens its
  log in the colours of your terminal theme, with the likely cause of a failure first, the steps of
  the runner to fold, and **Find** through the whole log. **What Would Change?** reads the Terraform
  plans of a run: one sentence with the numbers, then what would lose data, then the rest by
  group, with the setting that forces a replacement. It says when a plan is incomplete, known
  only from a log or only as numbers, or of another commit. Codevello never applies.
- **Branches**: where you are and the one step to do next, then the way of this repository to
  its main branch and where your branch has arrived on it. Every branch is a small picture
  against the branch new work starts from: what it has of its own, what the other one got since,
  and where it is on this machine and on the server. A list says which branches and tags are not
  the same here and on the server, such as a tag that was never pushed, with the step that
  settles each. A planner leads to a protected main branch in small steps.
- **Versions**: what is outdated, does not exist or moves without a change of yours, with the way
  to change it, Terraform modules and providers included. A broken version is mended by a new
  one, or replaced step by step.
- **Template**: the repository that shows how others of its kind should look, and what differs
  from it: few differences, the most useful first, each with what stands on both sides. Declare
  one as meant to be so, bring the others in line, or start a new repository from the template.
- **Environment**: whether your jobs reach the internet and from where images come. Kept for a
  whole folder of repositories, for you alone or shared with the team.

A plan lies over the map like this: the stack it would change carries the numbers, and the line
above the picture says first whether data would be lost.

![The plan of a merge request over the map: the stack it changes carries what would be created, changed, replaced and deleted](https://raw.githubusercontent.com/niccasWilliams/codevello/main/editors/vscode/art/plan.png)

**Nothing changes before you have seen it.** Every action first says what would happen, who
notices and how to take it back, and looks again before it acts. Work of others is never
overwritten without that being shown, and what others use is replaced only after you typed its name.

Map, branches, versions and environment are read from the files and the Git of your machine.
Pipelines, logs and protection need a GitLab server: **Sign in to GitLab** takes a token that may
only read, or one that may also act. It is kept in the credential store of your system and sent to
that server alone. Repositories on other servers have everything else.

Installing, bringing in line and starting a repository are **tasks for an agent**. The preview
shows every task with each word the agent is told, and the folder it works in, before anything
starts. Then each task gets a chat of its own, which works in that folder and in no other, and
the workbench leads to each of them. A task for a folder the window does not have open starts
nothing: the workbench offers to open the folder and to copy the task. If more chats would
answer than can at once, the task stands unsent in the prompt of its chat.

The agent can read the same facts, and suggest a setting or a way of working. It can change none
of it: a suggestion is a card, and its button opens the usual preview.

**Ask Codevello**, where the workbench offers it, opens a chat named after the matter with the
request in its prompt, beside the chats that are at work. Nothing is sent until you send it. The
head of the workbench names the chats that work on the repository right now, each a press away.

## pyproject.toml beside its text

A `pyproject.toml` has a button in its title bar, **Open Preview to the Side** (`Ctrl+K V`, as for
Markdown). It opens a page beside the text that says what the file means, most important first:

- the project: name, version, description and the Python it needs, in words;
- the dependencies by group and optional part, each in two lines: its name with the version the
  lock file holds, and its constraint in words (`~=0.27.0` is "0.27.0 or newer, below 0.28") with
  the index, repository or folder it comes from. A small sign says whether the version is pinned,
  a range, open or any, and what is written in the file is said to whoever rests on the entry;
- what needs a look, at the top and at its entry: a version that is behind or does not exist,
  with a button that leads to the versions of the workbench;
- the sources, the commands the project installs and the named tasks;
- every tool with what is set, in one sentence, and all its settings to unfold;
- the build system, and what the jobs of the GitLab pipeline use of the file: which one installs
  with which groups, runs which tool, builds or publishes. A conclusion from a name alone is dashed
  and called a guess.

Every entry leads to its line, and the entry the cursor is in is marked. The page follows the text
while you type, before anything is saved. If the text cannot be read, the page says at which line
and keeps what it showed last. The text stays the editor's: the page changes nothing in the file.
What signs in, such as a user and password in the address of an index, is never shown. uv and
PEP 621, Poetry, dependency groups, Hatch and PDM are read; a table of a tool Codevello does not
know is listed as written.

## Writing GitLab pipelines

In `.gitlab-ci.yml` and the files it includes, Codevello helps while you type. It works from the
files on your machine, without a model, and needs no connection set up. If you are signed in to your
GitLab server, a component or file in a version you have not fetched is read from there.

- Templates for `extends`, jobs for `needs`, stages, inputs, variables and images are suggested
  with what they do and where they come from, across all repositories you have checked out.
- The list opens by itself where nothing is written yet: on a new line in a job, under `rules:` or
  `inputs:`, and with a click behind an empty key. Required inputs come first.
- A component brings the inputs it needs along as fields. If some are missing, a line above the
  include says so, and a click adds them.
- Behind `$` are your variables and all that GitLab sets, sorted by what fits the place, with what
  they mean, an example, and when they exist.
- The light bulb offers other versions and values, and for a mistake what was probably meant.
- Pointing at an include or component says what it is, its version and its inputs.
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

## Known limits

- The side bar shows one chat at a time; others are shown in tabs and windows of the editor.
- All chats of a window use the connection that is active. Model, reasoning effort and mode
  are chosen per chat.
- Each open chat starts the local MCP servers of its project for itself.
- Remote workspaces (SSH, containers, WSL) run the program on the remote side, where the
  package for that platform is installed. The key is then stored there.
- Packages exist for Windows (x64, and ARM through emulation), macOS (Apple silicon and
  Intel) and Linux (x64 and ARM64, glibc 2.28 or newer).

## License

Either [MIT](https://github.com/niccasWilliams/codevello/blob/main/LICENSE-MIT) or
[Apache-2.0](https://github.com/niccasWilliams/codevello/blob/main/LICENSE-APACHE), at your
option.
