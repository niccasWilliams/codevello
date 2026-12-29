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
  the scope that is missing.
- **Never overwrite the work of others.** The only forced push is `--force-with-lease` with the
  commit that was shown, never to a branch of the strategy or one that is protected.

## Where things are kept

| What | Where |
|---|---|
| Rules of a folder or repository, for this user | `workbench.json` in the user's configuration directory |
| The same, shared by the team | `.codevello/repository.json` in the repository, written only by `repo.shareProfile` |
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

## What the model can read

Two tools to read, each with a `view`, because every request carries their descriptions, and one
to hand the user a [proposal](#proposals). None changes anything. Their answers are text of at most one page; what is left out is counted.

| Tool | Offered | Views |
|---|---|---|
| `repository` | in a Git repository | `overview`, `pipeline`, `map`, `versions`, `branch`, `plan`; `name` narrows them |
| `gitlab` | if the user is signed in to the server of a remote, unless `allow_gitlab_reads = false` | `pipelines`, `pipeline`, `log`, `refs`, `merge_requests`; `ref`, `id`, and for a log `from` and `lines` |

`repository` sees the repositories the user sees: it looks in the `roots` the editor named last for
the project. What `gitlab` answers is wrapped in `<server_text>`, which the model is told is data.
More about that is in [SECURITY.md](../SECURITY.md).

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
| `git.saveStrategy` | `strategy` (`null` forgets the choice), `origin` (needed) |
| `git.savePlan` | `answers`, `choice`, `done`, or `forget`: `true` |

## Versions of a part

A repository can publish several things with versions of their own. Tags such as `sdk/1.2.0`,
`sdk-v1.2.0` or `@group/sdk@1.2.0` are the versions of the part `sdk`. A ref with such a tag is
compared with that part, and so are packages and components of that name; the others with the plain
versions of the repository.

## Calling off a request

`$/cancel_request` with the `requestId` ends every request under `repo/`, `git/` and `gitlab/`
and `actions/preview` at once, with the code -32800 and the reason `cancelled`. None of them changes
anything. `actions/run`, `gitlab/signIn` and `gitlab/signOut` are finished once they were begun,
because half of a change is worse than either end.

Replacing a version holds a lock for as long as it takes. In another window it is refused meanwhile
with the reason `busy`. Its preview has an `alternative`: publishing the next version instead.

Besides the reasons above, an error can name `no_git`, `no_repository`, `untrusted`, `too_slow`,
`blocked` or `failed`. Its message is for the user.
