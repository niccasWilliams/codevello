// Writes test/standin/pyproject.ts anew: the files of an invented project, and what the
// codevello program answers about them. The page outside the editor and the tests without a
// program draw these answers, so they have to be what the program really says.
//
//   node scripts/pyproject-standin.mjs [path of the program]
//
// Without a path the program is the one of CODEVELLO_E2E_PROGRAM, or the one in bin/. The
// test of the view in the editor builds the same project and holds the answers kept here
// against what the program says there, so a stand-in that is out of date is noticed.

import { execFileSync, spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const OUT = join(HERE, '..', 'test', 'standin', 'pyproject.ts');

const FILE = `[project]
name = "storefront"
version = "2.4.0"
description = "Takes orders and hands them to the warehouse."
requires-python = ">=3.11,<3.14"
license = "MIT"
authors = [{ name = "Shop Team", email = "shop@example.com" }]
dependencies = [
    "fastapi>=0.110",
    "httpx[http2]~=0.27.0",
    "pydantic>=2.7,<3",
    "acme-sdk==1.2.0",
    "pywin32>=306 ; sys_platform == 'win32'",
    "rich",
    "tools @ git+https://deploy:s3cr3t-value@git.example.com/platform/tools.git@v1.4.0",
]

[project.optional-dependencies]
postgres = ["psycopg[binary]>=3.1"]

[project.scripts]
storefront = "storefront.cli:main"

[project.entry-points."storefront.plugins"]
csv = "storefront.export:Csv"

[dependency-groups]
dev = ["pytest>=8", "pytest-cov", "ruff==0.6.9", "mypy~=1.11", { include-group = "docs" }]
docs = ["mkdocs>=1.6"]

[build-system]
requires = ["hatchling>=1.25"]
build-backend = "hatchling.build"

[tool.uv]
default-groups = ["dev"]

[[tool.uv.index]]
name = "internal"
url = "https://reader:glpat-0123456789abcdefghij@packages.example.com/api/v4/projects/7/packages/pypi/simple"
publish-url = "https://packages.example.com/api/v4/projects/7/packages/pypi"
explicit = true

[tool.uv.sources]
acme-sdk = { index = "internal" }
shared = { path = "../shared", editable = true }

[tool.ruff]
line-length = 100
target-version = "py311"

[tool.ruff.lint]
select = ["E", "F", "I", "UP"]
ignore = ["E501"]

[tool.pytest.ini_options]
testpaths = ["tests"]
addopts = "-ra --strict-markers"

[tool.coverage.report]
fail_under = 85

[tool.mypy]
strict = true
python_version = "3.11"

[tool.poe.tasks]
serve = "uvicorn storefront.app:app --reload"
check = { sequence = ["ruff check .", "mypy src"], help = "Everything a merge request has to pass." }

[tool.acme-deploy]
region = "eu"
password = "hunter2-hunter2"

[custom]
note = "ours"
`;

const PIPELINE = `stages: [check, build, release]

default:
  image: python:3.12

install:
  stage: check
  script:
    - uv sync --frozen --group dev --extra postgres

test:
  stage: check
  script:
    - uv run pytest --cov
    - uv run ruff check .

types:
  stage: check
  script: [make types]

package:
  stage: build
  script: [uv build]

release:
  stage: release
  script: [uv publish --index internal]
  rules:
    - if: $CI_COMMIT_TAG
`;

const LOCK = `version = 1
requires-python = ">=3.11, <3.14"

[[package]]
name = "fastapi"
version = "0.115.2"

[[package]]
name = "httpx"
version = "0.27.2"

[[package]]
name = "pydantic"
version = "2.9.2"

[[package]]
name = "acme-sdk"
version = "1.2.0"

[[package]]
name = "rich"
version = "13.9.1"

[[package]]
name = "pytest"
version = "8.3.3"

[[package]]
name = "ruff"
version = "0.6.9"

[[package]]
name = "mypy"
version = "1.11.2"
`;

const POETRY = `[tool.poetry]
name = "ledger"
version = "0.9.1"
description = "Keeps the books."

[tool.poetry.dependencies]
python = "^3.11"
requests = "^2.31"
pendulum = { version = "~3.0", optional = true }
sdk = { git = "https://git.example.com/sdk/python-sdk.git", branch = "main" }
numpy = [{ version = "^1.26", python = "<3.13" }, { version = "^2.1", python = ">=3.13" }]

[tool.poetry.group.dev.dependencies]
pytest = "*"
black = "24.8.0"

[tool.poetry.extras]
dates = ["pendulum"]

[tool.poetry.scripts]
ledger = "ledger.cli:main"

[[tool.poetry.source]]
name = "internal"
url = "https://packages.example.com/simple"
priority = "supplemental"

[tool.black]
line-length = 100

[build-system]
requires = ["poetry-core>=1.9"]
build-backend = "poetry.core.masonry.api"
`;

/** The project the answers are about, as GitLab names it. */
const PROJECT = 'shop/storefront';
/** A second one, written for Poetry, with neither a pipeline nor a lock file. */
const OTHER = 'shop/ledger';

/** The repositories beside it: one publishes a package the project pins, one is named by a tag it does not have. */
const NEIGHBOURS = [
  {
    project: 'sdk/python-sdk',
    files: {
      'pyproject.toml': '[project]\nname = "acme-sdk"\n[build-system]\nrequires = []\n',
      '.gitlab-ci.yml': 'publish:\n  script: [uv publish]\n  rules:\n    - if: $CI_COMMIT_TAG\n',
    },
    tags: ['v1.2.0', 'v1.3.0'],
  },
  { project: 'platform/tools', files: { 'README.md': 'Tools.\n' }, tags: ['v1.0.0', 'v1.5.0'] },
];

/** What signs in somewhere in FILE. */
const SECRETS = ['s3cr3t-value', 'glpat-0123456789abcdefghij', 'hunter2-hunter2', 'reader:', 'deploy:'];

function program() {
  const named = process.argv[2] ?? process.env['CODEVELLO_E2E_PROGRAM'] ?? join(HERE, '..', 'bin', process.platform === 'win32' ? 'codevello.exe' : 'codevello');
  if (!existsSync(named)) {
    throw new Error(`There is no program at ${named}. Build it and name it: node scripts/pyproject-standin.mjs <path>`);
  }
  return resolve(named);
}

function repository(work, project, files, tags) {
  const folder = join(work, project);
  const git = (...args) => execFileSync('git', ['-C', folder, '-c', 'user.name=Test', '-c', 'user.email=test@example.com', '-c', 'commit.gpgsign=false', ...args], { stdio: 'ignore' });
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(folder, path)), { recursive: true });
    writeFileSync(join(folder, path), text);
  }
  git('init', '--quiet', '--initial-branch=main');
  git('remote', 'add', 'origin', `git@git.example.com:${project}.git`);
  git('add', '--', ...Object.keys(files));
  git('commit', '--quiet', '--message', 'First');
  for (const tag of tags) {
    git('tag', tag);
  }
  return folder;
}

/** Starts the program and gives a way to ask it. */
function start(executable, config) {
  const child = spawn(executable, ['acp'], { env: { ...process.env, CODEVELLO_CONFIG_DIR_PATH: config }, stdio: ['pipe', 'pipe', 'inherit'] });
  const waiting = new Map();
  createInterface({ input: child.stdout }).on('line', (line) => {
    const message = JSON.parse(line);
    waiting.get(message.id)?.(message);
  });
  let next = 0;
  const call = (method, params) =>
    new Promise((done) => {
      next += 1;
      waiting.set(next, done);
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id: next, method, params })}\n`);
    });
  return { call, stop: () => child.stdin.end() };
}

const literal = (text) => `\`${text.replace(/\\/g, '\\\\').replace(/`/g, '\\`').replace(/\$\{/g, '\\${')}\``;

function source(answers) {
  return `// What the program answers about a pyproject.toml, for the page outside the editor and for
// tests without a program. Written by scripts/pyproject-standin.mjs, never by hand: these are
// the answers the codevello program gave to \`repo/pyproject\` for the files below, in a made-up
// folder \`/work\` that also holds the repositories of \`NEIGHBOURS\`. Nothing here reads a file:
// what the program would say for another text is not known. The test of the view in the editor
// builds the same project and holds these answers against the program.

/** The file the answers are about. A test in the editor has the real program read the same text. */
export const FILE = ${literal(FILE)};

/** The pipeline beside it. */
export const PIPELINE = ${literal(PIPELINE)};

/** What a lock file of uv holds of it, as far as it matters here. */
export const LOCK = ${literal(LOCK)};

/** The project as GitLab names it, and the folder it has in the answers. */
export const PROJECT = ${JSON.stringify(PROJECT)};
export const FOLDER = ${JSON.stringify(`/work/${PROJECT}`)};

/** The repositories beside it: one publishes a package the project pins, one is named by a tag it does not have. */
export const NEIGHBOURS: readonly { readonly project: string; readonly files: Readonly<Record<string, string>>; readonly tags: readonly string[] }[] = ${JSON.stringify(NEIGHBOURS, null, 2)};

/** What signs in somewhere in \`FILE\`. None of it may ever be shown. */
export const SECRETS: readonly string[] = ${JSON.stringify(SECRETS)};

/** How \`FILE\` reads while its version is half typed. */
export function halfTyped(text: string): string {
  return text.replace('version = "2.4.0"', 'version = ');
}

const ANSWERS = ${JSON.stringify(answers, null, 2)} as const;

export type Scene = keyof typeof ANSWERS;

export function isScene(name: string): name is Scene {
  return Object.hasOwn(ANSWERS, name);
}

/**
 * The answer for a scene: \`full\` is \`FILE\`, \`broken\` the same with a version that is half
 * typed, \`empty\` a file with nothing in it, \`poetry\` a project written for Poetry.
 */
export function answerOf(scene: Scene): unknown {
  return structuredClone(ANSWERS[scene]);
}
`;
}

async function main() {
  const executable = program();
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'codevello-standin-')));
  const work = join(root, 'work');
  try {
    for (const { project, files, tags } of NEIGHBOURS) {
      repository(work, project, files, tags);
    }
    const store = repository(work, PROJECT, { 'pyproject.toml': FILE, '.gitlab-ci.yml': PIPELINE, 'uv.lock': LOCK }, []);
    const ledger = repository(work, OTHER, { 'pyproject.toml': POETRY }, []);
    const { call, stop } = start(executable, join(root, 'config'));
    await call('initialize', { protocolVersion: 1, clientCapabilities: {} });
    const ask = async (cwd, text) => {
      const answer = await call('_codevello/repo/pyproject', { cwd, path: join(cwd, 'pyproject.toml'), text, roots: [work] });
      if (answer.error !== undefined) {
        throw new Error(JSON.stringify(answer.error));
      }
      // The folder made here has another name on every run: the answers name `/work`.
      return JSON.parse(JSON.stringify(answer.result).split(JSON.stringify(work).slice(1, -1)).join('/work'));
    };
    const answers = {
      full: await ask(store, FILE),
      broken: await ask(store, FILE.replace('version = "2.4.0"', 'version = ')),
      empty: await ask(store, ''),
      poetry: await ask(ledger, POETRY),
    };
    stop();
    writeFileSync(OUT, source(answers));
    console.log(`Wrote ${OUT}`);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

await main();
