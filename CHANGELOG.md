# Changelog

Notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.0] - 2026-12-30

### Added

- **Reading in other repositories.** The agent can read, list and search files outside the project, such
  as the repository of a CI component or an SDK. It asks once for each repository, with its name and
  place: once, for this session or always. The folders open in the editor need no question. It never
  changes anything there, in no mode, and files with credentials stay closed. What you allowed for
  good stands in your settings, `readable_folders` under `[security]`, and is taken back there.
  `allow_other_repositories = false` keeps the agent to the project, and an organisation can pin that.
- Help with GitLab pipelines reads from the GitLab server what this machine lacks: a component or file
  in a version that was never fetched, or of a project that is not checked out, by tag, commit,
  branch, `1.2` or `~latest`. Only the server of the repository is asked, only if you are signed in
  there, and only to read; no `git fetch` runs. Typing never waits for it, and hints and suggestions
  are renewed when the answer is there. `codevello.gitlab.askServer` turns it off. See
  [docs/gitlab.md](docs/gitlab.md#what-is-read-from-the-gitlab-server).
- VS Code: in pipeline files the list of suggestions opens by itself where nothing is written yet, on
  a new line in a job, under `rules` or `inputs`, and with a click behind an empty key. It stays
  closed in scripts and comments, and Enter writes a new line unless something in it was chosen.
  `codevello.gitlab.openLists` turns it off.
- A chosen component brings its required inputs along as fields to fill in. Where some are missing, a
  line above the include names them and a click adds them.
- Variables behind `$` and `${` are sorted by what fits the place, with their meaning, an example, when
  they exist and, where it is known, their value here. 46 variables GitLab sets were missing. Names of
  project and group variables come from the GitLab server; their values are never asked for.
- The hint `variable-not-yet`: a variable is read before GitLab sets it, such as `CI_JOB_TOKEN` in
  `rules`.
- Versions behind the `@` of a component, projects and tags of the GitLab server, and environments
  are suggested. The light bulb offers other values for what is written, and the nearest one for a
  mistake.
- Pointing at an include, a component or `inputs` says what it is, its version and what it takes, and
  pointing at the value of an input explains the input.
- VS Code: a step that changed a file opens to the lines it changed, in the chat: removed and added
  lines with their sign and line number, a few lines around every place, the colours of the language,
  and the part of a line that differs set off. A change that waits for an answer shows them at once,
  above its answers, with the lines that changed wrapped so that nothing of them has to be moved
  into sight; of a very long line the part with the change is shown. Of a large change the first
  lines are shown and the rest is counted; **Open diff** still opens the whole of it in the editor.
- `repo/map` says what the jobs of a repository have to do with it, in `works`: the component or
  repository a job comes from, the image it runs in, the images it builds and pushes and what those
  start from, the packages it fetches, the stack it delivers to and the repository it starts a
  pipeline in. What no file says in so many words is `guessed`. The model reads the same under
  `repository` with the view `map`.
- A job that names an environment and only shows what would change there, as `terraform plan` or
  `helm diff`, is no delivery: it has `plans` in place of `environment`, and its link to the stack
  is `plans`.
- A connection of the map has a `state` and the `newest` version where the version it names can be
  compared with the tags on this machine.
- VS Code: the map of a repository opens as **Works**. At the top stand the parts other
  repositories make, a component with a peg into exactly the jobs it brings; below them the
  pipeline, and right of it where it runs; at the bottom one warehouse for every registry, with the
  images taken on the left, the ones built here on the right, and behind a red line what jobs
  cannot reach. Picking a part leaves only its way and says in a sentence what it is.
- VS Code: the works are seen at a glance. They are fitted into the window when the map opens:
  laid out denser first, then shown smaller, down to three quarters and never with words below 11
  pixels. What does not fit then scrolls inside its own frame. At rest only the main way is strong:
  what the image is built on, the build, the push and the delivery, and in red what is blocked.
  Buttons in the corner, `+`, `-`, `0` and the wheel with Ctrl make the picture larger and smaller.
- VS Code: the map of a whole folder opens as **Lines**: one line for every component, package,
  image, pipeline file and module that is shared, through every repository that uses it, with the
  version at every stop.
- VS Code: questions above the map, such as **How is our image made?** and **What is blocked?**,
  where the map can answer them.
- **A `pyproject.toml` as it reads.** `repo/pyproject` tells what the file says, with the line of
  every entry: the project and the Python it needs, the dependencies by group and optional part with
  each constraint in words and whether it is pinned, a range or open, the sources, the commands, every
  tool with its settings in one sentence, the build system, and what the jobs of the GitLab pipeline
  use of it. What is concluded from a name alone is marked as a guess. uv and PEP 621, Poetry,
  dependency groups, Hatch and PDM are read, and a table of a tool the program does not know is listed
  as written. User, password and tokens in the address of a source never leave the program.
  [docs/workbench.md](docs/workbench.md#a-pyprojecttoml-as-it-reads) has the details.
- VS Code: a button in the title bar of a `pyproject.toml` opens that view beside the text. It
  follows the file while it is typed, leads from every entry to its line, and keeps the last state
  that could be read while the text is broken.
- `repo/environment` says what the files name around the jobs, in `around`: the registries and
  package indexes with whether the rules let a job get there, the tags jobs ask a runner for, where
  jobs deliver to, and the names of variables no file gives a value. It is read from the files, no
  server is asked, and there is never the value of a variable.
- A job log comes with what an editor needs to draw it: `steps`, the parts the runner marks, each
  with a title in plain words and how long it took; and beside every line what it is (`command`,
  `error`, `warning`) and the colours it was written in, as numbers and places in the line. No
  escape sequence leaves the program, and a line that lost a secret has no colours left.
- `gitlab/log` takes `find` and gives the lines that have that text, from the whole log. It looks
  through what is shown and never through what was hidden.
- A job that has not run says why: it waits for somebody to start it, for a runner or for a stage
  before it, or it was skipped after a failure, with the jobs that failed. A run says what started
  it and who.
- `gitlab/pipeline` says in `cannotRun` why the user may not start, retry or cancel jobs, where that
  is so: the token lacks the scope, or the role in the project is below Developer. The previews of
  those changes refuse for the same reason.
- VS Code: the pipeline part follows by itself while its tab is in sight. A new run is told above
  the stages with its branch, who started it and when, and takes nobody away from what they read;
  when the server was asked last stands beside the run. Nothing is asked with the tab covered, and
  the wait grows while the server fails or asks for a pause.
- VS Code: a job that waits for a press says so and has the button **Start…**, a failed one **Run
  Again…**, and above the stages stands how many jobs wait for you, or why you cannot start them.
- VS Code: a job log in the colours of the terminal theme, with errors, warnings and commands told
  apart, the steps of the runner to fold with how long each took, line numbers, and **Find** through
  the whole log. The likely cause of a failure and the lines that say it come first. A log that is
  still written is followed at its end until you scroll up.
- `git/sync` compares the branches and tags of a checkout with the ones its server has right now:
  the same, only here, only on the server, the same name with another commit, ahead, behind, both,
  or deleted on the server. It asks the API of the server with the token of the sign-in and only
  where the remote is a project there, changes nothing in the repository, and never calls anything
  the same without having asked: signed out, offline or without a remote it says so, with the age
  of what this machine fetched last.
- Actions that put one difference right, each with a preview: `git.pushTag`, `git.fetchTag`,
  `git.deleteTag`, `git.fetchBranch`, `git.pushBranch` and `git.forwardBranch`. A tag is pushed only
  where the server has none of that name, and its preview says that a pipeline may start. A tag or
  branch of this machine is never replaced or deleted without a copy under `refs/codevello/backup/`,
  and uncommitted work stays. Nothing is forced, and nothing is deleted on the server.
- VS Code: **Here and on the server** in the Branches part lists what differs, branches and tags
  apart and the most pressing first. A row is one line: the state as a sign with a word, such as
  "Only here", both sides next to each other, and the step that settles it. What each side names
  opens below the row. What is the same is folded away. The tab says how many names differ.
- VS Code: the Branches part begins with where one is and the one step to do next, with a single
  button that stands out. Every branch is drawn against the branch new work starts from: what it
  has of its own, what the other one got since, and where it is on this machine and on the
  server. The words of Git for that (ahead, behind) are replaced by plain ones, and a short list
  says what the remaining ones mean.
- `git/branches` says for each branch what `ahead` and `behind` are counted against, in `against`.
  Each group of `git/sync` has a `label`, its state in a word or two for a row of a list.
- VS Code: where a version is chosen to be replaced, one that names another commit on this machine
  says so.
- VS Code: the map of a repository can be shown as **World**, beside Works, Graph and List: the
  works once more as a harbour in three dimensions, with a hall for every job, a yard for every
  registry, an island for every environment, and a ship for a delivery. It shows what the works
  show and nothing else, keeps what is picked, searched for and narrowed to, and is never what the
  map opens with. It draws only while something moves, follows the theme as day and night, and
  gives way to a few words with a button to the works in a theme of high contrast or where the
  window cannot draw in three dimensions. The library it is drawn with, three.js, comes with the
  extension as a script that is read only when the world is first chosen.

### Changed

- **What commands print takes less room in the conversation.** Colours and the earlier states of a
  progress bar are gone, and a long row of passed tests, build steps or waiting becomes a note with
  the number of lines and how to read them. Failures, warnings, totals and the end stay, and a failure
  in the middle of a long test run is no longer cut away with everything around it. In scripted
  sessions with test runs, build logs and Terraform plans the requests got about 40 to 50 percent
  smaller, in one that mostly reads code about 10 percent.
- When older results are shortened, a page of a file that was read again later goes with them. The
  newer result stays.
- A chosen input leads on to its default as well as to its options.
- The variables GitLab sets are suggested beside the GitLab extension too, which knows them without
  regard to the place. `codevello.gitlab.predefinedVariables` turns them off.
- A note about a version that is not on this machine says why the server did not help and what to do.
- An image a pipeline builds is an image on the map, in the registry it is put into. The map has no
  entries of the kind `artifact` any more: the files a job hands on are said with the job.
- VS Code: the graph of every connection and the list are still there, under **Graph** and **List**.
  Many jobs, images or repositories fold and unfold.
- VS Code: the map has no heading above its tools any more, and the tools are one line: the
  environments are a list to open, so that the picture has the height.
- VS Code: **Environment** shows where jobs run instead of asking first: one sentence about the
  state, the change that settles a failing job, and a picture of what is within reach and what lies
  behind the border, in the signs and colours of the map. The questions about the rules are folded
  away once they are answered, and what the files suggest can be confirmed with one button.
- VS Code: **Template** shows the way from the template to the repository: what is not here yet,
  what is done differently, what differs on purpose and what is the same. A difference is a short
  row with the one thing to do about it; what stands on both sides is behind a fold. **Bring in
  Line** is now **Hand to an Agent**, and **Meant to Be So** is **Keep It Different**.
- VS Code: the pipeline part shows jobs as rows in the column of their stage, with a sign and a word
  for the state, how long a job took or since when it runs. Jobs that ran side by side with
  `parallel` or a matrix are one group, many jobs in a stage fold, and a press on a job opens it
  beside the stages with its log.
- VS Code: in the pipeline part the stages come first. The run is two lines above them, and what
  the file has to say is one line under them that opens. With a job open the run is one line, the
  jobs a narrow list, and the log has the height that is left; what starting a job would do is in
  sight at once, with its button.

### Fixed

- A credential with a colour code in the middle of it is recognised and hidden in the output of a
  command.
- "No local copy of … was found" for a component that exists: a checkout beside the repository is
  found without `codevello.gitlab.roots`, one without a remote by its folder, addresses with a name
  from the SSH configuration, of `url.<base>.insteadOf` or of a GitLab below a path are understood,
  and a project that is only on the server is read from there. What remains says what
  `$CI_SERVER_FQDN` stands for and what helps.
- VS Code: with the YAML extension of Red Hat installed, nobody explained or suggested keywords in
  `.gitlab-ci.yml` if that extension had no schema for it, for example without access to the internet.
  Keywords are now left to it only once it has explained one.

## [0.4.1] - 2026-12-29

There is no version 0.4.0: it was tagged, and held back before anything was published.

### Added

- Several chats at the same time over one connection: up to 12 open and 4 answering. An editor is told
  the limits, and a refusal says what to do.
- The approval of a file change names the other open chats that have changed the same file or ask to.
  [docs/editor-protocol.md](docs/editor-protocol.md#several-chats-at-the-same-time) has the details.
- VS Code: several chats side by side. **New Chat** stops nothing, a list of the open chats says what
  each does and which one waits, and a chat moves into a tab, a window of its own and back. The open
  chats are back after a reload, each with what waited in its prompt.
- VS Code: the workbench names the chats at work on the repository, and **Ask Codevello** opens a chat
  named after the matter.
- **A repository as template**, for you or for the team. The program says how far a repository is from
  it, by meaning and not line by line: checks, components and their versions, tools, files and more,
  each with file and line on both sides. What differs on purpose can be declared and stays quiet.
- **Installing a component, an included file or a package**: who uses it, which inputs it needs, the
  newest version, whether jobs can reach it, and what is missing. One include that needs nothing else
  is added at once. Everything else becomes a task for an agent, as does following the template and
  starting a new repository from it, for one repository or for several with one chat each.
- **Terraform** in the workbench, read from the files and without running it:
  - The map shows where Terraform is run, the modules that are used there, and which stack reads the
    state of which, across the repositories of a folder.
  - Versions of modules and providers that are outdated, do not exist or move by themselves, changed
    like any other version.
  - What a plan in a GitLab pipeline would change, with a warning before something that holds data
    is deleted or replaced. Values are never shown.
  - Calling a module from another repository, as a task for an agent that may not apply anything, and
    modules, providers, backend and environments in the comparison with a template.
  - The agent can read the Terraform of the repository and the plan of a pipeline, without values and
    with what is incomplete or of another commit said first.

- **In the editor**, all of the above has its place in the workbench:
  - The map draws stacks with their environments, and goes one step further in: from a stack to its
    groups and to every resource. A plan of a merge request or a pipeline run can be laid over it.
  - The pipeline part reads what a run planned: one sentence, what would lose data, then the rest.
    It says when a plan is incomplete, known only from a log or as numbers, or of another commit.
  - A new part, Template, shows the distance with what stands on both sides, and leads to bringing
    in line and to a new repository.
  - Something on the map can be used in one repository or in several, with every task for an agent
    shown word for word before anything starts. Each task then gets a chat of its own, in the folder
    it is for and in no other.

### Changed

- At most 24 commands run in the background in all chats of an editor together, still 8 in each.
- When an endpoint asks for a short pause, all chats that use the same model there keep to it.

### Fixed

- What you type into the prompt in VS Code is no longer lost or put back by a few letters when the
  chat is drawn, shown again, moved to a tab or replaced by a new one at that very moment. A message
  sent at such a moment is back in the prompt, and what you write while a message waits stays when
  that message is sent.
- A prompt that is too long to send, such as a pasted log, no longer vanishes in VS Code. It stays, a
  line above it says how long it is and what the limit is, and one press attaches the pasted text as
  a file. A message too large for the program comes back into the prompt with its attachments.
- A press in the workbench of the editor was lost when the page looked again at that moment.
- A server that connected at the very moment its list was read stayed "Connecting" in the settings of
  the editor, without its tools, until something else changed.
- News that came right behind an answer of the program could be lost or replaced by that older answer
  in VS Code, such as the models an endpoint had just listed for a new chat.
- The state of an MCP server that the editor was told last could be an older one, when two things
  happened to the server at nearly the same time.
- A list that arrived late no longer closes a form that was opened in the settings meanwhile.
- A file that came or changed within a few milliseconds of another one could be missing from the
  workbench until something else changed.
- On Windows, saving a setting or a file no longer fails with "Access is denied" because another
  program, or Codevello itself, is reading it at that moment.
- A question of the model is shown once in VS Code, with the answer set apart from it, and is kept in
  full with the chat: a chat that is loaded says what was asked and answered in
  `_meta["codevello/question"]` of the call.
- A file the model writes as a whole no longer replaces what somebody else, such as another chat, has
  written since the model saw it. The model is told to read it again.
- Nor does it replace a file the model has read only in part or not at all, also where you are asked.
  The model is told which lines are missing.
- The `[REDACTED]` the model sees in the place of a credential is never written over the real value.
  Such a change is refused, in every mode, and the model is told to work around that line.
- A chat that cannot be opened again, for example because of a mistake in the configuration, goes on as
  it was, with its commands in the background and its MCP servers.
- Two changes to one file that are approved in the same moment no longer overwrite each other, and a
  new file never replaces one that has appeared meanwhile and cannot be read as text.
- Saving a connection no longer gives every open chat the same model and reasoning effort.
- The MCP servers of a chat end as soon as it is closed, and a chat can be opened again at once, even
  while an endpoint is still being asked for its models.
- A local MCP server that a launcher such as `npx` started ends with its chat, also when the program is
  killed. Until now only the launcher was sure to end.
- A chat that is closed or deleted while it is being opened no longer stays open unseen.
- A change that was approved is refused if a folder or file on its path became a link meanwhile. It
  could be written to a place outside the project.
- The agent is told when it asks GitLab for something with a number that is none. It got the newest
  pipeline or its plan, as if that were the one it asked for.
- `npm install -g codevello` right after a release could bring a package without its program. The main
  package now appears only once the files of all platform packages can be fetched.

## [0.3.1] - 2026-12-29

### Fixed

- The agent worked for a long time without saying a word, and could end without an answer. It is
  reminded of the user sooner, and a turn that did something ends with a report.
- Some models told the user things with a command that only prints them, which then had to be
  approved. Such a command is sent back, and the text goes into the reply.

## [0.3.0] - 2026-12-29

### Added

- **The workbench** in VS Code, a tab about the repository, with a strip above the chat for the short
  form:
  - A map of what the repository uses and what uses it: components, included files, images, packages
    and other repositories on the machine.
  - Its pipeline as the files say, and the runs, jobs and logs of the GitLab server.
  - Branches: where one stands on the way to the main branch and what comes next. New branch, update,
    push, merge request and version tag, and a planner for a protected main branch.
  - Versions that are outdated, do not exist or move by themselves, changed from there or at the line
    in the pipeline file. A broken version is mended by a new one or replaced step by step.
  - The environment jobs run in, for a repository or a folder of them, shared with the team if you like.
  - Every action is shown first, with who notices and how to take it back, and checked again before it
    runs. [docs/workbench.md](docs/workbench.md) describes the rules and the protocol.
- Sign-in to a GitLab server with a token that only reads or may also act. It is kept in the
  credential store and sent to that server only.
- Help while writing `.gitlab-ci.yml` and the files it includes: templates, inputs, variables and
  images from all repositories on the machine, the job as GitLab puts it together, and what is certain
  to fail. Without a model and without the network. `codevello gitlab lsp` serves other editors, see
  [docs/gitlab.md](docs/gitlab.md).
- The agent reads the map, the pipelines, the branches and, where you are signed in, the logs, and can
  suggest a setting or a way of working. It can change none of it. `allow_gitlab_reads = false` keeps it
  from the server.
- Images in a message, on all routes: PNG, JPEG, WebP and GIF, in editors and in the terminal as
  `@path`. They stay with the conversation, count in the context view, and are replaced by a note
  once they are far back. `images` of a connection says whether the model sees them, if the program
  does not find out. Metadata such as the place of a photo is removed.
- In editors, files and texts attached by hand, also from outside the project or without a file.
  Long logs are reduced to what matters, other long texts to their first lines, and the model is
  told so. Protected files stay refused.
- Commands in the background: the agent starts a server, a build or the tests and goes on working,
  looks at the output, waits for the end or stops them. They need the same approval as any command
  and end with the chat and the program, also after a crash. `/jobs` lists and stops them.
- Messages in between: what you write while the agent works reaches it before its next step instead
  of after the whole turn, with images and files, and can be taken back until then.
- Calls that only read run side by side, up to six at a time.
- Editors get the same through `_codevello/messages/…` and `_codevello/commands/…`.
- In the VS Code chat:
  - Finished steps between two sentences of the model fold into one line such as "Read 6 files, ran
    2 commands". Failed steps and file changes stay in sight, and one line at the end says what runs
    now and for how long, also when several steps run at once.
  - Questions and approvals are short: one line on what happens, options as buttons with number
    keys, the rest on demand. Every risk and the reason for asking stay visible.
  - Images and files are pasted, dropped (from the Explorer while holding Shift) or chosen with a
    button, shown before sending and scaled down to what the model takes. The chat says before
    sending when the model sees no images. Images in the conversation open larger.
  - The context window is always shown, its length is set where it is shown, and compacting is
    recommended with one button before the program does it by itself.
  - What the model suggests for the repository is a card whose button opens the usual preview.
  - Commands in the background are one line above the prompt that opens to a list with the last
    line of output, all of it on demand and a way to stop each.
  - A message written while the agent works waits in sight, can be taken back into the prompt and
    becomes part of the conversation where it was read. The prompt says what Enter does meanwhile.

### Changed

- The permission mode `auto` runs file changes and commands without asking, unknown programs too. It
  now works from a list of what it stops for: commits, pushes, publishing and deploying, throwing
  work away with git, deleting data in a database, changing other machines, deleting or overwriting
  outside the project, administrator rights, and lines that hide what they run. Deleting inside the
  project runs. An approval in it is for one time. It is still chosen for one session at a time and
  still no sandbox, see [SECURITY.md](SECURITY.md).
- `require_diff_confirmation` is off by default. Switched on, by the user or the organisation, it has
  every file change shown and confirmed in `auto` too. It no longer turns that mode off.
- More files count as run by other programs and always ask, such as `.githooks`, `lefthook.yml`,
  `.mcp.json` and `*.code-workspace`. Templates such as `.env.example` are no longer protected.

### Removed

- The permission mode `auto-edit`. Configurations, saved conversations, scripts and editors that
  still name it get `ask`, with a notice.

### Fixed

- On Windows, umlauts and other special characters in the output of a command are readable.
- What a gateway found wrong with a request is shown, instead of the start of the request.
- A turn no longer ends after 40 rounds of tool calls. Repetition without progress still leads to a
  question.
- Questions of the model are short: overlong ones go back to it instead of to the user.
- The model says in short sentences what it is doing, and is reminded if it works in silence.

## [0.2.1] - 2026-12-28

### Fixed

- The VS Code extension is published as a release and no longer as a pre-release only, which the
  plain install button refused. The program itself is unchanged.

## [0.2.0] - 2026-12-28

### Added

- `codevello acp` saves every conversation while it runs. An editor can list the conversations of
  a project (`session/list`), open one again with its messages and tool calls (`session/load`) or
  without them (`session/resume`), and delete one (`session/delete`). The title is the first line
  you wrote.
- The output of a command is shown while it runs and with its result, in the terminal and in
  editors. Before, only the exit code was.
- Permission mode `auto`: changes and everyday commands in the project run without asking, risky
  ones still ask. It is chosen for one session at a time with `/mode` or `--mode auto`;
  `allow_auto_mode = false`, also among the settings of an editor, turns it off. It is no sandbox,
  see [SECURITY.md](SECURITY.md).
- Everyday commands that begin alike, such as `npm test`, can be allowed for the session.
- When the model repeats a call that brings nothing new, it is told so, and the third time you are
  asked how to go on. The same happens after six steps in which nothing worked.
- Requests to the Anthropic API mark what the next one repeats, so that it is read from the cache.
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
- Editors can manage MCP servers: add, change, test, switch off, reconnect and delete them, sign in
  and out, and take over the servers of another program from its JSON. Each shows its state, its
  tools with whether they write, about how many tokens they take, and what helps when it fails.
- Editors can read and change the general settings one by one, with where each value comes from and
  whether the organisation pinned it. Open chats follow, most of them at once.
- Editors can show what fills the context window, part by part, and compact a conversation with
  `/compact`.
- `${secret:NAME}` in the headers, variables, arguments or address of an MCP server stands for a
  value in the credential store. `codevello mcp secret` stores one.
- Editors learn of new models by themselves: the connection in use is asked for its list when a chat
  opens and then at most every six hours, over all windows together. New models are marked until
  they were seen, and the one in use never changes. `discover_models = false` under `[security]`
  switches it off, for everybody if the organisation sets it.
- Where there is no list of models, as for Azure deployments, editors can say why and what to enter,
  and remove models the user entered.
- `codevello gitlab lsp`, a language server for GitLab pipeline files: suggestions, explanations,
  definitions and hints across all local repositories, without a model and without the network. See
  [docs/gitlab.md](docs/gitlab.md).
- [docs/editor-protocol.md](docs/editor-protocol.md) describes everything Codevello adds to the
  Agent Client Protocol.
- The approval of a command that moves out of the root of the project first, such as
  `cd web && npm test`, names the directory it runs in.
- What a file held before and after a change is kept with the conversation, so that an editor can
  compare it after the chat was opened again. Deleted with the conversation, limited in size, and
  never written for texts that hold what looks like a credential.
- An editor can take back the file changes of an answer. Only files that still hold what the agent
  wrote are touched, the others are named, and the agent is told. What commands did stays.
- In an editor, the agent reads files as they are open there, with what is not saved yet, and
  changes no file with unsaved changes: it asks to save or discard them first, in every mode.
- An editor can repeat a request that failed. The message is not sent twice and no tool runs again.

### Changed

- In an editor, a chat opens at once: MCP servers connect in the background, and a slow or broken
  one no longer holds it up.
- Saving a setting changes only that setting in the configuration file. Comments, unknown entries
  and what another window or the terminal changed meanwhile stay.
- An MCP server that ends right after its start is reported with what it wrote.
- Instructions, project rules and personal notes changed while a chat is open in an editor apply
  from the next message on.
- Allowing a shell command for the session covers that exact command. Before, it covered every
  later command.
- Long conversations send less: older long tool results are shortened once that saves enough, the
  same text is not sent twice, `read_file` returns up to 600 lines or 48,000 characters at a time
  and cuts very long lines.
- An edit whose text is not found is answered with the closest lines and what differs; one that
  matches several places names them. Line endings no longer have to match. A tool call with a
  slightly wrong form, such as a number as text, is understood; others are answered with what is
  missing.
- At most 200 conversations are kept, those of the terminal included. Saving another one removes
  the one that was not written to for the longest time.
- The directory of saved conversations can be opened by its owner only.
- A command that starts something in the background, such as `server &`, returns when the shell
  ends instead of at the timeout. What it left running keeps running, and the model is told.
- The test of a connection without a model answers an editor with the models to choose from, as a
  state of its own (`chooseModel`) and no longer as a failure.
- The built-in demo is no longer listed among the models once there is a real connection, unless it
  is in use.
- A local MCP server named by its command alone, such as `npx`, `uvx` or `docker`, is also found where
  nvm, Volta, fnm, asdf, mise, Homebrew and the usual installers put programs. An editor started from
  the Dock or a menu often does not know them. What is confirmed is what is started.

### Fixed

- Tokens the Anthropic API read from its cache count towards the size of the conversation.
- A stored API key or header value no longer goes along when the address of a connection changes to
  another scheme, host or port. Editors, `/config` and `setup` ask for it again, and the old key is
  removed.
- A request the endpoint refuses as too long is summarised and sent once more instead of ending
  the turn.
- Requests are also repeated after 408, 500 and connections that break before an answer begins,
  and wait as long as `Retry-After` asks, up to 20 seconds. An answer that has begun is never requested again.
- An approval for the session no longer carries over when an MCP server is replaced by another one
  of the same name.
- A mistake in the configuration file is reported to an editor with its line, not with its text,
  which can hold a key.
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
