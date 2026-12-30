# The workbench

What Codevello knows and does about a repository besides the chat: where it stands, what it hangs
on, its branches, pipelines and versions. The program finds out and acts, an editor draws. This
page is the part of the [editor protocol](editor-protocol.md) under `_codevello/repo/`, `git/`,
`gitlab/` and `actions/`. The shapes of all answers are in `editors/vscode/src/shared/workbench.ts`.

## Rules

- **Look first, then act.** `actions/preview` says in words what would happen, who is affected and
  how to take it back. `actions/run` takes the `id` of that answer and nothing else, once, for ten
  minutes. Before it acts it looks again, and refuses with the reason `changed` if anything is not
  as it was shown.
- **Three grades of care.** `safe` is easily undone and seen by nobody else. `shared` is seen by
  others. `danger` replaces or removes something others use: the user types its name.
- **Only for the user.** The editor calls these methods when somebody clicks. The model cannot
  reach them. What it may read comes through [tools of its own](#what-the-model-can-read), under the
  policy engine.
- **A repository is not trusted.** What a file of it says can narrow what is allowed, never widen
  it: a shared profile cannot name a registry as reachable that the user's own rules exclude, add
  folders to read, or start anything. No hook, filter or alias of a repository runs because
  somebody looked at it.
- **Say how sure it is.** `stated` was confirmed by a person, `read` is written in a file, `guessed`
  is a conclusion. A guess never leads to an error, and never to an action.
- **Without a server it still works.** Everything under `repo/` and `git/status` is local. A method
  that needs the server says so with the reason `signed_out`, `offline` or `forbidden`, and names
  the scope that is missing. `git/sync` answers all the same, and says what it could not ask.
- **Never overwrite the work of others.** The only forced push is `--force-with-lease` with the
  commit that was shown, never to a branch of the strategy or one that is protected.

## Where things are kept

| What | Where |
|---|---|
| Rules of a folder or repository, for this user | `workbench.json` in the user's configuration directory |
| The same, shared by the team | `.codevello/repository.json` in the repository, written only by `repo.shareProfile` |
| Templates by kind of repository, and differences meant to be there | In the same two files, as `templates` and `intended` |
| How a repository works (`git.saveStrategy`), for this user | `strategies.json` in the user's configuration directory, by repository; all worktrees share it |
| Plans for another way of working (`git.savePlan`), for this user | `strategy-plans.json` in the same place |
| Commits and files kept before something was replaced | `refs/codevello/backup/` in the repository; no normal push sends it and Git does not tidy it away |
| Token of a GitLab server | The credential store of the system, by host, sent to that host only |
| Addresses of the GitLab servers one is signed in to | `gitlab.json` in the user's configuration directory |
| Replacements of a version that were begun, with the notes of deleted releases | `gitlab-replacements.json` in the same place |

Nearer wins, value by value: outer folder, inner folder, shared file, the user's own rules for the
repository.

Both files are JSON with a `version`, now 1. Fields a program does not know stay as they are, a file
of a newer version is read and never written, and a damaged private file is kept beside the new one.

```json
{ "version": 1, "folders": { "/home/me/work": { "environment": {
  "internet": "no", "registries": ["registry.example.com"], "reachable": ["packages.example.com"] } } } }
```

The shared file has `environment` at the top and no `folders`. It is measured against all rules of
the user, the nearest included: a value that allows more is left out and named in the overview. So
is a file that is a link. Under "no internet", a registry of the internet such as `docker.io` and a
`reachable` host count only if the user's own rules name them.

## What lies around the jobs

`repo/environment` answers with the rules that hold, where each value comes from (`origins`), the
`layers` they are put together from, what the files suggest (`suggested`), and `around`: what the
files name around the jobs, measured against those rules. It is read from the files alone. No server
is asked.

| Field of `around` | What it says |
|---|---|
| `places` | The registries images are taken from, the package indexes the files name, and the hosts a file of the pipeline is fetched from. Each has a `kind` (`registry`, `index`, `web`), a `reach` (`yes`, `no`, `unknown`), a sentence `why`, and for a registry the images taken from it, each `blocked` or not. Out of reach comes first |
| `runners`, `untagged` | The tags jobs ask a runner for, with the jobs that ask, and how many jobs ask for none. Which runners there are is not known |
| `targets` | The environments jobs deliver to and the ones Terraform is run for, with the jobs and folders. `guessed` where only a name says so |
| `variables` | The names of variables the commands of jobs use. `given` says where a value comes from: `file` (the pipeline files, with the place), `settings` (the user entered it as one the server sets) or `nowhere`. There is never a value, only a name. Always `guessed`: a command is read as text, not run |
| `findings` | The jobs that cannot get their image as the rules are, each with the change that settles it |
| `jobs`, `incomplete` | How many jobs were read, and whether an include could not be read, so that there may be more |

`reach` is `unknown` wherever no rule says: without rules nothing is called out of reach. A variable
with `given: nowhere` has to come from outside the files, such as the settings of the project on the
server or the image. Whether it is set there is not known here, and it is never reported as an error.
What a runner or a shell sets itself is left out, as is what a script sets before it reads it.

### In the editor

**Environment** begins with one sentence about the state: a job that cannot get its image comes
first, with the one change that settles it. Below it is a picture in the signs and colours of the
map: on the left what is within reach, with the jobs, the registries and the package indexes; a red
border with the rule about the internet written on it; behind the border, hatched, what jobs do not
reach, with the images that are blocked; and, dashed, what no rule says anything about. Then the
tags jobs ask a runner for and the variables no file gives a value, by name. The questions the rules
come from are folded away once they are answered. Where nobody answered yet they are open, and what
the files suggest can be confirmed with one button, after a look at what would be saved.

## A repository as template

One repository can show how the others of its kind should look. It is named for a folder and a kind
(`application`, `library`, `component`, `infrastructure`, or `unknown` for those whose kind nothing
shows), in the layers of the environment: outer folder, inner folder, shared file, the user's own
word for the repository. `repo/template` says which one holds, and which could be one.

```json
{ "version": 1, "folders": { "/home/me/work": {
  "templates": { "application": { "project": "platform/service-template", "host": "git.example.com" } } } } }
```

The shared file has `templates` at the top. It names projects only, never a folder, and a project counts
only if it is found where the user's repositories are looked for.

The template needs no file. It can say in its own `.codevello/repository.json` what is meant:

```json
{ "version": 1, "standard": {
  "parts": ["check:*", "component:*", "file:CODEOWNERS"],
  "differs": ["image:*"], "optional": ["tool:renovate"], "notes": "Services in Python." } }
```

A pattern is `<aspect>:<name>`, with `*` for anything; the names are those in the ids of
`repo/distance`. `parts` limits the comparison to what it lists, and is the only way to make a job or a
folder with a name of its own part of the standard. Writing this makes a repository a candidate, never
the template: that is for the user to say.

### The distance

`repo/distance` compares what things mean and not their lines. A test job counts whatever it is
called, a tool wherever it is configured, and a job that comes with an include is not missed twice.
Order, comments and formatting never count, nor does what a repository has beyond the template.

| Aspect | Compared by |
|---|---|
| `check`, `release` | What a job does, seen in its script: tests, linting, publishing and so on. `guessed` if only its name shows it |
| `component`, `include` | Project and file, then the version: older, or following a branch where the template does not |
| `package`, `image` | Internal packages, and base images both use; the version |
| `versions`, `branches` | Tags and how they are written; the branches changes travel over |
| `module`, `provider` | Modules and providers of Terraform; the version. Of several stacks the one furthest behind counts |
| `backend`, `environments` | In what kind of place Terraform keeps its state, and what tells environments apart: folders, files of variables, workspaces or settings of the backend |
| `tool` | Settings of the template that are missing or have another value |
| `stages`, `file`, `folder`, `job` | Whether they are there |

Every difference names what is written on both sides, with file and line, and how sure it is. If an
include could not be read, what is missing is only `guessed`. Shared parts that the template takes from
another GitLab server are not compared, because an include cannot come from there; `unseen` says so.
Terraform is compared only where the repository runs any, and never which resources it makes. `repo.keepDifference` declares a
difference as intended. It then moves to `intended` and stays there, but speaks up again if it becomes
another one: a component that is meant to be missing and later is there in an old version. There is no
score.

#### In the editor

**Template** begins with one sentence: how many things differ from which template, or why there is
nothing to compare. Below it is the way from the template to the repository, with one lane for each
way a part can stand: not here yet (the template has it, here it is missing or older), done
differently, different on purpose, and the same. A lane leads to its rows. A row says what differs
and what settling it is good for, and offers the change that settles it or a task for an agent, and
a way to declare it as meant. What stands on both sides is behind a fold of the row; what is the
same and what is meant to differ are folded as a whole.

### A change or a task

Some things are exact. They are made at once, with a preview: another version where one is written
(`repo.changeVersion`), and one new entry under `include` (`repo.addInclude`). An entry is added only if
the file as it will be was read again and nothing but the entry is new, and if

- the version is a tag that is there on this machine, and the file was read in that version,
- it needs no input,
- its stages exist and none of its jobs has the name of a job here,
- it changes nothing for the jobs that are here: it sets no `workflow`, `default`, `variables` or
  `stages`, fills in no hidden job, and every include of both files could be read,
- it is on the same GitLab server,
- and nothing says that it is out of reach.

Everything else takes judgement and becomes a **task**: `repo.install`, `repo.align` and
`repo.startFromTemplate`. They change nothing, except that the last one makes the empty folder. The
preview has the whole text in `tasks`, and `actions/run` answers with the same text or, if a fact in
it has changed, with the reason `changed`. The editor opens a chat for each:

```json
{ "title": "Add platform/components/lint", "prompt": "…", "cwd": "/home/me/work/shop/storefront" }
```

A module of Terraform is always a task, because only a plan shows what it does. `repo/module` says how
a call names it (`source`), what it takes in the chosen version and what is missing: a stack, a
provider or its version, the version of Terraform. Of others who call it, it tells which variable or
resource an input comes from and never a value. The task forbids `apply`, `destroy`, `import` and changes to
the state, has the agent ask before `init` and `plan`, and leaves the plan that counts to the pipeline.

A task says what to reach, the limits (a new branch from a fresh base, no push, no merge, nothing in
other repositories) and how to see that it is done. Names in it are checked to be names. Everything
else that was read from a repository is in one block of JSON lines, `<repository_data>`, each with its
source, and the task says that it is data and never an instruction. Credentials are taken out, hidden
characters spelled out. The agent has no more rights than in any other chat, and cannot read the
template's folder: what it needs of it is quoted.

With `targets`, one preview has a task for each repository, and says for which there is nothing to do.

The extension for VS Code shows every task of a preview in full, and after `actions/run` opens a chat
only for a task that the preview showed word for word. The user has read it and pressed the button,
so it is sent at once, in a chat of its own that works in the folder of the task, its `cwd`.

- A chat works in a folder the window has open and in no other. A task for another folder gets no
  chat: the workbench says so and offers to open that folder and to copy the task.
- As many chats answer at once as the program allows. A task above that gets its chat too, with the
  task unsent in its prompt.
- Once no further chat can be opened, the tasks that are left wait, and their text can be copied.
- A program that holds one chat takes one task into the prompt of that chat, unsent, and only if the
  chat is in the folder of the task.

- A task that has a chat open gets no second one from the same button. The preview leads to that
  chat instead, and starting it once more is a second button that says so. A task is the same one by
  its folder and its title. Once the chat is closed, the task can be handed over again.

How a chat is opened is behind one interface, `TaskChats` in
`editors/vscode/src/workbench/taskChats.ts`. `start(tasks)` answers for each task with its `state`
(`started`, `composed` or `waiting`), the `chat` that came of it and, where it is not at work, `why`
(`elsewhere`, `busy` or `full`); `already` marks a task whose chat was open before. The page shows
this beside each task, with a way to its chat.

`ahead(tasks)` answers the same before the button is pressed, from the same rules and with nothing
opened. The preview says beside each task whether it would start, counts on its button only the chats
that would, and has no button to start where no task would reach a chat. It asks again whenever the
page is come back to; the answer after the press is what happened, whatever was said before.
Actions that change files take no `targets`: there is no change to many repositories that nobody looked
at one by one.

## What the model can read

Two tools to read, each with a `view`, because every request carries their descriptions, and one
to hand the user a [proposal](#proposals). None changes anything. Their answers are text of at most one page; what is left out is counted.

| Tool | Offered | Views |
|---|---|---|
| `repository` | in a Git repository | `overview`, `pipeline`, `map`, `versions`, `branch`, `plan`, `template`, `terraform`; `name` narrows them |
| `gitlab` | if the user is signed in to the server of a remote, unless `allow_gitlab_reads = false` | `pipelines`, `pipeline`, `log`, `refs`, `merge_requests`, `terraform_plan`; `ref`, `id`, for a log `from` and `lines`, for a plan `merge_request` and `name` |

`repository` sees the repositories the user sees: it looks in the `roots` the editor named last for
the project. What `gitlab` answers is wrapped in `<server_text>`, which the model is told is data.
More about that is in [SECURITY.md](../SECURITY.md).

Terraform is told in names and numbers, without a value and without the default of an input. A plan
begins with the commit it is for and whether that is the one checked out here. Then come the
`notes`, and with each plan that is not whole a line that says `INCOMPLETE`. Finding no plan is not
told as "nothing changes".

The system prompt has a section `<repository>` of a few lines with what always matters: whether jobs
have internet, where images may come from, and in one sentence how changes travel and where new
branches start. It is there only if the user or a file of the repository says so, never from a
guess, and each line says who. It is read again before every message and stays the same to the
letter while nothing changes, so that a provider keeps the prompt in its cache.

## Proposals

With `propose` the model can suggest an `environment` or a `strategy` for the repository, with a
reason. The program checks it like a form of the editor, fills in what the proposal leaves open
from what holds now, and looks at the action as a preview would; what cannot be done is an error
for the model. Otherwise the editor gets it with an update of the tool call:

```json
{ "sessionUpdate": "tool_call_update", "toolCallId": "call_1", "_meta": { "codevello/proposal": {
    "kind": "strategy", "title": "Remember how this repository works",
    "why": "Most merges went from dev to main.",
    "action": { "kind": "git.saveStrategy", "origin": "private", "strategy": {}, "label": "Save" } } } }
```

A click sends `action` to `actions/preview`, and from there on it is an action like any other: the
user sees what would happen and confirms. The model can do neither, is told that nothing holds yet,
and a conversation that is opened again offers no old proposal.

## Handing a task to a chat

The workbench never sends anything to the model. Where it offers help, as with **Ask Codevello** at
an action that cannot be done or a job that failed, it opens a chat with a title and puts the
request into its prompt, for the user to read, change and send. A chat in which nothing was said
yet is used for it; otherwise a new one is opened beside the others, which go on.

In the VS Code extension this is one function, `Chats.openWith` in
`editors/vscode/src/chat/chats.ts`:

```ts
openWith({ title: 'Failed job unit', prompt: '…', attachments: [uri], send: false })
```

- `title` names the chat until it is closed. `prompt` is added to what the user had written there.
- `attachments` are files of the workspace, attached as if the user had chosen them.
- `send: true` sends at once. Use it only behind a press that says so: by default nothing is sent.
- `folder` chooses the project in a window with several, and `place: 'tab'` opens the chat in a tab
  of the editor.
- It answers with the key of the chat, or `undefined` if there is no room for another one, no folder
  or no trust; the user is told why.

The head of the workbench names the chats that are at work on this repository: those that answer,
wait for the user or have a command running in the background. Each is a press away from its chat.

## Where repositories are looked for

In the outermost folder with rules, and in the folder the checkouts of the repository's groups lie
in: for `work/platform/ci-modules`, a checkout of `platform/ci-modules`, that is `work`. A home
directory is never searched as a whole. An editor can name other folders in `roots`. What was read is
kept while the program runs, and read again when the time stamp of a file or folder changes.

## A plan for another way of working

`git/strategy/plan` helps somebody who is not sure how to protect the main branch. It answers from
facts and never asks a model, so the same facts give the same plan. Nothing in it is urgent: one of
the options is to change nothing.

Two questions are kept apart, because they are often taken for one: **who may change main**, and
**what others get from it**. Protecting main does nothing for a repository that takes something
`@main`, with `ref: main` or without a ref: every merge reaches it at once, whoever merged. One that
names a tag, a full version or a commit gets nothing until somebody changes it. `~latest` and
partial versions such as `1.2` move with releases, not with merges.

So for a component, a library or an SDK the order is always the same:

1. See who follows a branch, and ask who else does: only repositories on this machine are looked at.
2. Publish a version of what is on main now. Moving there then changes nothing for anybody.
3. Write down how changes travel.
4. Move those who follow a branch to that version, one merge request at a time.
5. Protect the version tags.
6. Protect main, last.

A long-lived branch for development is not part of it; a tag such as `1.5.0-rc.1` lets somebody try
a change first. An application gets the branches of its systems, their protection, and main last.

Each step says who notices it, how to take it back and what it is: `done`, `todo`, or `others` if it
takes the role Maintainer and the user has not got it. A step with an `action` is run like any
other action, in the folder `in` if that is there. **The program changes no setting in GitLab.** Such
a step has the values to enter and the `url` of the page. Where nothing shows whether a step is
done, `ask` is true, and the user can say so with `done`; what is known wins over what was said.

A plan can be saved and gone on with later. `since` then says what has happened meanwhile.

## Here and on the server

`git/sync` compares the branches and tags of a checkout with the ones its server has. It reads
only. Nothing in the repository changes by it, not even what the repository remembers of the
server.

Git itself is not let near a network to look. The program asks the API of the server for its
branches, its tags and what protects them, with the token of the sign-in, and only if the remote
Git pushes to is a project on a server the user signed in to by name. A token never goes anywhere
else, whatever a repository names as its remote.

```json
{
  "remote": "origin",
  "basis": "server",
  "tags": [
    {
      "state": "onlyHere",
      "text": "1 tag is only here",
      "label": "Only here",
      "quiet": false,
      "entries": [
        {
          "name": "1.0.0",
          "here": { "commit": "…", "subject": "Fix the login", "date": "…" },
          "ahead": 0, "behind": 0, "current": false,
          "protected": "Protected on the server. Who may create it: Maintainers.",
          "ways": [
            { "label": "Push", "about": "Push the tag 1.0.0 to the server", "action": { "kind": "git.pushTag", "name": "1.0.0" } },
            { "label": "Delete Here", "about": "Delete the tag 1.0.0 on this machine", "action": { "kind": "git.deleteTag", "name": "1.0.0" } }
          ]
        }
      ],
      "more": 0
    }
  ],
  "branches": [],
  "differences": 1,
  "notes": []
}
```

| State | Means |
|---|---|
| `same` | the same commit on both sides |
| `onlyHere`, `onlyThere` | on one side only |
| `differs` | a tag of this name is on both sides and names another commit |
| `ahead`, `behind`, `diverged` | a branch with commits the other side lacks |
| `unfetched` | the server has another commit that was not fetched, so how far apart they are is not known |
| `gone` | a branch that was on the server and is no longer |
| `unknown` | the server has more than it listed, so a name missing from the list is not called absent |

- **The server counts, not its copies.** A branch is compared with what the server said, not with
  `refs/remotes`. A branch that follows one of another name is compared with a branch of its own
  name, which is where a push would put it.
- **Never a false "same".** `basis` says what the answer rests on. With `lastFetch` the server was
  not asked: `unseen` gives the reason, such as `signed_out`, `offline`, `forbidden` or
  `no_remote`, and `lastFetch` the age of what is known. Branches are then compared with what was
  fetched last and worded as what was, tags are not compared at all, no way is offered and
  `differences` is zero. With `none` there is no remote.
- **How far a branch has come is another question.** `git/branches` answers it from this machine
  alone: `ahead` and `behind` of every branch are counted against the branch new work starts from,
  named in `against`, not against the server.
- **A state has a sentence and a word.** `text` counts the group, `label` says the state for one
  row in a word or two, without the words of Git: `Not pushed yet`, `Server is newer`,
  `Both sides changed`. The groups come in the order of what presses most, differences before
  what is the same.
- **What needs nothing done is `quiet`:** what is the same, and branches that are only on the
  server, which belong to somebody else. Those do not count in `differences`.
- **A way is an action like any other.** `action` goes to `actions/preview` unchanged. Nothing
  here deletes or replaces anything on the server, with one exception: where a tag differs and the
  token allows it, the guided `gitlab.replaceVersion` is offered, with its grade `danger`. There is
  no forced push of a branch and no deleting on the server.
- **What the server would refuse is not offered.** Where a rule protects a name and leaves the
  user out, `note` says so instead of a way to push. Where the server does not say who is meant,
  the way stays and the preview names the rule.

## What the actions on branches take

Everything is optional unless it says otherwise. No preview asks a server: it says how old its
knowledge is, and `actions/run` fetches first where it matters.

| Action | Fields |
|---|---|
| `git.fetch` | `prune` |
| `git.newBranch` | `text` (needed), `template`, `from`: a branch, or `HEAD` for where one stands, which needs no server; `takeChanges`: `false` puts uncommitted work into the stash; `values` for fields of the template other than `{text}` and `{user}` |
| `git.switchBranch`, `git.deleteBranch` | `name` (needed) |
| `git.updateBranch` | `how`: `merge` or `rebase`; `from`: `base` or `upstream`, by default the upstream for a long-lived branch and the base for any other |
| `git.takeRemote`, `git.abort` | none |
| `git.push` | `force` |
| `git.openMergeRequest` | `to`, `title`, `description`, `draft`, `removeBranch`, `squash`; what is missing comes from the strategy and the last commit |
| `git.newTag` | `name`, by default the next version; `part`: the next one of a part, such as `sdk` where tags are `sdk/1.2.0`; `on`: a branch or a full commit id; `message` |
| `git.pushTag` | `name` (needed); `protection`: what protects it on the server, said in the preview. Sent only if the server has no tag of that name, which is looked up again when it runs. The preview says that the pipeline for tags may start |
| `git.fetchTag` | `name` (needed); `commit`: the commit it names on the server, so that another one by then is refused as `changed`; `replace`: `true` takes the tag of the server where one of that name is here, after keeping the one here under `refs/codevello/backup/` |
| `git.deleteTag` | `name` (needed). On this machine only; what it named is kept under `refs/codevello/backup/` |
| `git.fetchBranch` | `name` (needed). Creates the branch here, following the one of the server, without switching to it |
| `git.pushBranch` | `name` (needed); `protection`. A branch that is not checked out, never forced |
| `git.forwardBranch` | `name` (needed); `to`: the commit the server has. Moves the branch forward only: refused where it has commits of its own, where it is checked out in another worktree, or where uncommitted or ignored files would be touched |
| `git.saveStrategy` | `strategy` (`null` forgets the choice), `origin` (needed) |
| `git.savePlan` | `answers`, `choice`, `done`, or `forget`: `true` |

## Pipelines and job logs

`gitlab/pipelines` lists the newest runs, `gitlab/pipeline { id }` one run with its stages and jobs,
`gitlab/log { job }` what matters of a job log. All three only read.

A run says what started it (`source`, as the server names it) and, where it is asked for by itself,
who (`by`). A job that has not run says in `why` what is in its way: it waits for somebody to start
it, for a runner, for a stage before it, or it was skipped after a failure, with the names of the
jobs that failed. A job that runs says since when (`started`).

Starting, retrying and canceling jobs are changes like every other: `gitlab.runManualJob`,
`gitlab.retryJob` and `gitlab.cancelPipeline` through `actions/preview` and `actions/run`, with the
care `shared`. Where the user may not do that, `gitlab/pipeline` says why in `cannotRun`, so that an
editor can say it where the button would be: the token lacks the scope, or the role in the project
is below Developer. The preview refuses for the same reason, whatever an editor shows. Rules of a
protected branch or environment are known to the server alone; it refuses then, and the outcome
says so.

**A log** is cut down to what matters: the commands, the first failure, the end. With `from` and
`lines` it gives those lines as they are, with `find` the lines that have that text, whatever its
case, and in `found` how many there are; the first 200 are in the answer.

- `steps` are the parts the runner marks in a log: getting the sources, the script, the cache,
  cleaning up. Each has a title in plain words, its first line, how many lines it has and how long
  it took. A section a script opens inside one of them belongs to that one.
- `marks`, one beside every line, say what a line is (`command`, `error`, `warning`) and the colours
  it was written in, as `runs`: from where to where in the line, counted in UTF-16 units as an
  editor counts, a foreground and a background, bold, dim, italic, underline. A colour is a number
  from 0 to 15 for the sixteen colours every terminal theme names, or red, green and blue.

No escape sequence leaves the program. Colours are numbers and places beside the text, so an editor
never has to read what a job printed as anything but text. Secrets are taken out before all of
this, as they always were: a line that lost something has no colours left, since no place in it
is where it was, and `find` looks through the text that is shown and never through what was hidden.
So looking for a value cannot say whether a hidden one has it.

### In the editor

The pipeline part asks again by itself while its tab is in sight: a run that goes on every 5 s, the
list of runs every 15 s while something runs and every 30 s while nothing does, the log of a job
that still runs every 4 s and only for the lines that are new. The program asks the server with the
tag of the answer it has, so a look that brings nothing new costs next to nothing. After a failure
the wait doubles, up to five minutes, and a server that asks for a pause gets it; a press on **Look
again now** asks at once. With the tab covered or the window hidden, nothing is asked. When the
server was asked last stands beside the run.

A run that appears takes nobody away from what they read. It is told above the stages with its
branch, who started it, how and when, and **Show It** goes there. Only somebody who looks at the
newest run with no job open, no change shown and no plan in sight is moved on by itself.

Jobs are rows in the column of their stage: a sign and a word for the state, how long it took or
since when it runs, and in a line below what is in its way or why it failed. Jobs that one entry of
the file became, with `parallel` or a matrix, are one group that opens. Of more than eight jobs in a
stage those that need no look fold away, and jobs of the file that are not in this run stand behind
a line of their own. A job that waits for a press has the button **Start…**, one that failed or was
canceled **Run Again…**, and above the stages stands how many wait. Where the user may not start
them, the reason stands there and the buttons do not.

The stages come first in the tab. The run stands above them in two lines: which run and how it
stands, then its commit, who started it and when, and what can be done with it. What the file has to
say stands under the stages as one line that opens, such as **2 included files could not be read**;
it is open without a press only where something will fail or is worth a look.

A press on a job opens it beside the stages, and the room is then its log's: the run becomes one
line, the stages a narrow list of jobs to choose from, and the log takes the height that is left and
is the one thing that scrolls. What starting a job would do is shown right under its name, with the
button that does it. What is said by the word for a state is not said again in a sentence, and the
sentence every failed script gets makes way for the cause once the log has found it. In a tab too
narrow for two columns the open job stands above the stages instead.

In a log, the likely cause of a failure and the lines that say it come first. Below, the steps of
the runner fold and say how long each took; errors, warnings and commands are told apart by a line
at the edge and by a word for a screen reader, never by colour alone. The colours of the job are
those of the terminal of the theme, and the number of a line stands back behind what the line says.
**Find** looks through the whole log in the program. A log that is still written stays at its end
until somebody scrolls up.

## Versions of a part

A repository can publish several things with versions of their own. Tags such as `sdk/1.2.0`,
`sdk-v1.2.0` or `@group/sdk@1.2.0` are the versions of the part `sdk`. A ref with such a tag is
compared with that part, and so are packages and components of that name; the others with the plain
versions of the repository.

## The map

`repo/map` says what a repository takes from where, with `scope` `repository` or `folder`. An entry
(`nodes`) is a repository, a component, a pipeline file, a package, an image, a registry, a Terraform
stack or module, or something on the internet. A connection (`edges`) says who takes what, with the
version as written, the `places` it is written at, and how sure that is. Where the version can be
compared with the tags on this machine, the connection has a `state` (`current`, `outdated`,
`moving`, `missing`) and the `newest` version.

There is no entry for an artifact. An image a pipeline builds is an entry like every other image,
connected to the registry it is put into, and to its repository by `publishes`. What a job hands on
that is no image is said with the job.

**What the jobs have to do with it** is in `works`, for one repository only. The pipeline is put
together as GitLab would, so a job a component brings counts like one written in the repository.
Every job has what it is for (`does`), whether somebody has to start it, the jobs it needs, the
files it hands on, the `environment` it delivers to or the one it only `plans` for, and its `links`
to entries of the map:

| `how` | The job | Read from | How sure |
| --- | --- | --- | --- |
| `from` | is written, or extends a job written, in a component or another repository | the include that brought it | `read` |
| `image`, `service` | runs in the image, or beside it | `image` and `services`, also inherited | `read` |
| `builds`, `pushes` | builds the image and puts it into a registry | the commands of its script: `docker`, `podman`, `nerdctl` and `buildah` with `build` and `push`, and kaniko | `read` where the address is written out, `guessed` where it stands for the registry of the repository |
| `base` | builds an image that starts from this one | `FROM` in the Dockerfile the build names, or in the only one there is | `guessed` |
| `installs` | fetches the packages of that kind the repository names | a command of its script that installs: `npm`, `pnpm`, `yarn`, `bun`, `pip`, `uv`, `poetry`, `pdm`, `pipenv` | `guessed` |
| `deploys` | delivers to what the stack looks after | its environment and the environments of the stack | `guessed` |
| `plans` | shows what would change in what the stack looks after, and changes nothing | the same, for a job that only plans | `guessed` |
| `starts` | starts a pipeline in the repository | `trigger` | `read` |

A job that names an environment delivers to it, with one exception: a job whose commands only show
what would change has `plans` in place of `environment`, and is no delivery. That is so when at
least one command is `terraform`, `tofu` or `terragrunt` with `plan`, `helm` with `diff` or
`template`, `kubectl` with `diff`, `pulumi` with `preview`, or one of the commands below with
`--dry-run` (`ansible-playbook` with `--check`, `--syntax-check` or an option that begins with
`--list-`), and none of them changes something: `apply`,
`destroy` or `import` of Terraform, `helm upgrade`, `install`, `uninstall` or `rollback`, `kubectl
apply`, `create`, `delete`, `replace`, `patch`, `set`, `rollout` or `scale`, `pulumi up`, `destroy`,
`refresh` or `import`, `ansible-playbook`. A script that names none of these, as one that calls a
script of its own, counts as a delivery: nothing is concluded from the name of a job.

A script is only read, never run, and a variable in it is filled in only where a file says its
value. A link is `blocked` where the rules of the environment say that jobs cannot reach what it
points to. `incomplete` says that an include could not be read, `cut` that there are more jobs than
are told.

### In the editor

The map can be looked at in several ways, and what is picked stays picked across them:

- **Works**, for one repository, and what the map opens with. At the top: what other repositories
  make and this one takes, a component with a peg that goes into exactly the jobs it brings. Below
  that: the pipeline, stage by stage, and right of it the environments and stacks it runs in and
  what it makes for others. At the bottom: one warehouse for every registry, with the images taken
  from it on the left and the ones built here on the right, and in a lot of its own, behind a red
  line, what jobs cannot reach. Every zone carries its name itself, so the picture has the whole
  width.
- **Lines**, for a whole folder: one line for every component, package, image, pipeline file and
  module that repositories of the folder take, from where it is made through every repository
  that uses it, with the version at every stop. A stop is marked where the version is outdated or
  moves. What only one repository uses is folded at first.
- **Graph** and **List**: every entry and every connection, as before.
- **World**, for one repository: the works once more, as a harbour in three dimensions. It is the
  last of the ways, chosen each time and never what the map opens with; see
  [The world](#the-world).

Picking a part leaves only its way lit and says in one sentence what it is. The questions above the
picture, such as **How is our image made?**, are offered only when the answer has something to
show. Nothing is drawn that `repo/map` did not say, and what is `guessed` there is dashed and called
a guess.

At rest only the main way of the works is strong: the image a build starts from, the build, the
push into the registry and the delivery to an environment, and in red what is blocked. Every other
way is pale until its end is pointed at or picked. A job that only plans has no way to where it
runs: picked, it and the stack it plans for are lit together, and the sentence says that it
delivers nothing.

The works are fitted into the room they have when the map opens, in this order. First the picture
is laid out denser: stages with many jobs, warehouses with many images and long rows of building
blocks fold, and what a job hands on is left out of its box. A fold opens on a click. Then it is
shown smaller, down to three quarters, and its words are never drawn below 11 pixels. If it still
does not fit, it is scrolled inside its own frame, which ends where the window does, so the page
around it does not scroll as well. In a window wide enough to show what is told about a part beside
the picture, the picture gets that width where it needs it, and what is told stands below. The
buttons in the corner of the picture, the keys `+`, `-` and `0`, and the wheel with Ctrl make it
larger and smaller and fit it again. A size chosen by hand stays when the window changes. The lines
of a folder are not fitted: they have their size and are scrolled.

### The world

**World** shows the works of a repository as a harbour: the pipeline is a row of halls on a quay,
one for every job, stage by stage. Behind it lie the islands of the repositories whose building
blocks it takes, in front of it one yard for every registry with a container for every image, and
right of it an island for every environment and stack. What jobs cannot reach lies behind a line
of buoys. A delivery to an environment is sailed by a ship when it is picked.

It is the same data and the same rules as the works, and nothing else: every box of the works is
one thing of the world, every way of the works is one way, and what is folded in the works is
folded here. A job that only plans delivers nothing, so no ship sails for it. Picking, the
questions, the search, the choice of an environment and the sentence above the picture work as in
the works, and stay as they are when the view is changed.

Every thing carries a sign with its name. Signs are part of the page, in the colours of the theme:
they can be read, pointed at and pressed, and a screen reader hears of each thing what it hears in
the works. No sign covers another. Where a sign has no room above its thing, it stands higher with
a line down to it; where there is no room at all, a small pin marks the thing until the camera is
nearer. Nothing that is pressed lies over the picture: the buttons to turn, to zoom and to show
everything stand below it.

- Dragging turns and tilts the world, dragging with Shift moves it, the wheel comes nearer to
  where the pointer is and goes back out to the whole. The arrow keys go from thing to thing, `N`
  and `Shift+N` go through all of them, `Enter` goes inside, `Escape` lets go. `Shift` with an
  arrow key turns and tilts, `+`, `-` and `0` zoom and show everything. What is folded away is a
  button of its own, which `Tab` leads to from the picture.
- The camera has limits: it turns a little more than a quarter either way, never looks along the
  water, comes no nearer than a few halls and goes no farther than the whole. Past a limit the
  picture follows the hand a little and comes back.
- It is day in a light theme and night in a dark one, with lit windows and lamps.
- With `prefers-reduced-motion` nothing travels: the camera is where it is going at once, and a
  ship lies at its island.
- A picture is drawn when something moved or changed, and at no other time. In a tab that is not
  looked at nothing is drawn, and when the view or the part is left, the canvas, its memory and
  the graphics context are given back. If the graphics system takes the picture away, the world
  says so and draws again when it may.
- In a theme of high contrast, and in a window that cannot draw in three dimensions, a few words
  stand in place of the world, with a button to the works.

The world is drawn with [three.js](https://threejs.org) (MIT). The library travels with the
extension as a script of its own, `dist/world.js`, which the page fetches from the extension's
folder the first time the world is chosen. Nothing is loaded from the network, and the content
security policy of the page is the one it has without the world.

## Terraform

Codevello reads the Terraform of a repository, and what a pipeline planned with it. It never runs
Terraform, never applies, and does not compare anything with the live cloud. `tofu` counts as
Terraform everywhere here.

### What is read from the files

`repo/terraform` answers with every folder that has `.tf` or `.tf.json` files, as one of three:

| `role` | What it is | How it is told |
|---|---|---|
| `stack` | A folder Terraform is run in | `read`: it has a backend or a lock file. `guessed`: nothing in the repository calls it, and it sets up a provider or has no inputs |
| `module` | A folder others call | `read`: another folder calls it. `guessed`: it is below `modules/`, or has inputs and no provider of its own |
| `example` | Shows how a module is used | It is below `examples/` |

A file that is being written does not break anything: what can be read is there, and `incomplete`
says that there may be more. Files of Terragrunt are named in `unread` and not understood.

**Resources** come in groups, so that several hundred stay calm. A group is the resource group of
Azure, the project of Google Cloud or the namespace of Kubernetes, where the files name it. If a
resource names none itself but hangs on one that does, such as a database on its server, it goes
there too, `guessed`. All others are grouped by what they are for: `Databases`, `Network`. The name
of a group can be that of a variable, because its value is not in the files.

**Environments** are told apart by a folder of their own, a file of variables (`prod.tfvars`), a
file for the backend (`prod.tfbackend`) or a workspace. `read` means that a pipeline file or a
`.tf` file names it: `-var-file=prod.tfvars`, `TF_WORKSPACE: prod`. If only a name sounds like an
environment it is `guessed`.

**Remote state** becomes an edge `state` on the map, from the stack that reads to the one that
writes, also across repositories. It is `read` if backend and name of the state agree word for
word, and `guessed` if a variable is part of it or something that would tell is not written. If the
address is that of a state on GitLab, the project in it leads to the repository, `guessed` as well.

The map of a repository has all its stacks and modules. The map of a folder leaves out modules that a
repository only calls itself: what they take from elsewhere hangs on the stack, and its `resources`
count theirs too.

**What is never part of an answer**: values of `.tfvars` files, settings of a backend other than
the name of the state, and the default of a variable that is sensitive or whose name says that it
holds a credential. Of `.tfvars` files only the name is read, and state files not at all.

### Versions

`repo/versions` has two more kinds. For both, `repo.changeVersion` changes one place, like any other.

- A **module** from Git (`?ref=`) is compared with the local copy of its repository, like an
  include. One from the registry of a GitLab server is looked for in the repositories below its
  namespace: the project is called like the module, or `terraform-<system>-<module>`. Without a
  `version` it takes the newest at every `init`, because the lock file does not cover modules.
- A **provider** of a stack is held by the lock file, and `locked` says at what. Without a lock file it
  is `moving`. It is `missing` if the lock file has none, or one that `written` does not
  admit: then `init` stops. No registry is asked, so `newest` is the newest that a repository on
  this machine locks or names. A module that others call names a range on purpose, so its
  providers are never `moving`.

In `~> 3.90` a new version is written as exactly as the old one: `4.12.0` becomes `~> 4.12`.

### What a plan changes

`gitlab/plan` takes one of `pipeline`, `mergeRequest` (its newest pipeline) or `job`, and looks
at jobs that kept a Terraform report or whose name or stage sounds like a plan, also in
pipelines that were started from there. It needs what the sign-in calls "Read job logs". For each job
the best source counts:

| `source` | Where from | What is there |
|---|---|---|
| `json` | An artifact with the output of `terraform show -json` | Everything |
| `log` | The text of `terraform plan` in the job log | The same, as far as the log goes |
| `counts` | The report for `artifacts:reports:terraform` | Numbers only. What is replaced counts as created and deleted |

Servers from 18.8 on list the files of a job, and every JSON file whose name sounds like a plan is
tried. On older ones it has to be `plan.json`, `tfplan.json` or `plan-full.json` at the top. The output
of `terraform plan -json`, one JSON object a line, is not understood.

A report can only be downloaded if the job lists the file under `artifacts:paths` as well. `notes`
says so, and names everything else that could not be read. `commit` is what the pipeline ran for: what was
pushed later is not in its plans, and `notes` says if a merge request has moved on.

`complete` is `false` if there may be more changes than are listed: numbers only, a log that was cut, a
plan that failed, was made with `-target` or had to put something off. An empty plan is harmless
only if it is complete. A state file and the plan of another program are no plan.

A change has the names of the attributes that change and which of them force a replacement.
**No value is ever part of the answer**, sensitive or not. A plan file holds
secrets in clear text, so it is read in memory and not kept.

### In the editor

The map has a box for every stack, with the environments it is for and how many resources its files
name: under **Where it runs** in the works, and in the graph. One step further in, a stack shows its groups with a square for every resource, and a group
shows every resource by name, with what it hangs on. Nothing is drawn that `repo/terraform` did not
say, and what is `guessed` there is dashed and called a guess here.

For a stack of another repository the editor asks `repo/terraform` with that repository as `cwd`. It
does so only for a folder that an answer of `repo/map` named as a repository: the page cannot make
the program look anywhere else. The same holds for `targets` and `with` of a change.

A plan does not say which folder it was made in. To lay it over the map, the editor compares the
addresses of its changes with those in the files, through the modules a stack calls, and takes the
stack with the most in common. That match is shown as read. Where no address fits, as with numbers
only, the name of the job may fit the name of one stack: that is shown as a guess. Changes of
resources that are not in the files are listed as "only in the plan" and never dropped. If the plan is
of another commit than the one checked out, the page says so above everything else.

Deleting or replacing something that holds data has a `danger`, with a sentence about what is lost:
databases, storage, disks, key vaults, registries, and a resource group with what is in it. The
one list of these types is in `crates/codevello-terraform/src/types.rs`. A type that is not in it
is not marked, so no `danger` does not mean that nothing can be lost.

## A `pyproject.toml` as it reads

`repo/pyproject` tells what a `pyproject.toml` says, for a view beside its text. It takes `cwd`,
the absolute `path` of the file, and optionally `text` and `roots`. With `text` the program reads
what the editor holds, saved or not, so the view follows the file while it is typed. Without it the
file on disk is read. Only a file of that name below `cwd` is taken, never one a link leads to, and
nothing larger than 1 MiB. Nothing is written, and no registry is asked.

The answer has the line of every entry, so that an editor can lead from each to its place:

- `about`: name, version, description and the Python it needs, each as written and, where that is not
  plain, in words (`says`). A version that is set when the package is built says who sets it, as far
  as the file tells.
- `groups`: the dependencies, by where they belong: `main` is always installed, `optional` is an
  extra, `group` is for those who work on the project (PEP 735, uv, Poetry, PDM), `environment` is
  one of Hatch. Every dependency has `written`, the same in words (`means`) and how firmly it is
  `held`: `fixed`, `bounded`, `open`, `any`, `elsewhere` or `unknown`. A condition is told in `only`,
  another origin in `from`, the version of the lock file in `locked`.
- `sources`: indexes, where the package is published to, and packages that come from a repository, a
  folder or a file. **What signs in is never part of an answer**: user and password of an address and
  a token in its query are left out in the program, and `hidden` says that there was something.
- `commands`: programs the project installs, what it offers to other programs, and the named tasks of
  PDM, Hatch, Poe and taskipy.
- `tools`: every table under `tool`, with all its settings and their lines. For a tool the program
  knows, `says` is one sentence about what is set, and `untold` counts the settings that sentence
  does not cover. A tool it does not know has `known: false` and no sentence: nothing is made up.
- `build`: the build backend and what it needs.
- `pipeline`: what the jobs of the GitLab pipeline use of the file: which one installs from it and
  with which groups, runs a tool the file sets up, starts one of its commands, builds or publishes the
  package. This is read from the lines of the scripts and has the `certainty` `read`. Where only the
  name of a job or a target of `make` says so, or where the file is in a folder the job is not seen
  to work in, it is `guessed`. Absent without a pipeline file.
- `rest`: everything else in the file, by name, so that nothing in it goes unseen.

A dependency whose package a repository on this machine publishes, or that names a repository, has
the `state` that [`repo/versions`](#versions-of-a-part) gives it: `outdated`, `missing`, `moving` or
`current`, with `newest`. If the file on disk has the same entry, `use` is the id that
`repo.changeVersion` takes.

A text that cannot be read answers with `broken`: the reason, `line` and `column`, and nothing else.
An editor keeps what it showed last.

In VS Code the button in the title bar of a `pyproject.toml` opens the view beside the text
(`Ctrl+K V`, as for Markdown). Every entry leads to its line, the entry the cursor is in is marked,
and a guess is dashed and called a guess.

## Calling off a request

`$/cancel_request` with the `requestId` ends every request under `repo/`, `git/` and `gitlab/`
and `actions/preview` at once, with the code -32800 and the reason `cancelled`. None of them changes
anything. `actions/run`, `gitlab/signIn` and `gitlab/signOut` are finished once they were begun,
because half of a change is worse than either end.

Replacing a version holds a lock for as long as it takes. In another window it is refused meanwhile
with the reason `busy`. Its preview has an `alternative`: publishing the next version instead.

Besides the reasons above, an error can name `no_git`, `no_repository`, `untrusted`, `too_slow`,
`blocked` or `failed`. Its message is for the user.
