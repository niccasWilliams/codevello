# Help with GitLab pipelines

`codevello gitlab lsp` helps to write `.gitlab-ci.yml` and the files it includes: it suggests what
can be written, explains what is there, leads to where it is defined and says what is certain to
fail. It reads files on this machine, and from your GitLab server what is missing here. No model is
asked, no program of a repository is started, and nothing is written, neither here nor there.
Only what you choose or click is put into the open file, as if you had typed it.

The VS Code extension starts it with the first pipeline file. Any other editor can start it as a
language server over standard input and output.

- [What it does](#what-it-does)
- [Settings](#settings)
- [Where included files come from](#where-included-files-come-from)
- [What is read from the GitLab server](#what-is-read-from-the-gitlab-server)
- [What it cannot know](#what-it-cannot-know)
- [Beside other extensions](#beside-other-extensions)
- [Limits](#limits)
- [Next: facts about a module](#next-facts-about-a-module)

## What it does

| Place | Suggestions |
|---|---|
| `extends:` | Jobs and templates of all included files, with the comment above them, their repository, file and line. Jobs built on this one are left out. |
| `needs:`, `dependencies:` | Jobs that run in this pipeline |
| `stage:` | The stages of the pipeline |
| `include:` | Files of this repository; projects, files and refs of local repositories and of the GitLab server; components with their newest version, and behind `@` all versions, the newest first |
| `inputs:` | The inputs the included file declares, required ones first; behind the colon their options, `true` and `false`, or the default |
| `$`, `${` and `variables:` | Variables of the job, its templates, the pipeline and all included files; those entered in the settings or set in GitLab; all that GitLab sets itself. See [Variables](#variables). |
| `!reference [` | Jobs and their keys |
| `image:`, `services:` | Images that pipelines of local repositories use, the most used first |
| `environment:` | Environments of the pipeline and of the project in GitLab |
| Any key | The keywords that fit there, with an explanation |

In VS Code the list opens by itself where nothing is written yet and it is known what belongs there:
on a new line in a job, under `rules:`, `needs:` or `inputs:`, and with a click behind a key without
a value. It stays closed in scripts and comments, between jobs, while you move with the arrow keys,
and where you closed it. Its first entry is a new line, so that Enter goes on as if there were no
list; an arrow key, a letter or a click chooses. A list you ask for with Ctrl+Space has no such
entry. `codevello.gitlab.openLists` turns this off. An item of a list gets its dash.

A component that needs inputs brings them along as fields: Tab goes to the next one, and where only
some values are allowed they are a list. If inputs are missing in an include that is there already,
a line above it names them, and a click adds the fields. The light bulb offers other values for a
version, a stage, an input or whatever else has a list, and for a mistake what was probably meant.

Pointing at an `include` or a component says what it is, in which version it was read and which
inputs it takes; pointing at an input or its value gives its description, type, default and whether
it is required.

Pointing at a job shows it as GitLab puts it together, and beside every value the file and line it
comes from. Pointing at a variable lists all places that set it, the one that counts first. "Go to
Definition" works for all of these, across repositories.

### Variables

GitLab sets variables at three times, and a variable is empty before its time:

| Known | Examples | Where it can be used |
|---|---|---|
| Before the pipeline | `CI_SERVER_FQDN`, `CI_PROJECT_PATH`, `CI_COMMIT_BRANCH` | Everywhere, also in `include` |
| With the pipeline | `CI_JOB_NAME`, `CI_JOB_STAGE` | In jobs and their `rules`, not in `include` |
| In the job | `CI_JOB_TOKEN`, `CI_PIPELINE_ID` | In scripts and what the runner reads |

The list behind `$` begins with your own variables, then those that are mostly used at that place,
such as `CI_PIPELINE_SOURCE` in `rules` and `CI_SERVER_FQDN` in a component, then the others by
topic. Those that have no value there come last and say so. Pointing at a variable tells what it is
for, who sets it, an example, when it exists, and its value here if it follows from the repository.

Hints come in three strengths. An error is certain to fail. A warning is too, as far as the local
copy of another repository is right. A note says what could not be looked at. Each has a name that
turns it off in `codevello.gitlab.disabledChecks`:

| Name | Says |
|---|---|
| `unknown-job`, `unknown-needs`, `unknown-stage`, `unknown-reference` | Something is named that is nowhere in the pipeline |
| `extends-circle`, `needs-later-stage` | An order that cannot work |
| `job-without-script` | A job that does nothing |
| `input-missing`, `input-unknown`, `input-value` | Inputs that do not fit what the file declares |
| `include-not-found` | An included file that is not there, leads out of its repository or includes itself |
| `include-not-read` | A note: this file, or the version asked for, is not on this machine, and why the GitLab server did not help |
| `image-not-reachable` | An image outside `codevello.gitlab.registries`; only if that is filled in |
| `variable-not-yet` | A variable GitLab sets later than the place that uses it is read |
| `duplicate-key`, `keyword-spelling` | A key that has no effect, or is one letter off |

What is missing is only called wrong in the file a pipeline starts with, and only if every include
was read in the version GitLab would use. A module may rely on what others bring, so the first three
rows never appear there, except `extends-circle`.

## Settings

In VS Code these are settings of the editor under `codevello.gitlab.`. Another editor passes them
without that prefix as `initializationOptions.settings` and in `workspace/didChangeConfiguration`.

| Setting | Meaning |
|---|---|
| `enabled` | Off, nothing is started. VS Code only. |
| `openLists` | Open the list by itself at an empty place, on by default. VS Code only. |
| `askServer` | Read from the GitLab server what this machine lacks, on by default. See [below](#what-is-read-from-the-gitlab-server). |
| `roots` | Folders to look for repositories in, besides the workspace. One that holds them all is enough. |
| `projects` | The folder of a project whose Git address does not name it: `{"group/project": "/path"}` |
| `variables` | Variables that exist only in the settings of GitLab, with a description or `{"description", "value"}`. A value is needed only where it decides which file is included. No secrets. |
| `registries` | The registries runners can take images from. Empty: no hint about images. |
| `disabledChecks` | Hints not to show |
| `keywords`, `predefinedVariables` | `auto`, `on` or `off` in VS Code; `true` or `false` elsewhere. For `predefinedVariables`, `auto` is the same as `on`. |

`roots` and `projects` count only in the settings of the user or machine, never in those of a
workspace: a repository must not decide which folders are read.

## Where included files come from

**Repositories** are found by looking for `.git` in the workspace and in `roots`. The project of
each is read from the addresses in `.git/config`, over https or ssh, with any number of groups;
worktrees count as their repository. Where two servers have a project of the same path, the server
of the including repository decides. A name from your SSH configuration counts as the host it stands
for, and a port matters only if both addresses have one. `url.<base>.insteadOf` in the configuration
of the repository or your own counts as it does for Git, except in files included on a condition.

A GitLab below a path, `https://example.com/gitlab`, is known as such once you are signed in to it.
Before that a project whose address has one more folder in front, the same as your repository, is
used with a note: it could be a group.

A project that is not found this way is looked for beside the repository, in folders called like it
or its groups. If the only copy is a folder of its name without an address, that one is used, and a
note says it is not certain. After that comes the GitLab server. If all of it fails, the note says
what the variables in the address stand for here, what was searched for and what helps.

**The version** follows `ref`. Without one, GitLab takes the default branch, and so does this:

1. If the folder has that branch checked out, the files in it are used, unsaved changes included.
   This is what somebody working on a module and its user at once expects.
2. Otherwise the file is read from the local Git at the branch as last fetched, the tag or the
   commit. A tag comes before a branch of the same name. The working copy stays as it is. Only
   `git cat-file` and `git ls-tree` run for this, which know no hooks, filters or text converters;
   fetching what a partial clone lacks is switched off.
3. If Git does not have it, that version is read from the GitLab server.
4. Until the server has answered, or if it does not, the files in the folder are used, a note says
   why, and nothing is called wrong because of them.

"As last fetched" can be older than the server. `git fetch` is left to you.

**Merging** follows GitLab: includes in order and nested ones first, the including file last, maps
merged deeply, lists replaced, then `extends` over at most eleven levels, then `!reference`.
Inputs are filled in before that, each include with its own.

## What is read from the GitLab server

A project that is not checked out here, a tag, commit or branch that was never fetched, and what
`1`, `1.2` or `~latest` stands for. These versions mean the newest release that fits, or the newest
tag where a project has no releases. Your own repository in Git stays as it is: no `git fetch` runs.

- **Which server.** The one the repository of the pipeline is on, and only if you are signed in
  there, in the workbench of VS Code or with **Codevello: Sign In to GitLab**. The token goes to no
  other address. A component that names another server is not looked up: GitLab includes components
  of its own server only.
- **What is sent.** Requests that read: the project, the version, and the files that are included.
  The scope `read_api` is enough.
- **What is listed.** For suggestions: the versions of a project, the projects you are a member of,
  the environments of your project, and the names of the variables set for it and its groups, with
  their description and scope. The value of a variable is not part of the request, so GitLab does
  not send it. GitLab shows these names to maintainers only; for anybody else they are missing.
- **When.** After a pause in typing, so that half a version number is not asked for, and beside
  everything else: suggestions never wait for the network. When the answer is there, hints are
  renewed and a list of suggestions at the same place opens again with what is now known.
- **How long it counts.** Files of a commit for as long as the program runs, in memory only. A
  version is looked up again after five minutes, a refusal after one, and at once after a sign-in.

Without a sign-in, a network or the right to see the project, a note says which of these it is and
what to do about it. Another editor can use a sign-in made in VS Code; it is told that there is more
to suggest by the notification `codevello/suggestAgain`, with `uri` and `position`.

An editor that says `"commands": true` in its `initializationOptions` also gets fields to fill in as
snippets, lines above includes and actions. They name two commands it has to provide:
`codevello.gitlab.fill` with an address, a position and a snippet to insert, and
`codevello.gitlab.choose` with an address and a position, for which the request `codevello/choices`
returns what to choose from. `codevello/lensesChanged` says that the lines are out of date, and the
request `codevello/opens` whether a list should open by itself at a position.

## What it cannot know

- `include:remote` and `include:template`: neither is downloaded, and GitLab's own templates are
  not part of this program.
- Variables from the settings of the instance, those of a project or group if you may not see them,
  unless you enter them, and those a job hands on in a `dotenv` report.
- Which `rules` will match. An include with `rules` counts as included. A job counts as there even
  if its rules keep it out.
- Expressions and functions in `$[[ ]]` beyond inputs, and conditions among the options of inputs.
  Names and values that contain them are left alone.
- Whether an image exists in a registry, or a runner has a tag.
- Whether the installed GitLab knows a keyword. The list follows the current documentation, and an
  unknown keyword is reported only if it is one letter off a known one.

The last word has the pipeline editor or the CI Lint of your GitLab.

Values that look like a credential, by their name or their form, are shown as hidden.

## Beside other extensions

The **YAML extension of Red Hat** also suggests and explains keywords in files called
`*.gitlab-ci.yml`, from a schema it fetches from the internet. With `auto`, keywords are left to it
there as soon as it has explained one, and only there: it does not know a module called
`python.yml`, and without the schema it knows no keyword at all. It marks `!reference` as an unknown
tag until its own setting says `"yaml.customTags": ["!reference sequence"]`.

The **GitLab extension** also suggests variables GitLab sets in `*.gitlab-ci.yml`, as a fixed list
without your own ones and without regard to the place. The names it knows appear twice there; those
from here come first. `"codevello.gitlab.predefinedVariables": "off"` leaves them to it.

Colours for shell in `script`, `before_script` and `after_script` come from the package itself and
apply to every YAML file with these keys. VS Code has no switch for that.

In YAML files the package turns `editor.quickSuggestions` on for strings, because VS Code takes a
half-written key for one. Your own setting for `[yaml]` comes first.

## Limits

Repositories are not trusted. A file counts up to 1 MB, 64 levels and 200,000 values, with aliases
counted each time they are used. A pipeline has at most 400 includes; GitLab stops at 150 by
default. The search for repositories goes six levels deep and stops at 30,000 folders. Links and
`../` that lead out of a repository are not followed. If a search ends at a limit, nothing is
called missing because of it.

## Next: facts about a module

*A design, of which only the images exist so far.*

A repository with shared jobs or an SDK should say by itself what it offers: to the editor, to a
person, and later to the agent. The wish is one file per repository that is always right. A file
kept by hand is not, so the rule is: **the code is the source, and the file is printed from it.**

**What there is already.** `spec:inputs` with types, options and descriptions is GitLab's own
description of a module, and the CI/CD catalog is built on it. JSON Schema describes the settings of
an SDK, and many libraries print it from their types. `pyproject.toml` names a package, its version
and its commands. Images have the reference form of OCI. CycloneDX and SPDX list what a program
is made of, which is another question, and a service catalogue such as Backstage describes owners.
None of them says "these templates exist, this is what they do, and these variables steer them".
So nothing of the above is repeated in a form of its own: the module file contains it as it is, or
points to it, and adds only what is missing.

**What it holds.** Each entry names the file and line it was read from.

```json
{
  "$schema": "https://…/gitlab-module.schema.json",
  "project": "platform/ci-modules",
  "files": [{
    "path": "python.yml",
    "about": "Jobs for Python projects.",
    "inputs": [],
    "templates": [{ "name": ".python", "about": "Installs the packages a project names.",
                    "line": 8, "image": "registry.example.com/python:3.12" }],
    "variables": [{ "name": "PIP_CACHE_DIR", "line": 3 }]
  }],
  "packages": [{ "from": "pyproject.toml", "name": "example-sdk", "python": ">=3.11",
                 "schemas": ["schema/settings.json"] }],
  "images": ["registry.example.com/python:3.12"]
}
```

**How it is made.** `codevello gitlab module` prints it, `--write` saves it, `--check` compares and
fails with the difference. The order is fixed, and it holds no time, no commit and no path of the
machine, or it would be out of date with every commit. The check needs the program and the checkout
only, so it runs on a runner without internet once the program lies in an image of your registry.

**Good code pays off, other code is not wrong.** What is missing is simply absent. A comment above a
template becomes its description, a `description` that of an input. There is no score.

**Code of the repository never runs.** A schema a package prints itself is written by a step of its
own pipeline, which is trusted there, and picked up as a file.

**A model may propose, not assert.** Descriptions it suggests go into the code as a comment, by way
of a change you approve. The file then reads them there like any other, and holds no text whose
origin is unclear.

**Is the file needed at all?** For the editor no: with the repository at hand it reads the same
facts directly, and they cannot be out of date. The file is for those who do not have the
repository, for review, where a change of what a module offers becomes visible, and for other
tools. So the facts come first, inside this program, and the file is a way to print them.

**Images.** What local pipelines use is suggested at `image:` already, and `registries` marks what
lies elsewhere. Two things keep that from being stricter. `python:3.12` may work without internet,
if the runner has a mirror for Docker Hub, which no file says. And an address from a variable is
known only on the runner. The one is settled by adding `docker.io` to the list, the other is left
alone. What a registry really holds would have to be asked over the network, which stays a step of
its own that somebody starts.

**A picture and a tool for the agent** need the same: the pipeline put together, with jobs, stages,
`needs` and the origin of every value. That is `Workspace::view` in `crates/codevello-gitlab`, which
knows nothing of the protocol. A tool for the agent only reads, and passes the policy engine like
any other.
