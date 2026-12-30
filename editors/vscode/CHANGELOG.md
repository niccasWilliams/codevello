# Changelog

The extension and the `codevello` program it contains are released together and share one
version. What changed in the program is in the
[release notes](https://github.com/niccasWilliams/codevello/releases).

## 0.5.0

- **The map is drawn as works**: the parts other repositories make at the top, the pipeline below
  them, a warehouse for every registry at the bottom, and in red what jobs cannot reach. It is
  fitted into the window. Questions such as **How is our image made?** light up the way, and
  picking a part says in a sentence what it is.
- A whole folder is drawn as **Lines**: one line for every component, package, image and module
  that is shared, with the version at every stop. **World** shows the works in three dimensions,
  for those who like to look around.
- **Pipeline** follows by itself while it is in sight. Jobs that wait for a press say so and are
  started there, and a failed one is run again. Logs have the colours of the terminal, steps to
  fold and **Find**, and the likely cause of a failure stands first.
- **Branches** begins with where you are and the one step to do next, and draws every branch
  against the one new work starts from. **Here and on the server** lists the branches and tags
  that differ, with the step that settles each. Every step is shown before it is made.
- **Template** and **Environment** say in one sentence how things stand, with a picture and the
  one thing to do.
- **Help in `.gitlab-ci.yml` where nothing is written yet**: the list of what fits opens by itself
  on a new line, required inputs of a component are filled in with a click, and variables are
  sorted by what exists at that place, with their meaning and an example.
- Components that are not on this machine are read from your GitLab server, if you are signed in
  there. "No local copy was found" for a component that exists is gone.
- **What a step changed is shown in the chat**, in the colours of the language and with the part
  of a line that differs set off, also before you allow the change.
- **Codevello can read in other repositories**, such as the one of a CI component or an SDK. It
  asks once for each, with its name and place: once, for this chat or always. The folders open
  in the window need no question. It never changes anything there, in no mode. **Behavior** in
  the settings lists what may always be read, takes it back and turns all of it off.
- **`pyproject.toml` beside its text.** A button in the title bar of the file (`Ctrl+K V`) opens a
  page that says what the file means, most important first: the project, the dependencies by group
  with each constraint in words, the sources, the commands, every tool with what is set in one
  sentence, the build system, and what the jobs of the GitLab pipeline use of it.
- Beside the text the page has half the window, so a dependency is two lines: its name with the
  version that is installed, and what its constraint means. A small sign says how firmly the
  version is held, and a version that is behind or does not exist stands out, at the top too.
- Every entry leads to its line, the entry the cursor is in is marked, and the page follows the
  text while you type. If the text cannot be read, it says at which line and keeps what it showed.
- A user, a password or a token in the address of a source is never shown.
- **What commands print takes less room in the conversation**: colours, progress bars and long rows
  of passed tests are left out. Failures, warnings and totals stay.

## 0.4.1

- **Several chats at the same time.** **New Chat** opens a chat beside the others and stops
  nothing: answers are written on, commands in the background go on and approvals wait. Up to
  12 chats can be open and 4 can answer at once.
- **Open Chats**, above the chat once there is more than one, says in a line what each chat
  does right now and which one waits for you. `Ctrl+Alt+J` (`Cmd+Alt+J`) leads to any of them.
- A chat moves into a tab of the editor, from there into a window of its own, and back into
  the side bar. Closing a chat asks first if something still runs in it.
- The status bar and the notification name the chat that waits, and the icon counts the chats
  that do. An answer can only reach the chat it was asked in.
- If two chats change the same file, the approval says so before you answer, and no change is
  written over another one.
- After a reload the open chats are back, each with what waited in its prompt.
- The workbench names the chats that are at work on the repository, and **Ask Codevello**
  opens a chat named after the matter.
- A question of the agent is shown once, with your answer set apart from it, also in a chat
  that is opened again.
- In a tab or a window of its own, a chat keeps to a width that reads well.
- **Terraform in the workbench.** The map shows every stack with its environments and the number
  of its resources, the modules it calls and whose state it reads. **Look Inside** leads from a
  stack to its groups and to every resource, and stays calm with several hundred of them.
- **What a plan would change**, from a pipeline run, a merge request or the map: one sentence
  with the numbers, what would lose data first, the setting that forces a replacement, and a clear
  word when a plan is incomplete or of another commit. The changes can be laid over the map.
- **Template**, a new part: how far the repository is from the one that shows how its kind should
  look, with what stands on both sides. A difference is declared as meant to be so or brought in
  line, and a new repository is started from the template.
- **Use It in a Repository**, from the map: who uses a component, a package or a Terraform module,
  what it needs, its newest version and whether jobs reach it, for one repository or several.
- Tasks for an agent are shown in full before anything starts. Each then gets a chat of its own
  in the folder it is for, and the workbench leads to every one of them. The button counts the
  chats that would start, and a task that gets none says why before you press. A task that has a
  chat open leads to it instead of starting a second one.
- A press in the workbench is no longer lost when the page looks again at that moment, as after a
  file was saved or when the window comes back: nothing on it is made anew for the same facts,
  and what the program answers waits while the pointer is down.
- When the program cannot start, the chat says why. It stayed at "Starting" before.
- Adding a folder to the workspace or taking one away no longer stops the answers of the others.
- The cursor is in the prompt after a chat was opened, and a list you open right after stays open.
- When the program is started again, as after an update or a changed setting, the workbench reads
  again what it was showing by itself: its head, the part in sight and what was open inside the
  map. A log that was still being read when its part was left is read once you come back.

## 0.3.1

- The agent tells you sooner what it is doing, and no longer ends its work without an answer.
- What it has to say stands in its reply, not in a command that you have to approve first.

## 0.3.0

- **The workbench**: a tab with a map of what your repository uses and what uses it, its
  pipeline, its branches, its versions and the environment its jobs run in. A strip above the
  chat shows the branch, the last pipeline and the next sensible step. Every action is shown
  before it happens. Open it with **Codevello: Open Workbench**.
- **Sign in to GitLab** for runs, logs and protected branches, with a token that only reads or
  may also act.
- Help while writing GitLab pipelines: suggestions, explanations, links to definitions across
  repositories, and hints about versions beside the line.
- Images and files in the chat: pasted, dropped while holding `Shift`, or chosen with a button.
- The agent keeps long commands running in the background and goes on. They stand above the
  prompt, each with its output and a way to stop it.
- A message you write while the agent works reaches it before its next step.
- Finished steps fold into one line, and questions and approvals are short, with the rest on
  demand.
- The context window is always in sight, its length is set there, and compacting is recommended
  early.
- **Auto** now runs through and stops for a list of steps: commits, pushes, publishing, throwing
  work away, deleting outside the project, administrator rights and changes on other machines.
- The mode **Auto-edit** is gone. Where it was set, **Ask** applies, with a notice.

## 0.2.1

- The extension is published as a release. The versions before it were pre-releases only, so
  **Install** failed with "it has no release version".

## 0.2.0 (preview)

- The chat is redrawn for a narrow side bar. Reading and searching steps of an answer are
  summed up in one row that opens, a running step is marked, a failed one says why. Answers
  show task lists, tables that scroll sideways, and code with syntax colours, its language
  and buttons to copy it, insert it at the cursor or put a shell command into the terminal.
  A whole answer can be copied. The view stays where you read while an answer is written,
  and a button leads back to the end.
- **View Changes** below an answer opens all its file changes in one editor, file below
  file, with the number of files and of lines that came and went.
- **Undo** below an answer takes its file changes back, after a question that says what happens
  to each file. A file somebody changed since is named and left alone.
- The agent reads what is not saved in the editor, and asks to save it before it changes such a
  file.
- **Try again** repeats a request that failed, without sending the message or doing finished
  steps a second time.
- **View Changes** works in a chat that was opened again.
- An approval says what is asked, what it touches and why, and the directory of a command that
  leaves the root of the project first. The two answers that hold for
  the session are told apart, each takes two presses of its own, and `Ctrl+Enter` allows
  once.
- The mode, the model and the thinking level are chosen from lists that explain each entry.
  The list of models can be searched and refreshed, names the size of each context window,
  and marks models that are new.
- The mode **Auto** is switched on only after the warning of the program was confirmed, by
  pointer, keyboard or command, and a line above the prompt says for as long as it is on.
- A ring beside the prompt shows how full the context window is. It opens what takes the
  room and **Compact conversation**, and says whether the number was counted or estimated.
- The settings have a tab of their own, opened by the gear above the view: connections with
  a test that names each check, MCP servers with their state and tools, every setting of
  the program with its source and lock, and the files it reads. The set-up in the side bar
  is gone.
- A local MCP server is started only after the editor has shown its command, its arguments
  and the file behind it. Programs of nvm, Volta, asdf and Homebrew are found by their bare name,
  also when VS Code was started from the desktop.
- The empty chat asks what it can do, offers the last chats with their time and at most
  three first requests, and leads to the first connection where there is none.
- The title of a chat stands above the chat; the title bar of the view keeps its name.
- Chats are kept. The chat a folder was last in is back when the window is reloaded, with
  everything that was said, and goes on from there. **Codevello: Open Previous Chat** lists
  the chats of the folder, those of the terminal agent included, to search, open and delete,
  and the empty chat offers the last three.
- Leaving a chat while an answer is written or an approval waits asks first. The draft and
  a message that was waiting stay in the prompt.
- If the program ends unexpectedly, it is started again and the chat is opened again.
- Problems can be handed to the chat: **Fix with Codevello** and **Explain with Codevello**
  at the light bulb and in the Problems view, and commands for all problems of a file or of
  the project. They fill the prompt and send nothing; the problems go along as a mark above
  the prompt that can be removed.
- **Add File to Chat** in the Explorer and **Add Selection to Chat** in the editor.
- **Codevello: Open in Terminal** starts the program in a terminal of VS Code, and
  `codevello` is a command in its other terminals (`codevello.terminal.addToPath`).
- A change that waits can be allowed once or denied in the title bar of its diff.
- While an approval or a question waits, the icon carries a number and the status bar says
  so; a notification appears if the chat is not in sight.
- A message sent while an answer is written waits, visibly, and is sent when the answer is
  done. It is not sent after a stop.
- `codevello.autoContext` decides whether the open file, only a selection, or nothing goes
  with a prompt by default.
- The output of a command is shown in its row while the command runs.
- The empty chat offers a first request for the open file and the project.
- Help with GitLab pipeline files, without a model and without the network: templates, inputs,
  variables and images of all repositories on your machine are suggested, a job is shown as GitLab
  puts it together with the place each value comes from, definitions open in the version that is
  included, and what is certain to fail is marked. `codevello.gitlab.roots` names the folder with
  your repositories, `codevello.gitlab.enabled` switches it off.
- Commands under `script` in YAML files have the colours of a shell.
- Fixed: **Stop** did not react and selected text was lost while an answer was written.
  `Esc` now stops an answer too.
- Fixed: the row of a change lost its line counts once the change was written.
- Fixed: the prompt kept its height, and the chat lost sight of its end, when the view was
  made wider or narrower.
- Fixed: a chat at its end could stop short of it, with an approval out of sight.

## 0.1.0 (preview)

First version.

- Chat in the side bar, with streamed answers and the model's reasoning folded away.
- File changes wait for approval and open in the editor's own diff view; shell commands
  are shown in full before they run.
- Allow once, allow for the session, or deny. Characters that hide or reorder text are
  written out in what you approve.
- Modes: read-only, ask, auto-edit. The model can be switched during a conversation.
- The open file and the selection can be sent along; `@` searches the project's files.
- Model connections are set up and tested in the view. The key goes to the credential
  store of the operating system.
- Nothing starts in a workspace that is not trusted.
