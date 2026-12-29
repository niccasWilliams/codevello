# The pages outside the editor

For working on the look of the workbench and of the chat without starting an editor. `node
scripts/bundle.mjs --tests` writes `out/harness/`; open `out/harness/workbench.html`,
`out/harness/strip.html` or `out/harness/chat.html` in a browser. The page is the one the extension
ships. In place of the program stands `test/standin/workbench.ts`, which answers from an invented
repository; the chat plays a scene of `test/harness/chatScenes.ts`.

What the stand-in is like is said in the address:

| Address | Shows |
|---|---|
| `workbench.html?part=pipeline` | a part: `map`, `pipeline`, `branches`, `versions`, `environment` |
| `workbench.html?standin={"signedIn":false}` | signed out of GitLab |
| `workbench.html?standin={"huge":300}` | a folder with 300 repositories |
| `workbench.html?standin={"resources":2000}` | about 2000 Terraform resources in `shop/infrastructure`, beside the usual 45 of the checkout service |
| `workbench.html?standin={"noTerraform":true}` | no Terraform anywhere, and no job that plans with it |
| `workbench.html?standin={"template":"none"}` | nobody named a template; also `own` (the repository is the template) and `missing` (the one named is not on this machine) |
| `workbench.html?state=noFolder` | no folder open; also `starting`, `untrusted` |
| `chat.html?scene=steps` | a scene of the chat; the names are the keys of `SCENES` |

All options are in `StandInOptions`. Nothing here is part of the package.
