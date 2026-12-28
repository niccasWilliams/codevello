# The workbench outside the editor

For working on the look of the workbench without starting an editor. `node scripts/bundle.mjs
--tests` writes `out/harness/`; open `out/harness/workbench.html` or `out/harness/strip.html` in a
browser. The page is the one the extension ships. In place of the program stands
`test/standin/workbench.ts`, which answers from an invented repository.

What the stand-in is like is said in the address:

| Address | Shows |
|---|---|
| `workbench.html?part=pipeline` | a part: `map`, `pipeline`, `branches`, `versions`, `environment` |
| `workbench.html?standin={"signedIn":false}` | signed out of GitLab |
| `workbench.html?standin={"huge":300}` | a folder with 300 repositories |
| `workbench.html?state=noFolder` | no folder open; also `starting`, `untrusted` |

All options are in `StandInOptions`. Nothing here is part of the package.
