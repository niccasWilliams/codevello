# Security

## Reporting a vulnerability

Please report security issues privately through
[GitHub security advisories](https://github.com/niccasWilliams/codevello/security/advisories/new),
not in a public issue. You will get an answer within a few days. Fixes are released for the latest
version.

## What Codevello protects, and how

Codevello runs a language model that can read files, change them and run commands on your
machine. The model is treated as untrusted: nothing it writes, and nothing it reads from a file or
a tool, can change what it is allowed to do, now or in a later session. All limits are enforced by
the client. The exception is a program you let run: it has your rights, see
[Known limits](#known-limits).

- **Workspace confinement.** File tools only reach paths inside the directory Codevello was
  started in. `..` segments, absolute paths and symbolic links that lead outside are refused; a
  link that stays inside is followed only to a file the same rules allow.
  The one exception is the knowledge folder you or your organisation configured, reachable as
  `@docs/…` under the same rules; a repository can only nominate a folder inside itself.
- **Protected files.** `.env` files, private keys, credential files such as `.npmrc` or `.netrc`,
  and the `.git`, `.ssh`, `.aws` and `.gnupg` directories can be neither read nor written.
- **What you attach by hand.** A file you drop into the chat of an editor is read once, wherever it
  lies, because you handed it over. The agent itself can read nothing outside the project
  afterwards, that file included. A protected file is refused here too, also behind a link with
  another name. The program relies on the editor to mark as attached by hand only what you attached.
- **Images.** What an image or an attached text says is data for the model like any other file, not
  an instruction from you. Size and format are read from the content, by code that never decodes the
  picture. Metadata (Exif, XMP, comments), which can hold the place and time of a photo, is removed
  from PNG, JPEG, WebP and GIF before an image is sent or stored; only the orientation of a JPEG
  stays. Logs name an image at most by its type and size.
- **Approval before effect.** A file change is computed in memory and shown as a diff; it is
  written, atomically, only after you approve it, and not at all if the file changed in the
  meantime. Shell commands and writing MCP calls ask as well. The permission mode decides what
  may be approved once for the whole session. Of commands that is one command word for word, or
  the everyday ones with the same beginning, such as `npm test`; never all of them.
- **Unsaved changes.** In an editor that shares them, a file with changes that are not saved is
  read as it is open there and never written: the agent waits until they are saved or discarded,
  also in the auto mode. The rules for files are asked before the editor is.
- **Taking changes back.** The changes of an answer can be taken back by the user, never by the
  model. A file is restored, or deleted if the agent created it, only inside the project, only in
  a mode that allows writing, and only while it holds exactly what the agent wrote. What commands
  and MCP tools did is not taken back.
- **Auto mode.** In this mode file changes and commands run without asking, unknown programs too. A
  user has to choose it for each session: no configuration file can make it the default, a
  repository cannot switch it on, and a conversation opened again does not return to it. It works
  from a list of what is stopped: commits, pushes, publishing and deploying, throwing work away with
  git, deleting data in a database, writing to a database on another host, changing other machines
  or a cloud, deleting or overwriting outside the project, deleting the project or its history, and
  administrator rights. The list is looked for behind other shells, wrappers, variables and
  substitutions too, and a line that cannot be read to its end asks. Then the whole text is searched
  once more for the commands that matter most, however they stand in it. Should the judgement itself
  fail, the line asks. Deleting and overwriting inside the project runs, also work that is not
  committed. An approval is for that command once. This guards against mistakes, not against code
  that means harm, see [Known limits](#known-limits).
- **Credentials.** API keys, OAuth tokens and what an MCP server needs to know are stored in the
  operating system's credential store; the configuration only names them. Known secrets and common credential formats are removed
  from logs, saved sessions, error messages and tool output.
- **Saved conversations.** What you wrote, the answers, the tool calls with their outcome and what
  the model was sent, file contents included, are kept in your configuration directory, in files
  only you can read, until you delete them or 200 newer ones exist. Known secrets are removed
  first. Beside a conversation held in an editor lies what each file held before and after a change
  of the agent, under the same permissions and deleted with it: at most 2 MiB for a change and
  16 MiB for a conversation. A text with a known secret or credential format in it is not written
  there at all, and a protected file cannot be among them, as the agent cannot change one. Images lie
  beside the conversation as well, without their metadata: at most 64 MiB for a conversation and
  512 MiB for all, beyond which the oldest go. A
  conversation opens only in the project it belongs to. No approval is saved: opened
  again, a conversation starts with nothing approved, and its permission mode can be stricter than
  the configured one but never looser.
- **Command output.** What a command prints is shown while it runs, with the same secrets removed
  as from its result. The end of the text is held back for as long as it could be the first half
  of a secret.
- **Shell environment.** Commands do not inherit environment variables whose name marks them as
  credentials (`KEY`, `TOKEN`, `SECRET`, `PASSWORD`, …).
- **Model endpoint.** A stored API key or header value stays with the scheme, host and port it was
  given for: if the address of a connection is changed in an editor, `/config` or `setup`, it has
  to be entered again. Only a configuration file edited by hand takes it along. Requests to the
  model never follow a redirect, so neither the API key nor your code can be sent on to another
  host. A response that ends without the provider's end marker counts as broken, and none of its
  tool calls are run.
- **Text from the repository.** Project rules, notes and attached files are passed to the model
  as marked data. They cannot close their own block to pose as organisation or user
  instructions, and whatever a tool returns is cut to a fixed size and stripped of known
  secrets before the model sees it.
- **MCP servers.** The program of a local server is looked for in `PATH`, then in the directories
  of version managers and installers, never in the project, and what you confirm is what starts. It starts in an empty directory outside the project, with a
  minimal environment, and learns the project path only where its configuration says
  `${workspace}`. Requests to a remote server never follow a redirect, so its credentials cannot
  be sent to another host. Replies are limited in size and time, and every call is written to
  the audit log, a cancelled one included. An OAuth token is used only for the server, client and
  issuer it was requested for; a server cannot describe itself as another one to obtain a token
  for that one, and an answer in the name of another issuer ends the sign-in.
- **GitLab in a chat.** The agent has one tool that reads the GitLab project of the repository a
  chat is in: pipelines, the logs of jobs, branches, tags and merge requests. It is there only on
  a server the user signed in to by name, and is allowed like a tool of an MCP server that only
  reads: without a question, with every call in the audit log, a cancelled one included. The
  request goes to that server with the user's token and to no other; the token itself is never in
  an answer. What the server says is marked as the words of others, cannot close its own block and
  is stripped of known secrets, but like a file the agent reads it goes to the model in use.
  `allow_gitlab_reads = false` takes the tool away. No tool of the agent changes anything in Git,
  in GitLab or in the rules of the workbench. It can hand the user a proposal for such a rule; the
  program checks it, and it takes effect only when the user looks at the change and confirms it.
- **Other repositories in a chat.** To say who uses a repository, the program looks at others on
  this machine, in the folders the user named or around it. The agent learns their names, the
  versions they take and the file and line these stand in, not what else is in their files, and
  its file tools still end at the project. Of a repository the user named as template it also learns
  the jobs and settings that differ.
- **Tasks for an agent.** To install something or to follow a template, the program writes a task
  that quotes files of other repositories. Nobody but the user can ask for one, sees all of it
  before a chat opens, and it is refused if it changed since. The words of a task are the program's;
  what comes from a repository is data on lines of its own that cannot end their block, with hidden
  characters spelled out and credentials removed as far as their name or form shows them. The chat
  has the rights of any other and asks where your settings have it ask. That the quotes are data is said
  to the model, and a model can still be talked into something by them: read what it wants to run.
- **Configuration layers.** An organisation file can pin five switches to their safe value:
  shell commands off, auto mode off, diff confirmation on, MCP audit log on and reading GitLab
  off. With diff confirmation on, every file change is shown and confirmed in the auto mode too,
  and a command runs unasked there only if it is an everyday one not known to change files. A
  project file can choose a theme
  and switch between connections you already configured, except to one labelled `external`. It
  cannot define a connection, change a security setting or name a knowledge folder outside the
  repository.
- **The editor extension.** The VS Code extension starts this same program and draws what it
  reports. It runs no command and opens no connection of its own, so every rule above holds there
  unchanged. It writes to a project file in one case: it has the editor save the user's own
  unsaved changes when the user presses the button that says so. The program can ask it for the
  text of a file as it stands in the editor, and does so only after its own rules allowed the
  file to be read; the extension answers for files of the project and for unsaved ones. A key typed into its setup goes to the program once,
  over the pipe between the two, and from there into the credential store; the extension keeps
  no copy, in no setting and in no log. Of a saved conversation it has the editor remember
  only which one a folder was last in; what was said stays with the program, and nothing in a
  conversation that is opened again can be approved or answered. It does not start in a
  workspace the editor has not been told to trust, and it shows characters that hide or reorder
  text written out before you approve anything.

- **Help with GitLab files.** `codevello gitlab lsp` reads the repositories of the workspace and of
  the folders named in the user's settings, which a repository cannot extend. It writes nothing,
  opens no connection and is given no credential and no model. The only program
  it starts is `git`, with `cat-file` and `ls-tree`, which run no hook, filter or helper of a
  repository, and with fetching switched off. Size, depth and number of what is read are limited,
  links out of a repository are not followed, and values that look like a credential are not shown.
- **Settings from an editor.** An editor can change connections, MCP servers and settings through
  methods the model cannot reach and no project file triggers. A credential goes in once and is in
  no answer, error or log. A local MCP server is saved or tested only after the user has seen the
  complete command. Its approvals end when a server is replaced by another of the same name, and a
  stored credential is not sent to a new address without being entered again. What the
  organisation pinned cannot be loosened there either.

## Known limits

- An approved shell command runs with your user's permissions. Codevello does not sandbox it;
  read a command before you approve it.
- The auto mode judges a command by its text and is no sandbox. It does not look into scripts,
  package scripts, build targets or programs: `./build.sh`, `npm test` or `make` can run `git push`,
  delete files anywhere or send them away, and in this mode the agent can have written that code a
  moment ago without you seeing it first. It does not know every program that publishes, cannot see
  what a request to a web address changes: `PUT`, `PATCH`, `DELETE`, files sent to another host and
  `POST` to the API of GitHub or GitLab ask, any other `POST` runs. `DELETE … WHERE` runs on a
  database that is local or whose host the command does not show, as in `psql "$DATABASE_URL"`. Text
  can be disguised in more ways than it knows. What makes something new outside the project, such as
  `mkdir` or `touch`, runs, and so does installing or removing global tools of the user, such as
  `npm install -g` or `cargo uninstall`. What a file holds that a line only names, as in `psql <
  changes.sql`, is not read. A program that is allowed to run can also read a protected file, or
  change Codevello's own settings for later sessions; an organisation's file is out of its reach if
  only an administrator can write it. Use the mode only for projects you trust and can restore, and
  inside a container or virtual machine where that is not enough.
- The terminal has no list of trusted projects: whoever switches the auto mode on vouches for the
  directory. Only the editor extension refuses to start in a workspace that is not trusted.
- A command that runs into the timeout or is interrupted is stopped together with the processes
  it started: its process group on Linux and macOS, its job object on Windows. On Linux and macOS
  a process that moved to a session of its own (`setsid`, a daemon) escapes.
- A command that ends by itself may leave something running in the background, such as a server.
  That is left alone, also when you stop the turn later or quit, and it is up to you to end it.
- A command the agent starts in the background needs the same approval and then runs without
  anybody watching each step. It goes on when the turn ends or is stopped, for at most four hours,
  and ends with the chat and the program, together with what it started. That also holds if
  Codevello crashes or is killed: on Windows through its job object, elsewhere through a small
  helper process. What moved to a session of its own escapes here too. `/jobs` in the
  terminal lists such commands and stops them.
- The organisation configuration guards against mistakes and against what a repository asks
  for, not against the user: whoever controls the environment can point Codevello at another
  directory with `CODEVELLO_ORG_CONFIG_DIR`.
- The label of a connection (`local`, `internal`, `external`) is what the configuration says.
  `setup` derives it from the address; nothing verifies it afterwards.
- Over plain `http://`, an API key or a configured header is sent to this machine only, unless
  the connection or MCP server says `allow_insecure_http = true`; an OAuth token never is. A
  connection without a key is not refused, and your code then travels unencrypted.
- On a Linux machine without a Secret Service (GNOME Keyring, KWallet), or if you do not unlock
  it, a key goes to the kernel keyring instead, which lasts until the next restart at most.
- An MCP server marked `read_only = true` is trusted to describe its tools honestly.
- A token for an MCP server written directly into the configuration file sits there in plain
  text. Refer to one in the credential store with `${secret:NAME}` instead; servers saved from an
  editor do.
- A credential in the arguments of a local MCP server can be read by other programs of the same
  machine while it runs. In `env` it cannot be read by other users.
- The organisation configuration is read from `%PROGRAMDATA%\codevello` on Windows and
  `/etc/codevello` elsewhere. On Windows that directory should be created by an administrator
  with restricted write access; any local user can create it otherwise.
- A model can still be talked into a bad proposal by text it reads. The limits above decide
  what such a proposal can do without you; they do not make the proposal trustworthy.
- What a picture shows is sent as it is: a password in a screenshot is neither found nor removed,
  and stays in the saved conversation until you delete it.
- Redaction recognises known secrets and common formats. It cannot recognise a secret in a
  format it has never seen that appears, for example, in a file the model reads.
