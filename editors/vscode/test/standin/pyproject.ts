// What the program answers about a pyproject.toml, for the page outside the editor and for
// tests without a program. Written by scripts/pyproject-standin.mjs, never by hand: these are
// the answers the codevello program gave to `repo/pyproject` for the files below, in a made-up
// folder `/work` that also holds the repositories of `NEIGHBOURS`. Nothing here reads a file:
// what the program would say for another text is not known. The test of the view in the editor
// builds the same project and holds these answers against the program.

/** The file the answers are about. A test in the editor has the real program read the same text. */
export const FILE = `[project]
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

/** The pipeline beside it. */
export const PIPELINE = `stages: [check, build, release]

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

/** What a lock file of uv holds of it, as far as it matters here. */
export const LOCK = `version = 1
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

/** The project as GitLab names it, and the folder it has in the answers. */
export const PROJECT = "shop/storefront";
export const FOLDER = "/work/shop/storefront";

/** The repositories beside it: one publishes a package the project pins, one is named by a tag it does not have. */
export const NEIGHBOURS: readonly { readonly project: string; readonly files: Readonly<Record<string, string>>; readonly tags: readonly string[] }[] = [
  {
    "project": "sdk/python-sdk",
    "files": {
      "pyproject.toml": "[project]\nname = \"acme-sdk\"\n[build-system]\nrequires = []\n",
      ".gitlab-ci.yml": "publish:\n  script: [uv publish]\n  rules:\n    - if: $CI_COMMIT_TAG\n"
    },
    "tags": [
      "v1.2.0",
      "v1.3.0"
    ]
  },
  {
    "project": "platform/tools",
    "files": {
      "README.md": "Tools.\n"
    },
    "tags": [
      "v1.0.0",
      "v1.5.0"
    ]
  }
];

/** What signs in somewhere in `FILE`. None of it may ever be shown. */
export const SECRETS: readonly string[] = ["s3cr3t-value","glpat-0123456789abcdefghij","hunter2-hunter2","reader:","deploy:"];

/** How `FILE` reads while its version is half typed. */
export function halfTyped(text: string): string {
  return text.replace('version = "2.4.0"', 'version = ');
}

const ANSWERS = {
  "full": {
    "about": {
      "description": {
        "line": 4,
        "text": "Takes orders and hands them to the warehouse."
      },
      "more": [
        {
          "line": 6,
          "says": "MIT",
          "text": "Licence"
        },
        {
          "line": 7,
          "says": "Shop Team",
          "text": "Authors"
        }
      ],
      "name": {
        "line": 2,
        "text": "storefront"
      },
      "python": {
        "line": 5,
        "says": "Python 3.11 or newer, below 3.14",
        "text": ">=3.11,<3.14"
      },
      "version": {
        "line": 3,
        "text": "2.4.0"
      }
    },
    "build": {
      "backend": "hatchling.build",
      "line": 31,
      "requires": [
        {
          "extras": [],
          "held": "open",
          "line": 32,
          "means": "1.25 or newer",
          "name": "hatchling",
          "written": ">=1.25"
        }
      ],
      "says": "Hatchling builds the package."
    },
    "commands": [
      {
        "how": "uv run storefront",
        "kind": "script",
        "line": 22,
        "name": "storefront",
        "origin": "project.scripts",
        "runs": "storefront.cli:main",
        "says": "Calls `main` in `storefront.cli`."
      },
      {
        "kind": "plugin",
        "line": 25,
        "name": "csv",
        "origin": "project.entry-points.storefront.plugins",
        "runs": "storefront.export:Csv",
        "says": "Offered to `storefront.plugins`."
      },
      {
        "how": "poe serve",
        "kind": "task",
        "line": 68,
        "name": "serve",
        "origin": "tool.poe.tasks",
        "runs": "uvicorn storefront.app:app --reload",
        "says": ""
      },
      {
        "how": "poe check",
        "kind": "task",
        "line": 69,
        "name": "check",
        "origin": "tool.poe.tasks",
        "runs": "ruff check . && mypy src",
        "says": "Everything a merge request has to pass."
      }
    ],
    "groups": [
      {
        "includes": [],
        "items": [
          {
            "extras": [],
            "held": "open",
            "line": 9,
            "locked": "0.115.2",
            "means": "0.110 or newer",
            "name": "fastapi",
            "written": ">=0.110"
          },
          {
            "extras": [
              "http2"
            ],
            "held": "bounded",
            "line": 10,
            "locked": "0.27.2",
            "means": "0.27.0 or newer, below 0.28",
            "name": "httpx",
            "written": "~=0.27.0"
          },
          {
            "extras": [],
            "held": "bounded",
            "line": 11,
            "locked": "2.9.2",
            "means": "2.7 or newer, below 3",
            "name": "pydantic",
            "written": ">=2.7,<3"
          },
          {
            "extras": [],
            "from": "internal",
            "held": "fixed",
            "line": 12,
            "locked": "1.2.0",
            "means": "exactly 1.2.0",
            "name": "acme-sdk",
            "newest": "1.3.0",
            "state": "outdated",
            "use": "package|pyproject.toml|acme-sdk|==1.2.0|1",
            "written": "==1.2.0"
          },
          {
            "extras": [],
            "held": "open",
            "line": 13,
            "means": "306 or newer",
            "name": "pywin32",
            "only": "only on Windows",
            "written": ">=306"
          },
          {
            "extras": [],
            "held": "any",
            "line": 14,
            "locked": "13.9.1",
            "means": "any version",
            "name": "rich"
          },
          {
            "extras": [],
            "from": "Git",
            "held": "fixed",
            "line": 15,
            "means": "`v1.4.0` of git.example.com/platform/tools",
            "name": "tools",
            "newest": "v1.5.0",
            "state": "missing",
            "use": "package|pyproject.toml|tools|v1.4.0|1",
            "written": "v1.4.0"
          }
        ],
        "kind": "main",
        "line": 8,
        "more": 0,
        "name": "",
        "origin": "project.dependencies"
      },
      {
        "how": "uv sync --extra postgres",
        "includes": [],
        "items": [
          {
            "extras": [
              "binary"
            ],
            "held": "open",
            "line": 19,
            "means": "3.1 or newer",
            "name": "psycopg",
            "written": ">=3.1"
          }
        ],
        "kind": "optional",
        "line": 19,
        "more": 0,
        "name": "postgres",
        "origin": "project.optional-dependencies.postgres"
      },
      {
        "how": "uv sync --group dev",
        "includes": [
          "docs"
        ],
        "items": [
          {
            "extras": [],
            "held": "open",
            "line": 28,
            "locked": "8.3.3",
            "means": "8 or newer",
            "name": "pytest",
            "written": ">=8"
          },
          {
            "extras": [],
            "held": "any",
            "line": 28,
            "means": "any version",
            "name": "pytest-cov"
          },
          {
            "extras": [],
            "held": "fixed",
            "line": 28,
            "locked": "0.6.9",
            "means": "exactly 0.6.9",
            "name": "ruff",
            "written": "==0.6.9"
          },
          {
            "extras": [],
            "held": "bounded",
            "line": 28,
            "locked": "1.11.2",
            "means": "1.11 or newer, below 2",
            "name": "mypy",
            "written": "~=1.11"
          }
        ],
        "kind": "group",
        "line": 28,
        "more": 0,
        "name": "dev",
        "origin": "dependency-groups.dev"
      },
      {
        "how": "uv sync --group docs",
        "includes": [],
        "items": [
          {
            "extras": [],
            "held": "open",
            "line": 29,
            "means": "1.6 or newer",
            "name": "mkdocs",
            "written": ">=1.6"
          }
        ],
        "kind": "group",
        "line": 29,
        "more": 0,
        "name": "docs",
        "origin": "dependency-groups.docs"
      }
    ],
    "lock": {
      "name": "uv.lock",
      "place": {
        "path": "/work/shop/storefront/uv.lock"
      }
    },
    "path": "/work/shop/storefront/pyproject.toml",
    "pipeline": {
      "entry": {
        "path": "/work/shop/storefront/.gitlab-ci.yml"
      },
      "incomplete": false,
      "more": 0,
      "uses": [
        {
          "about": [
            {
              "kind": "group",
              "name": "dev"
            },
            {
              "kind": "extra",
              "name": "postgres"
            }
          ],
          "certainty": "read",
          "does": "install",
          "job": "install",
          "place": {
            "line": 6,
            "path": "/work/shop/storefront/.gitlab-ci.yml"
          },
          "runs": "uv sync --frozen --group dev --extra postgres",
          "says": "installs the dependencies, with the group `dev`, with the optional part `postgres`, as the lock file has them"
        },
        {
          "about": [
            {
              "kind": "tool",
              "name": "pytest"
            }
          ],
          "certainty": "read",
          "does": "test",
          "job": "test",
          "place": {
            "line": 11,
            "path": "/work/shop/storefront/.gitlab-ci.yml"
          },
          "runs": "uv run pytest --cov",
          "says": "runs pytest"
        },
        {
          "about": [
            {
              "kind": "tool",
              "name": "coverage"
            }
          ],
          "certainty": "read",
          "does": "test",
          "job": "test",
          "place": {
            "line": 11,
            "path": "/work/shop/storefront/.gitlab-ci.yml"
          },
          "runs": "uv run pytest --cov",
          "says": "measures what the tests reach"
        },
        {
          "about": [
            {
              "kind": "tool",
              "name": "ruff"
            }
          ],
          "certainty": "read",
          "does": "lint",
          "job": "test",
          "place": {
            "line": 11,
            "path": "/work/shop/storefront/.gitlab-ci.yml"
          },
          "runs": "uv run ruff check .",
          "says": "runs Ruff"
        },
        {
          "about": [
            {
              "kind": "tool",
              "name": "mypy"
            }
          ],
          "certainty": "guessed",
          "does": "types",
          "job": "types",
          "place": {
            "line": 17,
            "path": "/work/shop/storefront/.gitlab-ci.yml"
          },
          "says": "probably checks types"
        },
        {
          "about": [
            {
              "kind": "build",
              "name": ""
            }
          ],
          "certainty": "read",
          "does": "build",
          "job": "package",
          "place": {
            "line": 21,
            "path": "/work/shop/storefront/.gitlab-ci.yml"
          },
          "runs": "uv build",
          "says": "builds the package"
        },
        {
          "about": [
            {
              "kind": "project",
              "name": ""
            }
          ],
          "certainty": "read",
          "does": "publish",
          "job": "release",
          "place": {
            "line": 25,
            "path": "/work/shop/storefront/.gitlab-ci.yml"
          },
          "runs": "uv publish --index internal",
          "says": "publishes the package"
        }
      ]
    },
    "rest": [
      {
        "line": 75,
        "name": "custom",
        "says": "1 setting"
      }
    ],
    "sources": [
      {
        "address": "https://packages.example.com/api/v4/projects/7/packages/pypi/simple",
        "hidden": true,
        "kind": "index",
        "line": 38,
        "name": "internal",
        "packages": [
          "acme-sdk"
        ],
        "says": "Only for the packages that name it."
      },
      {
        "address": "https://packages.example.com/api/v4/projects/7/packages/pypi",
        "hidden": false,
        "kind": "publish",
        "line": 38,
        "name": "internal",
        "packages": [],
        "says": "`uv publish --index` sends the package here."
      },
      {
        "address": "git+https://git.example.com/platform/tools.git@v1.4.0",
        "hidden": true,
        "kind": "git",
        "line": 15,
        "name": "tools",
        "packages": [],
        "says": "`v1.4.0` of git.example.com/platform/tools."
      },
      {
        "address": "../shared",
        "hidden": false,
        "kind": "folder",
        "line": 46,
        "name": "shared",
        "packages": [],
        "says": "The folder `../shared`, and what changes there counts at once."
      }
    ],
    "tools": [
      {
        "count": 5,
        "does": "installs and locks",
        "key": "uv",
        "known": true,
        "line": 35,
        "name": "uv",
        "says": "Installs the group `dev` without being asked; 2 packages from a place of their own; 1 index.",
        "settings": [
          {
            "line": 36,
            "name": "default-groups",
            "value": "dev"
          },
          {
            "line": 38,
            "name": "index",
            "value": "1 table"
          },
          {
            "line": 45,
            "name": "sources.acme-sdk.index",
            "value": "internal"
          },
          {
            "line": 46,
            "name": "sources.shared.editable",
            "value": "true"
          },
          {
            "line": 46,
            "name": "sources.shared.path",
            "value": "../shared"
          }
        ],
        "untold": 0
      },
      {
        "count": 4,
        "does": "finds mistakes and formats",
        "key": "ruff",
        "known": true,
        "line": 48,
        "name": "Ruff",
        "says": "Lines up to 100 characters; written for Python 3.11; checks the rules E, F, I, UP; leaves out E501.",
        "settings": [
          {
            "line": 49,
            "name": "line-length",
            "value": "100"
          },
          {
            "line": 50,
            "name": "target-version",
            "value": "py311"
          },
          {
            "line": 53,
            "name": "lint.select",
            "value": "E, F, I, UP"
          },
          {
            "line": 54,
            "name": "lint.ignore",
            "value": "E501"
          }
        ],
        "untold": 0
      },
      {
        "count": 2,
        "does": "runs tests",
        "key": "pytest",
        "known": true,
        "line": 56,
        "name": "pytest",
        "says": "Looks for tests in `tests`; always runs with `-ra --strict-markers`.",
        "settings": [
          {
            "line": 57,
            "name": "ini_options.testpaths",
            "value": "tests"
          },
          {
            "line": 58,
            "name": "ini_options.addopts",
            "value": "-ra --strict-markers"
          }
        ],
        "untold": 0
      },
      {
        "count": 1,
        "does": "measures what the tests reach",
        "key": "coverage",
        "known": true,
        "line": 60,
        "name": "Coverage.py",
        "says": "Fails below 85 percent.",
        "settings": [
          {
            "line": 61,
            "name": "report.fail_under",
            "value": "85"
          }
        ],
        "untold": 0
      },
      {
        "count": 2,
        "does": "checks types",
        "key": "mypy",
        "known": true,
        "line": 63,
        "name": "mypy",
        "says": "Strict; for Python 3.11.",
        "settings": [
          {
            "line": 64,
            "name": "strict",
            "value": "true"
          },
          {
            "line": 65,
            "name": "python_version",
            "value": "3.11"
          }
        ],
        "untold": 0
      },
      {
        "count": 3,
        "does": "runs named tasks",
        "key": "poe",
        "known": true,
        "line": 67,
        "name": "Poe the Poet",
        "says": "2 tasks.",
        "settings": [
          {
            "line": 68,
            "name": "tasks.serve",
            "value": "uvicorn storefront.app:app --reload"
          },
          {
            "line": 69,
            "name": "tasks.check.help",
            "value": "Everything a merge request has to pass."
          },
          {
            "line": 69,
            "name": "tasks.check.sequence",
            "value": "ruff check ., mypy src"
          }
        ],
        "untold": 0
      },
      {
        "count": 2,
        "key": "acme-deploy",
        "known": false,
        "line": 71,
        "name": "acme-deploy",
        "says": "",
        "settings": [
          {
            "line": 72,
            "name": "region",
            "value": "eu"
          },
          {
            "line": 73,
            "name": "password",
            "value": "(hidden)"
          }
        ],
        "untold": 2
      }
    ],
    "writtenFor": [
      "PEP 621",
      "uv"
    ]
  },
  "broken": {
    "about": {
      "more": []
    },
    "broken": {
      "column": 11,
      "line": 3,
      "text": "string values must be quoted, expected literal string"
    },
    "commands": [],
    "groups": [],
    "path": "/work/shop/storefront/pyproject.toml",
    "rest": [],
    "sources": [],
    "tools": [],
    "writtenFor": []
  },
  "empty": {
    "about": {
      "more": []
    },
    "commands": [],
    "groups": [],
    "lock": {
      "name": "uv.lock",
      "place": {
        "path": "/work/shop/storefront/uv.lock"
      }
    },
    "path": "/work/shop/storefront/pyproject.toml",
    "pipeline": {
      "entry": {
        "path": "/work/shop/storefront/.gitlab-ci.yml"
      },
      "incomplete": false,
      "more": 0,
      "uses": [
        {
          "about": [],
          "certainty": "read",
          "does": "install",
          "job": "install",
          "place": {
            "line": 6,
            "path": "/work/shop/storefront/.gitlab-ci.yml"
          },
          "runs": "uv sync --frozen --group dev --extra postgres",
          "says": "installs the dependencies, with the group `dev`, with the optional part `postgres`, as the lock file has them"
        }
      ]
    },
    "rest": [],
    "sources": [],
    "tools": [],
    "writtenFor": []
  },
  "poetry": {
    "about": {
      "description": {
        "line": 4,
        "text": "Keeps the books."
      },
      "more": [],
      "name": {
        "line": 2,
        "text": "ledger"
      },
      "python": {
        "line": 7,
        "says": "Python 3.11 or newer, below 4",
        "text": "^3.11"
      },
      "version": {
        "line": 3,
        "text": "0.9.1"
      }
    },
    "build": {
      "backend": "poetry.core.masonry.api",
      "line": 31,
      "requires": [
        {
          "extras": [],
          "held": "open",
          "line": 32,
          "means": "1.9 or newer",
          "name": "poetry-core",
          "written": ">=1.9"
        }
      ],
      "says": "Poetry builds the package."
    },
    "commands": [
      {
        "how": "poetry run ledger",
        "kind": "script",
        "line": 21,
        "name": "ledger",
        "origin": "tool.poetry.scripts",
        "runs": "ledger.cli:main",
        "says": "Calls `main` in `ledger.cli`."
      }
    ],
    "groups": [
      {
        "includes": [],
        "items": [
          {
            "extras": [],
            "held": "bounded",
            "line": 8,
            "means": "2.31 or newer, below 3",
            "name": "requests",
            "written": "^2.31"
          },
          {
            "extras": [],
            "held": "bounded",
            "line": 9,
            "means": "3.0 or newer, below 3.1",
            "name": "pendulum",
            "only": "only with an optional part that names it",
            "written": "~3.0"
          },
          {
            "extras": [],
            "from": "Git",
            "held": "open",
            "line": 10,
            "means": "the branch `main` of git.example.com/sdk/python-sdk: every commit there",
            "name": "sdk",
            "newest": "v1.3.0",
            "state": "moving",
            "use": "package|pyproject.toml|sdk|main|1",
            "written": "main"
          },
          {
            "extras": [],
            "held": "unknown",
            "line": 11,
            "means": "one of 2 constraints, by system or Python",
            "name": "numpy"
          }
        ],
        "kind": "main",
        "line": 6,
        "more": 0,
        "name": "",
        "origin": "tool.poetry.dependencies"
      },
      {
        "how": "poetry install --extras dates",
        "includes": [],
        "items": [
          {
            "extras": [],
            "held": "elsewhere",
            "line": 18,
            "means": "as the dependencies of the project have it",
            "name": "pendulum"
          }
        ],
        "kind": "optional",
        "line": 18,
        "more": 0,
        "name": "dates",
        "origin": "tool.poetry.extras.dates"
      },
      {
        "how": "poetry install --with dev",
        "includes": [],
        "items": [
          {
            "extras": [],
            "held": "any",
            "line": 14,
            "means": "any version",
            "name": "pytest",
            "written": "*"
          },
          {
            "extras": [],
            "held": "fixed",
            "line": 15,
            "means": "exactly 24.8.0",
            "name": "black",
            "written": "24.8.0"
          }
        ],
        "kind": "group",
        "line": 13,
        "more": 0,
        "name": "dev",
        "origin": "tool.poetry.group.dev.dependencies"
      }
    ],
    "path": "/work/shop/ledger/pyproject.toml",
    "rest": [],
    "sources": [
      {
        "address": "https://packages.example.com/simple",
        "hidden": false,
        "kind": "index",
        "line": 23,
        "name": "internal",
        "packages": [],
        "says": "Asked for what the others do not have."
      },
      {
        "address": "https://git.example.com/sdk/python-sdk.git",
        "hidden": false,
        "kind": "git",
        "line": 10,
        "name": "sdk",
        "packages": [],
        "says": "The branch `main` of git.example.com/sdk/python-sdk: every commit there."
      }
    ],
    "tools": [
      {
        "count": 15,
        "does": "installs, locks and builds",
        "key": "poetry",
        "known": true,
        "line": 1,
        "name": "Poetry",
        "says": "The group `dev`; 1 source.",
        "settings": [
          {
            "line": 2,
            "name": "name",
            "value": "ledger"
          },
          {
            "line": 3,
            "name": "version",
            "value": "0.9.1"
          },
          {
            "line": 4,
            "name": "description",
            "value": "Keeps the books."
          },
          {
            "line": 7,
            "name": "dependencies.python",
            "value": "^3.11"
          },
          {
            "line": 8,
            "name": "dependencies.requests",
            "value": "^2.31"
          },
          {
            "line": 9,
            "name": "dependencies.pendulum.optional",
            "value": "true"
          },
          {
            "line": 9,
            "name": "dependencies.pendulum.version",
            "value": "~3.0"
          },
          {
            "line": 10,
            "name": "dependencies.sdk.branch",
            "value": "main"
          },
          {
            "line": 10,
            "name": "dependencies.sdk.git",
            "value": "https://git.example.com/sdk/python-sdk.git"
          },
          {
            "line": 11,
            "name": "dependencies.numpy",
            "value": "2 tables"
          },
          {
            "line": 14,
            "name": "group.dev.dependencies.pytest",
            "value": "*"
          },
          {
            "line": 15,
            "name": "group.dev.dependencies.black",
            "value": "24.8.0"
          },
          {
            "line": 18,
            "name": "extras.dates",
            "value": "pendulum"
          },
          {
            "line": 21,
            "name": "scripts.ledger",
            "value": "ledger.cli:main"
          },
          {
            "line": 23,
            "name": "source",
            "value": "1 table"
          }
        ],
        "untold": 0
      },
      {
        "count": 1,
        "does": "formats",
        "key": "black",
        "known": true,
        "line": 28,
        "name": "Black",
        "says": "Lines up to 100 characters.",
        "settings": [
          {
            "line": 29,
            "name": "line-length",
            "value": "100"
          }
        ],
        "untold": 0
      }
    ],
    "writtenFor": [
      "Poetry"
    ]
  }
} as const;

export type Scene = keyof typeof ANSWERS;

export function isScene(name: string): name is Scene {
  return Object.hasOwn(ANSWERS, name);
}

/**
 * The answer for a scene: `full` is `FILE`, `broken` the same with a version that is half
 * typed, `empty` a file with nothing in it, `poetry` a project written for Poetry.
 */
export function answerOf(scene: Scene): unknown {
  return structuredClone(ANSWERS[scene]);
}
