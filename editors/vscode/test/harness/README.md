# The pages outside the editor

For working on the look of the workbench and of the chat without starting an editor. `node
scripts/bundle.mjs --tests` writes `out/harness/`; open `out/harness/workbench.html`,
`out/harness/strip.html`, `out/harness/chat.html` or `out/harness/pyproject.html` in a browser. The page is the one the extension
ships. In place of the program stands `test/standin/workbench.ts`, which answers from an invented
repository; the chat plays a scene of `test/harness/chatScenes.ts`, and the page beside a
`pyproject.toml` shows answers the program gave once, kept in `test/standin/pyproject.ts`. That
file is written by `node scripts/pyproject-standin.mjs <path of the program>`, and the test of the
view in the editor holds it against what the program says for the same project.

What the stand-in is like is said in the address:

| Address | Shows |
|---|---|
| `workbench.html?part=pipeline` | a part: `map`, `pipeline`, `branches`, `versions`, `template`, `environment` |
| `workbench.html?theme=light` | the colours of a light theme; `hc` is high contrast |
| `workbench.html?open=["/work/shop/basket-service"]` | folders the window has open beside the checkout service: a task for one of them gets a chat |
| `workbench.html?mayAnswer=1&mayOpen=2` | how many chats may answer at once, and how many can be opened; `chats=one` is a program with one chat; `harness.closeChat('c1')` in the console closes a chat that a task got |
| `workbench.html?standin={"signedIn":false}` | signed out of GitLab |
| `workbench.html?standin={"huge":300}` | a folder with 300 repositories |
| `workbench.html?standin={"resources":2000}` | about 2000 Terraform resources in `shop/infrastructure`, beside the usual 45 of the checkout service |
| `workbench.html?standin={"noTerraform":true}` | no Terraform anywhere, and no job that plans with it |
| `workbench.html?part=pipeline&standin={"newRun":true}` | somebody else has started a pipeline; `harness.standin.set({ newRun: true })` in the console starts it while the page is open |
| `workbench.html?part=pipeline&standin={"holds":true}` | the running pipeline stays as it is; `looks` says how far it has come, from 2 on it has failed |
| `workbench.html?part=pipeline&standin={"parallel":3}` | the job `unit` runs three times side by side |
| `workbench.html?part=pipeline&standin={"role":"reporter"}` | a role that may not start, retry or cancel jobs |
| `workbench.html?standin={"jobs":60}` | a pipeline with 60 jobs in 9 stages, more registries, images, packages and components |
| `workbench.html?standin={"small":true}` | a small repository: four jobs in four stages, one image that is built, no Terraform, nothing out of reach |
| `workbench.html?standin={"template":"none"}` | nobody named a template; also `own` (the repository is the template) and `missing` (the one named is not on this machine) |
| `workbench.html?part=environment&standin={"unanswered":true}` | nobody said yet what jobs reach: no rule is saved anywhere |
| `workbench.html?state=noFolder` | no folder open; also `starting`, `untrusted` |
| `chat.html?scene=steps` | a scene of the chat; the names are the keys of `SCENES` |
| `chat.html?scene=changes&theme=light` | the steps of a chat that changed files, each of which opens to its lines; `approval-change`, `approval-large` and `approval-long` (lines wider than the view) are changes that wait. The themes are those of the workbench |
| `pyproject.html?scene=broken` | the page beside a `pyproject.toml`: `full`, `broken` (after a state that could be read; `first=yes` without one), `empty`, `poetry`, `reading`, `unsupported`, `stopped`, and `starting`, `untrusted`, `noFolder`; `cursor=40` marks the entry of that line, `change=no` is a file whose versions are not changed from here |

All options are in `StandInOptions`. Nothing here is part of the package.
