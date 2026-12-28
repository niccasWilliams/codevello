//! Invented logs in the form runners write them. Built here line by line, because a file of
//! thousands of lines shows nobody what is special about it.

use std::fmt::Write as _;

pub(super) struct Case {
    pub name: &'static str,
    pub log: String,
    pub failure: &'static str,
    /// Texts that must survive, without which the reader would not know what happened.
    pub decisive: &'static [&'static str],
    /// Part of the diagnosis; empty if there should be none.
    pub says: &'static str,
}

struct Log {
    text: String,
    clock: usize,
    /// Newer runners put a time in front of each line.
    stamped: bool,
}

impl Log {
    fn new(stamped: bool) -> Self {
        let text = String::new();
        let mut log = Self {
            text,
            clock: 0,
            stamped,
        };
        log.line("\x1b[0KRunning with gitlab-runner 18.8.0 (0a1b2c3d)\x1b[0;m");
        log.line("\x1b[0K  on build-7 t1_AbCdEf, system ID: s_0123456789ab\x1b[0;m");
        log
    }

    fn line(&mut self, text: &str) -> &mut Self {
        self.clock += 1;
        if self.stamped {
            let (minute, second) = (self.clock / 60 % 60, self.clock % 60);
            let stream = if text.contains("rror") { "01E" } else { "01O" };
            let _ = write!(
                self.text,
                "2026-03-01T10:{minute:02}:{second:02}.123456Z {stream} "
            );
        }
        self.text.push_str(text);
        self.text.push('\n');
        self
    }

    fn lines(&mut self, texts: &str) -> &mut Self {
        for text in texts.lines() {
            self.line(text);
        }
        self
    }

    fn many(&mut self, count: usize, text: impl Fn(usize) -> String) -> &mut Self {
        for number in 0..count {
            self.line(&text(number));
        }
        self
    }

    fn section(&mut self, name: &str, heading: &str) -> &mut Self {
        let at = 1_772_359_200 + self.clock;
        self.line(&format!(
            "\x1b[0Ksection_start:{at}:{name}\r\x1b[0K\x1b[0K\x1b[36;1m{heading}\x1b[0;m\x1b[0;m"
        ))
    }

    fn end_section(&mut self, name: &str) -> &mut Self {
        let at = 1_772_359_200 + self.clock;
        self.line(&format!("\x1b[0Ksection_end:{at}:{name}\r\x1b[0K"))
    }

    fn prepared(&mut self) -> &mut Self {
        self.section("prepare_executor", "Preparing the \"docker\" executor")
            .line("Using Docker executor with image registry.example.com/python:3.12 ...")
            .end_section("prepare_executor")
            .section("get_sources", "Getting source from Git repository")
            .line("Fetching changes with git depth set to 20...")
            .line("Checking out 5f3c2a1b as detached HEAD (ref is main)...")
            .end_section("get_sources")
            .section(
                "step_script",
                "Executing \"step_script\" stage of the job script",
            )
    }

    fn command(&mut self, command: &str) -> &mut Self {
        self.line(&format!("\x1b[32;1m$ {command}\x1b[0;m"))
    }

    fn failed(&mut self, verdict: &str) -> String {
        self.end_section("step_script")
            .section(
                "cleanup_file_variables",
                "Cleaning up project directory and file based variables",
            )
            .end_section("cleanup_file_variables")
            .line(&format!("\x1b[31;1mERROR: Job failed: {verdict}\x1b[0;m"));
        std::mem::take(&mut self.text)
    }
}

fn script(stamped: bool) -> Log {
    let mut log = Log::new(stamped);
    log.prepared();
    log
}

fn pip_noise(log: &mut Log, count: usize) {
    log.command("pip install -r requirements.txt");
    for number in 0..count {
        log.line(&format!(
            "Collecting example-package-{number}==1.{number}.0"
        ));
        log.line(&format!(
            "  Downloading example_package_{number}-1.{number}.0-py3-none-any.whl (12 kB)"
        ));
        log.line("     \x1b[38;5;237m━━━━━━━━━━\x1b[0m 1.0/12.0 kB\r     ━━━━━━━━━━━━━━━━━━━━ 12.0/12.0 kB 3.1 MB/s");
    }
    log.line("Successfully installed example-package-0-1.0.0");
}

pub(super) fn all() -> Vec<Case> {
    let mut cases = tools();
    cases.extend(runners());
    cases.extend(others());
    cases
}

/// Chatter of a program with no two lines alike, some of which sound worse than they are.
fn chatter(number: usize) -> String {
    const WHO: [&str; 7] = [
        "cache", "worker", "router", "schema", "mailer", "queue", "index",
    ];
    const WHAT: [&str; 11] = [
        "loaded the settings of",
        "could not find a cached copy, building",
        "connected to",
        "retry after timeout succeeded for",
        "skipped the missing optional file of",
        "wrote the summary for",
        "INFO error handler registered for",
        "checked the signature of",
        "warmed up",
        "denied by default, then allowed:",
        "finished with",
    ];
    let (who, what) = (WHO[number % 7], WHAT[number % 11]);
    let other = WHO[(number / 7 + 3) % 7];
    format!(
        "{who}: {what} {other}{}",
        ["", " at last", " in time"][number % 3]
    )
}

/// Tools the rules were not written for.
#[allow(clippy::too_many_lines, reason = "a list of texts")]
fn others() -> Vec<Case> {
    let mut cases = Vec::new();
    let mut add = |name, log, decisive, says| {
        let failure = "script_failure";
        cases.push(Case {
            name,
            log,
            failure,
            decisive,
            says,
        });
    };

    let mut log = script(true);
    log.command("npx jest --ci");
    log.many(2_100, chatter);
    log.lines(
        "FAIL src/cart/total.test.ts\n  ● total › adds the tax\n\n    expect(received).toBe(expected) // Object.is equality\n\n\
         \x20   Expected: 119\n    Received: 100\n\n      12 |   const sum = total([100], 0.19);\n    > 13 |   expect(sum).toBe(119);\n\
         \x20        |               ^\n\n      at Object.<anonymous> (src/cart/total.test.ts:13:15)\n",
    );
    log.many(500, |n| format!("PASS src/other/file-{n}.test.ts"));
    log.lines("Test Suites: 1 failed, 500 passed, 501 total\nTests:       1 failed, 2210 passed, 2211 total");
    let decisive: &[&str] = &["total › adds the tax", "Expected: 119", "Received: 100"];
    add("jest", log.failed("exit code 1"), decisive, "A test failed");

    let mut log = script(false);
    log.command("go test ./...");
    log.many(700, |n| {
        format!("ok  \tgit.example.com/platform/app/pkg{n}\t0.0{n}s")
    });
    log.lines(
        "--- FAIL: TestParse (0.00s)\n    parse_test.go:27: got 3 items, want 4\nFAIL\n\
         FAIL\tgit.example.com/platform/app/parse\t0.012s",
    );
    log.many(700, |n| {
        format!("ok  \tgit.example.com/platform/app/more{n}\t0.0{n}s")
    });
    log.line("FAIL");
    let decisive: &[&str] = &["--- FAIL: TestParse", "got 3 items, want 4"];
    add(
        "go",
        log.failed("exit code 1"),
        decisive,
        "`go test ./...` ended",
    );

    let mut log = script(true);
    log.command("npx eslint .");
    log.many(2_050, chatter);
    log.lines(
        "/builds/platform/app/src/menu.ts\n  14:7  error  'items' is assigned a value but never used  no-unused-vars\n\
         \n✖ 1 problem (1 error, 0 warnings)",
    );
    let decisive: &[&str] = &["'items' is assigned a value but never used", "src/menu.ts"];
    add(
        "eslint",
        log.failed("exit code 1"),
        decisive,
        "`npx eslint .` ended",
    );

    let mut log = script(false);
    log.command("coverage report");
    log.many(1_300, |n| {
        format!(
            "src/app/module_{n}.py      {}      {}    8{}%",
            40 + n,
            n % 9,
            n % 10
        )
    });
    log.line("TOTAL 5210 1480 71%");
    log.line("Coverage of 71 is below the threshold of 80");
    let decisive: &[&str] = &["Coverage of 71 is below the threshold of 80"];
    add(
        "no word for error",
        log.failed("exit code 2"),
        decisive,
        "`coverage report` ended with exit code 2",
    );

    let mut log = script(true);
    log.command("docker build -t app .");
    log.many(900, |n| {
        format!("#{} {}.{} {}", n % 30, n / 10, n % 10, chatter(n))
    });
    log.lines(
        "#14 ERROR: process \"/bin/sh -c pnpm install --frozen-lockfile\" did not complete successfully: exit code: 1\n------\n\
         \x20> [build 4/7] RUN pnpm install --frozen-lockfile:\n0.812 ERR_PNPM_OUTDATED_LOCKFILE  Cannot install with \"frozen-lockfile\" because pnpm-lock.yaml is not up to date\n------\n\
         ERROR: failed to solve: process \"/bin/sh -c pnpm install --frozen-lockfile\" did not complete successfully: exit code: 1",
    );
    let decisive: &[&str] = &["ERR_PNPM_OUTDATED_LOCKFILE", "[build 4/7] RUN pnpm install"];
    add(
        "buildkit",
        log.failed("exit code 1"),
        decisive,
        "commit the lock file",
    );

    let mut log = script(false);
    log.command("./gradlew build");
    log.many(1_900, |n| {
        format!("> Task :module{n}:compileJava UP-TO-DATE")
    });
    log.lines(
        "\nFAILURE: Build failed with an exception.\n\n* What went wrong:\nExecution failed for task ':app:test'.\n\
         > There were failing tests. See the report at: file:///builds/platform/app/build/reports/tests/test/index.html\n\n\
         * Try:\n> Run with --stacktrace option to get the stack trace.\n\nBUILD FAILED in 2m 3s",
    );
    let decisive: &[&str] = &[
        "Execution failed for task ':app:test'",
        "There were failing tests",
    ];
    add(
        "gradle",
        log.failed("exit code 1"),
        decisive,
        "`./gradlew build` ended",
    );

    let mut log = script(true);
    log.command("helm upgrade --install app ./chart --wait");
    log.many(2_020, chatter);
    log.line("Error: UPGRADE FAILED: context deadline exceeded");
    let decisive: &[&str] = &["UPGRADE FAILED: context deadline exceeded"];
    add(
        "helm",
        log.failed("exit code 1"),
        decisive,
        "ended with exit code 1",
    );

    let mut log = script(false);
    log.command("git push origin HEAD:main");
    log.lines(
        "remote: GitLab: You are not allowed to push code to protected branches on this project.\n\
         To https://git.example.com/platform/app.git\n ! [remote rejected] HEAD -> main (pre-receive hook declined)\n\
         error: failed to push some refs to 'https://git.example.com/platform/app.git'",
    );
    let decisive: &[&str] = &[
        "not allowed to push code to protected branches",
        "pre-receive hook declined",
    ];
    add(
        "push",
        log.failed("exit code 1"),
        decisive,
        "ended with exit code 1",
    );
    cases
}

#[allow(clippy::too_many_lines, reason = "a list of texts")]
fn tools() -> Vec<Case> {
    let mut cases = Vec::new();
    let mut add = |name, log, decisive, says| {
        let failure = "script_failure";
        cases.push(Case {
            name,
            log,
            failure,
            decisive,
            says,
        });
    };

    let mut log = script(true);
    pip_noise(&mut log, 400);
    log.command("pytest -v");
    log.many(2_400, |n| {
        format!("tests/test_orders.py::test_case_{n} PASSED [{:3}%]", n / 25)
    });
    log.lines(
        "tests/test_prices.py::test_error_handling PASSED [ 97%]\n\
         tests/test_prices.py::test_discount FAILED [ 98%]\n\
         =================================== FAILURES ===================================\n\
         _________________________________ test_discount _________________________________\n\
         \n    def test_discount():\n>       assert discount(100, 15) == 85\n\
         E       assert 115 == 85\nE        +  where 115 = discount(100, 15)\n\
         \ntests/test_prices.py:41: AssertionError\n\
         ----------------------------- Captured stderr call -----------------------------",
    );
    log.many(600, |n| {
        format!("DEBUG connection {n} to db timed out, trying again")
    });
    log.lines(
        "=========================== short test summary info ============================\n\
         FAILED tests/test_prices.py::test_discount - assert 115 == 85\n\
         ================== 1 failed, 2401 passed, 3 warnings in 81.20s ==================",
    );
    let decisive: &[&str] = &[
        "assert 115 == 85",
        "FAILED tests/test_prices.py::test_discount",
        "$ pytest -v",
    ];
    add(
        "pytest",
        log.failed("exit code 1"),
        decisive,
        "A test failed",
    );

    let mut log = script(false);
    log.command("npm ci");
    log.many(900, |n| {
        format!("npm warn deprecated example-{n}@1.0.{n}: no longer supported")
    });
    log.command("npm run build");
    log.many(1_500, |n| {
        format!("[{n}/1500] \x1b[2Ksrc/pages/page-{n}.tsx")
    });
    log.lines(
        "src/lib/cart.ts:18:7 - error TS2322: Type 'string' is not assignable to type 'number'.\n\
         \n18       total: price.toFixed(2),\n         ~~~~~\n\nFound 1 error in src/lib/cart.ts:18",
    );
    let decisive: &[&str] = &["error TS2322: Type 'string'", "$ npm run build"];
    add(
        "typescript",
        log.failed("exit code 2"),
        decisive,
        "`npm run build` ended with exit code 2",
    );

    let mut log = script(true);
    log.command("cargo build --release");
    log.many(1_100, |n| {
        format!("\x1b[1m\x1b[32m   Compiling\x1b[0m example-{n} v0.{n}.0")
    });
    log.many(1_200, |n| format!("warning: unused variable: `value_{n}`"));
    log.lines(
        "\x1b[1m\x1b[38;5;9merror[E0308]\x1b[0m: mismatched types\n  --> src/main.rs:12:18\n   |\n\
         12 |     let id: u64 = name;\n   |             ---   ^^^^ expected `u64`, found `String`",
    );
    log.many(700, |n| format!("warning: field `field_{n}` is never read"));
    log.line("error: could not compile `example` (bin \"example\") due to 1 previous error; 1900 warnings emitted");
    let decisive: &[&str] = &[
        "error[E0308]: mismatched types",
        "src/main.rs:12:18",
        "could not compile",
    ];
    add(
        "rust",
        log.failed("exit code 101"),
        decisive,
        "`cargo build --release` ended with exit code 101",
    );

    let mut log = script(false);
    log.command("mvn --batch-mode verify");
    log.many(3_000, |n| format!("[INFO] Downloaded from internal: https://maven.example.com/org/example/lib-{n}.jar (12 kB at 1.1 MB/s)"));
    log.lines(
        "[INFO] BUILD FAILURE\n[INFO] Total time:  03:12 min\n\
         [ERROR] /builds/platform/app/src/main/java/com/example/Order.java:[27,13] cannot find symbol\n\
         [ERROR]   symbol:   method getTotal()\n[ERROR] -> [Help 1]",
    );
    let decisive: &[&str] = &["Order.java:[27,13] cannot find symbol", "method getTotal()"];
    add(
        "maven",
        log.failed("exit code 1"),
        decisive,
        "ended with exit code 1",
    );

    let mut log = script(true);
    log.command("pip install example-sdk==2.4.0");
    let retry = "after connection broken by 'NewConnectionError('<HTTPSConnection object>: Failed to establish a new connection: [Errno -3] Temporary failure in name resolution')': /simple/example-sdk/";
    log.many(5, |n| {
        format!(
            "WARNING: Retrying (Retry(total={}, connect=None)) {retry}",
            4 - n
        )
    });
    log.lines(
        "ERROR: Could not find a version that satisfies the requirement example-sdk==2.4.0 (from versions: none)\n\
         ERROR: No matching distribution found for example-sdk==2.4.0",
    );
    let decisive: &[&str] = &[
        "Temporary failure in name resolution",
        "No matching distribution found for example-sdk==2.4.0",
    ];
    add(
        "pip without internet",
        log.failed("exit code 1"),
        decisive,
        "Runners often have no internet",
    );

    let mut log = script(false);
    log.command("pip install --index-url https://pypi.example.com/simple example-sdk==2.4.0");
    log.lines(
        "Looking in indexes: https://pypi.example.com/simple\n\
         ERROR: Could not find a version that satisfies the requirement example-sdk==2.4.0 (from versions: 2.3.0, 2.3.1)\n\
         ERROR: No matching distribution found for example-sdk==2.4.0",
    );
    let decisive: &[&str] = &["from versions: 2.3.0, 2.3.1"];
    add(
        "pip version missing",
        log.failed("exit code 1"),
        decisive,
        "no `example-sdk==2.4.0` that fits",
    );

    let mut log = script(true);
    log.command("npm ci");
    log.lines(
        "npm error code E404\nnpm error 404 Not Found - GET https://npm.example.com/@platform%2fui\n\
         npm error 404\nnpm error 404  '@platform/ui@^3.0.0' is not in this registry.\n\
         npm error A complete log of this run can be found in: /root/.npm/_logs/debug-0.log",
    );
    let decisive: &[&str] = &["'@platform/ui@^3.0.0' is not in this registry"];
    add(
        "npm package missing",
        log.failed("exit code 1"),
        decisive,
        "npm registry has no `@platform/ui@^3.0.0`",
    );

    let mut log = script(false);
    log.command("git clone https://git.example.com/platform/ci-modules.git");
    log.lines(
        "Cloning into 'ci-modules'...\n\
         fatal: unable to access 'https://git.example.com/platform/ci-modules.git/': SSL certificate problem: unable to get local issuer certificate",
    );
    let decisive: &[&str] = &["SSL certificate problem"];
    add(
        "certificate",
        log.failed("exit code 128"),
        decisive,
        "certificate authority of your company",
    );

    let mut log = script(true);
    log.command("docker push registry.example.com/platform/app:1.4.0");
    log.many(2_200, |n| {
        format!("0123456789ab: Pushing [====>      ]  {n}kB/2.2MB")
    });
    log.line("denied: requested access to the resource is denied");
    let decisive: &[&str] = &["denied: requested access to the resource is denied"];
    add(
        "registry login",
        log.failed("exit code 1"),
        decisive,
        "refuses the login of this job",
    );

    let mut log = script(false);
    log.command("npm test");
    log.many(2_600, |n| {
        format!("PASS src/components/component-{n}.test.tsx ({n} ms)")
    });
    log.lines(
        "<--- Last few GCs --->\n\
         FATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory\n\
         ----- Native stack trace -----\n 1: 0xb7c5a4 node::Abort()\nAborted (core dumped)",
    );
    let decisive: &[&str] = &["JavaScript heap out of memory"];
    add(
        "memory of node",
        log.failed("exit code 134"),
        decisive,
        "ran out of memory",
    );

    let mut log = script(true);
    log.command("python train.py");
    log.many(300, |n| format!("step {n} loss 0.{n:03}"));
    let decisive: &[&str] = &["exit code 137", "$ python train.py", "step 299 loss"];
    add(
        "killed",
        log.failed("exit code 137"),
        decisive,
        "ran out of memory",
    );

    let mut log = script(false);
    log.command("./deploy.sh # collapsed multi-line command");
    log.line("/scripts-12-34/step_script: line 157: DEPLOY_TOKEN: unbound variable");
    let decisive: &[&str] = &["DEPLOY_TOKEN: unbound variable"];
    add(
        "variable",
        log.failed("exit code 1"),
        decisive,
        "variable `DEPLOY_TOKEN` is not set",
    );

    let mut log = script(true);
    log.command("python -m build");
    log.many(500, |n| {
        format!("copying src/example/module_{n}.py -> build/lib/example")
    });
    log.command("twine upload --repository gitlab dist/*");
    log.lines(
        "Uploading distributions to https://git.example.com/api/v4/projects/7/packages/pypi\n\
         Uploading example_sdk-1.4.0-py3-none-any.whl\n\
         25l\r  0% ----------- 0.0/42.1 kB\r100% ----------- 42.1/42.1 kB\n\
         ERROR    HTTPError: 400 Bad Request from https://git.example.com/api/v4/projects/7/packages/pypi\n\
         \x20        Validation failed: File name has already been taken",
    );
    let decisive: &[&str] = &[
        "HTTPError: 400 Bad Request",
        "File name has already been taken",
    ];
    add(
        "version exists",
        log.failed("exit code 1"),
        decisive,
        "already published",
    );

    let mut log = script(false);
    log.command("poetry run python -m app");
    log.lines(
        "Traceback (most recent call last):\n  File \"/usr/lib/python3.12/runpy.py\", line 198, in _run_module_as_main\n\
         \x20   return _run_code(code, main_globals, None,\n  File \"/builds/platform/app/app/__main__.py\", line 3, in <module>\n\
         \x20   import example_client\nModuleNotFoundError: No module named 'example_client'",
    );
    let decisive: &[&str] = &[
        "Traceback (most recent call last)",
        "app/__main__.py",
        "No module named 'example_client'",
    ];
    add(
        "module missing",
        log.failed("exit code 1"),
        decisive,
        "module `example_client` is not installed",
    );

    let mut log = script(true);
    log.command("make lint");
    log.line("/bin/sh: ruff: not found");
    log.line("make: *** [Makefile:12: lint] Error 127");
    let decisive: &[&str] = &["ruff: not found"];
    add(
        "program missing",
        log.failed("exit code 2"),
        decisive,
        "program `ruff` is not in the image",
    );

    let mut log = script(false);
    log.command("terraform apply -auto-approve plan.out");
    log.many(2_500, |n| {
        format!("module.app.example_item.this[{n}]: Refreshing state... [id=item-{n}]")
    });
    log.lines(
        "╷\n│ Error: creating item: the name \"app\" is taken\n│ \n│   with module.app.example_item.this[7],\n╵",
    );
    log.end_section("step_script")
        .section("after_script", "Running after_script");
    log.command("cat debug.log");
    log.many(400, |n| format!("error: old problem {n} of another run"));
    let decisive: &[&str] = &["the name \"app\" is taken", "$ terraform apply"];
    add(
        "error before after_script",
        log.failed("exit code 1"),
        decisive,
        "`terraform apply -auto-approve plan.out` ended",
    );

    cases
}

fn runners() -> Vec<Case> {
    let mut cases = Vec::new();
    let mut add = |name, log, failure, decisive, says| {
        cases.push(Case {
            name,
            log,
            failure,
            decisive,
            says,
        });
    };
    let pull = |image: &str, why: &str| {
        let mut log = Log::new(true);
        log.section("prepare_executor", "Preparing the \"docker\" executor");
        log.line(&format!("Using Docker executor with image {image} ..."));
        log.line(&format!("Pulling docker image {image} ..."));
        log.line(&format!(
            "\x1b[0;33mWARNING: Failed to pull image with policy \"always\": {why} (manager.go:250:15s)\x1b[0;m"
        ));
        log.end_section("prepare_executor");
        log.line(&format!(
            "\x1b[31;1mERROR: Job failed: failed to pull image \"{image}\" with specified policies [always]: {why} (manager.go:250:15s)\x1b[0;m"
        ));
        std::mem::take(&mut log.text)
    };
    let log = pull(
        "python:3.12",
        "Error response from daemon: Get \"https://registry-1.docker.io/v2/\": dial tcp: lookup registry-1.docker.io: i/o timeout",
    );
    let decisive: &[&str] = &[
        "failed to pull image \"python:3.12\"",
        "lookup registry-1.docker.io",
    ];
    add(
        "image without a registry",
        log,
        "runner_system_failure",
        decisive,
        "cannot reach Docker Hub",
    );

    let log = pull(
        "registry.example.com/platform/python:3.13",
        "Error response from daemon: manifest for registry.example.com/platform/python:3.13 not found: manifest unknown",
    );
    let decisive: &[&str] = &["manifest unknown"];
    add(
        "image tag missing",
        log,
        "script_failure",
        decisive,
        "no such image or tag",
    );

    let mut log = script(true);
    log.command("pytest tests/integration");
    log.many(2_300, |n| format!("waiting for service, attempt {n}"));
    let log = log.failed("execution took longer than 1h0m0s seconds");
    let decisive: &[&str] = &[
        "execution took longer than 1h0m0s",
        "attempt 2299",
        "$ pytest tests/integration",
    ];
    add(
        "timeout",
        log,
        "job_execution_timeout",
        decisive,
        "limit of 1h0m0s",
    );

    let decisive: &[&str] = &[];
    let says = "No runner has the tags `gpu`";
    add(
        "no runner",
        String::new(),
        "stuck_pending_no_matching_runners",
        decisive,
        says,
    );
    cases
}
