//! What GitLab's keywords mean, in a sentence or two for somebody who meets them for the first
//! time, with the address of the full description.

const DOCS: &str = "https://docs.gitlab.com/ci/yaml/";

/// What follows a keyword, which decides what is inserted behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    Value,
    List,
    Keys,
}

#[derive(Debug, Clone, Copy)]
pub struct Keyword {
    /// Where it may stand: the keywords above it, joined by dots. Lists do not count, and `*`
    /// is a name somebody chose.
    pub scope: &'static str,
    pub name: &'static str,
    pub takes: Takes,
    pub about: &'static str,
    anchor: &'static str,
}

impl Keyword {
    pub fn link(&self) -> String {
        if !self.anchor.is_empty() {
            return format!("{DOCS}#{}", self.anchor);
        }
        let above = self
            .scope
            .split('.')
            .filter(|part| *part != "job" && *part != "*");
        let anchor: String = above.chain([self.name]).collect();
        format!("{DOCS}#{anchor}")
    }
}

const fn k(
    scope: &'static str,
    name: &'static str,
    takes: Takes,
    about: &'static str,
    anchor: &'static str,
) -> Keyword {
    Keyword {
        scope,
        name,
        takes,
        about,
        anchor,
    }
}

use Takes::{Keys, List, Value};

#[rustfmt::skip]
pub const KEYWORDS: &[Keyword] = &[
    k("", "include", List, "Brings in configuration from other files: from this repository, from other projects, or as a component. Everything ends up in one pipeline; where two files say something about the same key, the file that includes wins.", ""),
    k("", "stages", List, "The steps of the pipeline in order. Jobs of one stage run side by side, and the next stage starts when all of them succeeded. Without this list the stages are `build`, `test` and `deploy`.", ""),
    k("", "variables", Keys, "Variables for all jobs. A job can set its own value for the same name, and a variable set in the GitLab settings wins over both.", "default-variables"),
    k("", "default", Keys, "Values every job gets unless it says something else, such as a common image.", ""),
    k("", "workflow", Keys, "Decides whether a pipeline is created at all, for example only for merge requests.", ""),
    k("", "spec", Keys, "The header of a reusable file: it declares the inputs whoever includes the file can set. It ends with a line of three dashes.", ""),

    k("job", "script", List, "The commands the job runs, one after the other. The job fails as soon as one of them fails.", ""),
    k("job", "stage", Value, "The step of the pipeline this job belongs to. Without it, the job runs in `test`.", ""),
    k("job", "extends", Value, "Takes everything from another job or template and lays this job over it. Mappings such as `variables` are merged, lists such as `script` are replaced as a whole.", ""),
    k("job", "image", Value, "The container image the job runs in.", ""),
    k("job", "rules", List, "Decides whether the job runs. The rules are read from top to bottom and the first one that matches counts; if none does, the job is left out.", ""),
    k("job", "needs", List, "Starts the job as soon as the jobs named here are done, without waiting for the whole stage before it. Their artifacts are downloaded too.", ""),
    k("job", "variables", Keys, "Variables for this job only. They win over those at the top of the file.", "job-variables"),
    k("job", "before_script", List, "Commands that run before `script`, in the same shell. Often used to prepare the environment.", ""),
    k("job", "after_script", List, "Commands that run after the job, also when it failed. They start in a new shell, so variables exported in `script` are gone.", ""),
    k("job", "artifacts", Keys, "Files the job leaves behind: later jobs get them, and they can be downloaded in GitLab.", ""),
    k("job", "cache", Keys, "Files kept between runs to save time, such as downloaded packages. A cache may be missing, so a job must work without it; for results use `artifacts`.", ""),
    k("job", "dependencies", List, "The jobs whose artifacts this job downloads. An empty list downloads none. With `needs`, say it there instead.", ""),
    k("job", "tags", List, "Chooses a runner: only one that has all these tags takes the job.", ""),
    k("job", "services", List, "Containers that run beside the job, such as a database for tests.", ""),
    k("job", "environment", Value, "The place this job deploys to. GitLab then shows what is deployed where.", ""),
    k("job", "when", Value, "When the job runs, for example only by hand or only after a failure.", ""),
    k("job", "allow_failure", Value, "The pipeline goes on even if this job fails; it is shown with a warning.", ""),
    k("job", "parallel", Value, "Runs the job several times at once, as a number of copies or once for every combination of a matrix.", ""),
    k("job", "trigger", Value, "Starts another pipeline, in another project or from a file in this one. Such a job has no `script`.", ""),
    k("job", "retry", Value, "How often a failed job is tried again, at most twice.", ""),
    k("job", "timeout", Value, "How long the job may take, such as `30 minutes`.", ""),
    k("job", "interruptible", Value, "Whether the job may be stopped when a newer pipeline makes it pointless.", ""),
    k("job", "resource_group", Value, "Jobs with the same name here never run at the same time, not even in different pipelines. Meant for deployments.", ""),
    k("job", "coverage", Value, "A regular expression that finds the test coverage in the output of the job.", ""),
    k("job", "release", Keys, "Creates a release in GitLab when the job succeeded.", ""),
    k("job", "inherit", Keys, "Which of the defaults and global variables this job takes over.", ""),
    k("job", "pages", Keys, "Publishes the result of the job as a website with GitLab Pages.", ""),
    k("job", "secrets", Keys, "Secrets the job fetches from a vault when it starts.", ""),
    k("job", "id_tokens", Keys, "Short-lived tokens that prove to another service which job is asking.", ""),
    k("job", "identity", Value, "Signs in to a cloud service without a stored key.", ""),
    k("job", "hooks", Keys, "Commands to run at certain points of the job, such as before the sources are fetched.", ""),
    k("job", "run", List, "A list of steps the runner executes, in place of `script`.", ""),
    k("job", "inputs", Keys, "Values that can be changed when the job is started by hand.", ""),
    k("job", "start_in", Value, "How long to wait before the job starts. Needs `when: delayed`.", ""),
    k("job", "manual_confirmation", Value, "A question GitLab asks before the job is started by hand.", ""),
    k("job", "description", Value, "A short text about what the job is for.", ""),
    k("job", "dast_configuration", Keys, "Profiles for a security scan of a running website.", ""),
    k("job", "only", List, "The older way to say when a job runs. `rules` can do more and replaces it.", "job-keywords"),
    k("job", "except", List, "The older way to say when a job does not run. `rules` can do more and replaces it.", "job-keywords"),

    k("job.artifacts", "paths", List, "The files and folders to keep, relative to the project.", ""),
    k("job.artifacts", "exclude", List, "Files to leave out although `paths` covers them.", ""),
    k("job.artifacts", "expire_in", Value, "How long GitLab keeps the files, such as `1 week`.", ""),
    k("job.artifacts", "reports", Keys, "Results GitLab understands and shows, such as test reports.", ""),
    k("job.artifacts", "when", Value, "Whether to keep the files after success, after failure or always.", ""),
    k("job.artifacts", "name", Value, "The name of the archive when somebody downloads it.", ""),
    k("job.artifacts", "expose_as", Value, "Shows the files in the merge request under this name.", ""),
    k("job.artifacts", "untracked", Value, "Also keeps all files Git does not know.", ""),
    k("job.artifacts", "access", Value, "Who may download the files.", ""),
    k("job.artifacts", "public", Value, "Whether everybody may download the files in a public project. `access` says it more precisely.", ""),
    k("job.artifacts.reports", "junit", Value, "Test results as JUnit XML. GitLab shows them in the merge request.", "artifactsreports"),
    k("job.artifacts.reports", "dotenv", Value, "A file of `NAME=value` lines whose variables later jobs get.", "artifactsreports"),
    k("job.artifacts.reports", "coverage_report", Keys, "Test coverage, shown line by line in the merge request.", "artifactsreports"),
    k("job.artifacts.reports", "codequality", Value, "Findings about code quality, shown in the merge request.", "artifactsreports"),
    k("job.artifacts.reports", "terraform", Value, "A Terraform plan, summed up in the merge request.", "artifactsreports"),
    k("job.artifacts.reports", "cyclonedx", List, "Lists of the parts a program is made of, in the CycloneDX format.", "artifactsreports"),
    k("job.artifacts.reports", "sast", Value, "Findings of a scan of the source code.", "artifactsreports"),
    k("job.artifacts.reports", "secret_detection", Value, "Credentials a scan found in the source code.", "artifactsreports"),
    k("job.artifacts.reports", "dependency_scanning", Value, "Known holes in the packages that are used.", "artifactsreports"),
    k("job.artifacts.reports", "container_scanning", Value, "Known holes in a container image.", "artifactsreports"),
    k("job.artifacts.reports", "metrics", Value, "Numbers to compare between the branch and its target.", "artifactsreports"),
    k("job.artifacts.reports.coverage_report", "coverage_format", Value, "The format of the report: `cobertura` or `jacoco`.", "artifactsreports"),
    k("job.artifacts.reports.coverage_report", "path", Value, "Where the report is.", "artifactsreports"),

    k("job.cache", "key", Value, "Jobs with the same key share a cache. Use a variable for one cache per branch, or files such as a lock file for one per content.", ""),
    k("job.cache", "paths", List, "The files and folders to keep.", ""),
    k("job.cache", "policy", Value, "Whether the job only reads the cache, only writes it, or both.", ""),
    k("job.cache", "untracked", Value, "Also keeps all files Git does not know.", ""),
    k("job.cache", "unprotect", Value, "Shares the cache between protected and other branches.", ""),
    k("job.cache", "when", Value, "Whether to save the cache after success, after failure or always.", ""),
    k("job.cache", "fallback_keys", List, "Keys to try when there is no cache for `key`.", ""),
    k("job.cache.key", "files", List, "A new cache is made whenever one of these files changes, such as a lock file.", ""),
    k("job.cache.key", "prefix", Value, "Put in front of the key made from `files`.", ""),

    k("job.rules", "if", Value, "A condition on variables, such as `$CI_COMMIT_BRANCH == $CI_DEFAULT_BRANCH`.", ""),
    k("job.rules", "changes", List, "Matches if one of these files changed.", ""),
    k("job.rules", "exists", List, "Matches if one of these files is in the repository.", ""),
    k("job.rules", "when", Value, "What happens if the rule matches. `never` leaves the job out.", ""),
    k("job.rules", "variables", Keys, "Variables the job gets if the rule matches.", ""),
    k("job.rules", "allow_failure", Value, "Whether the job may fail if the rule matches.", ""),
    k("job.rules", "needs", List, "The jobs to wait for if the rule matches, in place of `needs` of the job.", ""),
    k("job.rules", "interruptible", Value, "Whether the job may be stopped if the rule matches.", ""),
    k("job.rules", "start_in", Value, "How long to wait. Needs `when: delayed`.", "start_in"),
    k("job.rules.changes", "paths", List, "The files to look at.", ""),
    k("job.rules.changes", "compare_to", Value, "The branch, tag or commit to compare with.", ""),
    k("job.rules.exists", "paths", List, "The files to look for.", ""),
    k("job.rules.exists", "project", Value, "The project to look in.", ""),

    k("job.needs", "job", Value, "The name of the job to wait for.", "needs"),
    k("job.needs", "artifacts", Value, "Whether to download its artifacts. They are unless this is `false`.", ""),
    k("job.needs", "optional", Value, "Goes on without the job if its rules left it out of the pipeline. Without this, the pipeline cannot be created.", ""),
    k("job.needs", "project", Value, "Takes the artifacts from the latest successful pipeline of another project.", ""),
    k("job.needs", "ref", Value, "The branch in the other project.", "needsproject"),
    k("job.needs", "pipeline", Value, "Takes the artifacts from another pipeline, such as the parent of this one.", ""),
    k("job.needs", "parallel", Keys, "Which copies of a job with a matrix to wait for.", "needsparallelmatrix"),

    k("job.image", "name", Value, "The full name of the image.", ""),
    k("job.image", "entrypoint", List, "The program the container starts with. An empty text `[\"\"]` switches off the one of the image.", ""),
    k("job.image", "pull_policy", Value, "When the runner downloads the image again.", ""),
    k("job.image", "docker", Keys, "Options for runners that use Docker, such as `platform` and `user`.", ""),
    k("job.image", "kubernetes", Keys, "Options for runners that use Kubernetes.", ""),
    k("job.image.docker", "platform", Value, "The architecture of the image, such as `linux/arm64`.", "imagedocker"),
    k("job.image.docker", "user", Value, "The user the container runs as.", "imagedocker"),
    k("job.services", "name", Value, "The full name of the image.", ""),
    k("job.services", "alias", Value, "The host name under which the job reaches the service.", ""),
    k("job.services", "entrypoint", List, "The program the container starts with.", ""),
    k("job.services", "command", List, "What the container is started with.", ""),
    k("job.services", "variables", Keys, "Variables for the service only.", ""),
    k("job.services", "pull_policy", Value, "When the runner downloads the image again.", ""),

    k("job.environment", "name", Value, "The name of the environment, such as `production` or `review/$CI_COMMIT_REF_SLUG`.", ""),
    k("job.environment", "url", Value, "Where the deployed application can be opened.", ""),
    k("job.environment", "on_stop", Value, "The job that takes the environment down.", ""),
    k("job.environment", "action", Value, "What the job does with the environment. Without it, the job deploys.", ""),
    k("job.environment", "auto_stop_in", Value, "How long the environment stays up, such as `1 day`.", ""),
    k("job.environment", "deployment_tier", Value, "What kind of environment it is.", ""),
    k("job.environment", "kubernetes", Keys, "The cluster the environment is in.", ""),

    k("job.trigger", "project", Value, "The project whose pipeline to start.", ""),
    k("job.trigger", "branch", Value, "The branch in that project.", "triggerproject"),
    k("job.trigger", "include", List, "The file to start a child pipeline from.", ""),
    k("job.trigger", "strategy", Value, "Whether this job takes over the result of the pipeline it started.", ""),
    k("job.trigger", "forward", Keys, "Which variables the other pipeline gets.", ""),
    k("job.trigger", "inputs", Keys, "Values for the inputs of the other pipeline.", ""),
    k("job.trigger.forward", "yaml_variables", Value, "Passes on the variables written in the files.", "triggerforward"),
    k("job.trigger.forward", "pipeline_variables", Value, "Passes on the variables this pipeline was started with.", "triggerforward"),

    k("job.retry", "max", Value, "How often to try again: 0, 1 or 2.", "retry"),
    k("job.retry", "when", List, "Only for these kinds of failure.", ""),
    k("job.retry", "exit_codes", List, "Only for these exit codes.", ""),
    k("job.allow_failure", "exit_codes", List, "Only these exit codes are allowed.", ""),
    k("job.parallel", "matrix", List, "Lists of values. The job runs once for every combination and gets the values as variables.", ""),
    k("job.inherit", "default", Value, "Which defaults to take over: all, none, or a list.", ""),
    k("job.inherit", "variables", Value, "Which global variables to take over: all, none, or a list.", ""),
    k("job.hooks", "pre_get_sources_script", List, "Commands to run before the sources are fetched.", ""),
    k("job.pages", "publish", Value, "The folder that holds the website; `public` unless something else is written.", "pagespublish"),
    k("job.pages", "path_prefix", Value, "Publishes beside the main website under this path, for example for a preview.", "pagespath_prefix"),
    k("job.pages", "expire_in", Value, "How long the website stays up.", "pagesexpire_in"),
    k("job.id_tokens.*", "aud", Value, "The service the token is for.", "id_tokens"),
    k("job.secrets.*", "vault", Value, "Where the secret is in HashiCorp Vault.", ""),
    k("job.secrets.*", "file", Value, "Whether the variable holds the path of a file with the secret, or the secret itself.", ""),
    k("job.secrets.*", "token", Value, "The token from `id_tokens` to sign in with.", ""),
    k("job.release", "tag_name", Value, "The tag of the release. It is created if it does not exist.", ""),
    k("job.release", "name", Value, "The title of the release.", ""),
    k("job.release", "description", Value, "The text of the release, or a file that contains it.", ""),
    k("job.release", "ref", Value, "The commit or branch to tag.", ""),
    k("job.release", "tag_message", Value, "The message of a tag that is created.", ""),
    k("job.release", "milestones", List, "The milestones the release belongs to.", ""),
    k("job.release", "released_at", Value, "When it was released, if not now.", ""),
    k("job.release", "assets", Keys, "Links to show with the release.", "releaseassetslinks"),
    k("job.variables.*", "value", Value, "The value of the variable.", "variablesvalue"),
    k("job.variables.*", "expand", Value, "With `false`, a `$` in the value is kept as it is.", "variablesexpand"),

    k("variables.*", "value", Value, "The value of the variable.", ""),
    k("variables.*", "description", Value, "Shown when somebody starts a pipeline by hand, beside a field for the value.", ""),
    k("variables.*", "options", List, "The values to choose from when somebody starts a pipeline by hand.", ""),
    k("variables.*", "expand", Value, "With `false`, a `$` in the value is kept as it is.", ""),

    k("workflow", "rules", List, "The first rule that matches decides; if none does, there is no pipeline.", ""),
    k("workflow", "name", Value, "The name of the pipeline in the list.", ""),
    k("workflow", "auto_cancel", Keys, "When a running pipeline is stopped by itself.", "workflowauto_cancelon_new_commit"),
    k("workflow.auto_cancel", "on_new_commit", Value, "What to stop when a newer commit arrives.", ""),
    k("workflow.auto_cancel", "on_job_failure", Value, "Whether to stop everything as soon as one job failed.", ""),
    k("workflow.rules", "if", Value, "A condition on variables, such as `$CI_PIPELINE_SOURCE == \"merge_request_event\"`.", "workflowrules"),
    k("workflow.rules", "changes", List, "Matches if one of these files changed.", "workflowrules"),
    k("workflow.rules", "exists", List, "Matches if one of these files is in the repository.", "workflowrules"),
    k("workflow.rules", "when", Value, "`always` creates the pipeline, `never` does not.", "workflowrules"),
    k("workflow.rules", "variables", Keys, "Variables for the whole pipeline if the rule matches.", ""),
    k("workflow.rules", "auto_cancel", Keys, "When the pipeline is stopped by itself if the rule matches.", ""),

    k("include", "local", Value, "A file of the same repository, written from its top folder.", ""),
    k("include", "project", Value, "Another project on the same GitLab. Name the file with `file`, and with `ref` the branch or tag.", ""),
    k("include", "file", Value, "The file in the other project, written from its top folder. A list takes several.", "includeproject"),
    k("include", "ref", Value, "The branch, tag or commit of the other project. Without it, its default branch counts. A tag keeps your pipeline from changing when the other project does.", "includeproject"),
    k("include", "component", Value, "A component: a reusable piece with inputs, addressed as `server/project/name@version`.", ""),
    k("include", "inputs", Keys, "Values for the inputs the included file declares.", ""),
    k("include", "remote", Value, "A file from a web address that anybody can open.", ""),
    k("include", "template", Value, "A file that comes with GitLab.", ""),
    k("include", "rules", List, "Includes the file only if one of the rules matches.", ""),
    k("include", "integrity", Value, "The SHA-256 of a remote file, so that a changed one is refused.", ""),
    k("include.rules", "if", Value, "A condition on variables that are known before the pipeline exists.", "includerules"),
    k("include.rules", "exists", List, "Matches if one of these files is in the repository.", "includerules"),
    k("include.rules", "changes", List, "Matches if one of these files changed.", "includerules"),
    k("include.rules", "when", Value, "`never` leaves the file out.", "includerules"),

    k("spec", "inputs", Keys, "The values whoever includes this file can set. Used in the file as `$[[ inputs.name ]]`.", ""),
    k("spec", "component", List, "What the file wants to know about itself as a component, such as its version.", ""),
    k("spec", "include", List, "Takes the declaration of inputs from other files.", ""),
    k("spec", "description", Value, "A sentence about the component for the catalog.", ""),
    k("spec.inputs.*", "default", Value, "Used when no value is given. Without a default the input is required.", ""),
    k("spec.inputs.*", "description", Value, "What the input is for. Shown to whoever sets it.", ""),
    k("spec.inputs.*", "type", Value, "`string` unless something else is written.", ""),
    k("spec.inputs.*", "options", List, "The only values that are allowed.", ""),
    k("spec.inputs.*", "regex", Value, "A pattern the value must match.", ""),
    k("spec.inputs.*", "rules", List, "Other options and defaults, depending on other inputs.", ""),
];

/// Which keywords `default` takes; the rest of a job makes no sense for all of them at once.
const IN_DEFAULT: [&str; 13] = [
    "after_script",
    "artifacts",
    "before_script",
    "cache",
    "hooks",
    "id_tokens",
    "identity",
    "image",
    "interruptible",
    "retry",
    "services",
    "tags",
    "timeout",
];

/// The scope of a place, from the keys above it.
pub fn scope(path: &[String]) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for (depth, key) in path.iter().enumerate() {
        let above = parts.last().copied().unwrap_or("");
        let named = ["variables", "id_tokens", "secrets"].contains(&above)
            || (above == "inputs" && parts.first() == Some(&"spec"));
        let part = match key.as_str() {
            _ if named => "*",
            "include" if ["spec", "trigger"].contains(&above) => {
                parts.clear();
                "include"
            }
            "needs" if above == "rules" => {
                parts.pop();
                "needs"
            }
            "image" | "services" | "cache" if depth == 0 => {
                parts.push("job");
                key
            }
            "include" | "stages" | "variables" | "workflow" | "spec" if depth == 0 => key,
            // What is in `default` is written as in a job; only the choice is smaller.
            "default" if depth == 0 && path.len() == 1 => "default",
            _ if depth == 0 => "job",
            _ => key,
        };
        parts.push(part);
    }
    parts.join(".")
}

/// The keywords that may stand in `scope`.
pub fn keywords(scope: &str) -> impl Iterator<Item = &'static Keyword> + '_ {
    KEYWORDS.iter().filter(move |keyword| match scope {
        "default" => keyword.scope == "job" && IN_DEFAULT.contains(&keyword.name),
        scope => keyword.scope == scope,
    })
}

pub fn keyword(scope: &str, name: &str) -> Option<&'static Keyword> {
    keywords(scope).find(|keyword| keyword.name == name)
}

type Choice = (&'static str, &'static str);

const YES_NO: &[Choice] = &[("true", ""), ("false", "")];
const KEEP_WHEN: &[Choice] = &[
    (
        "on_success",
        "Only if the job succeeded. This is the usual case.",
    ),
    ("on_failure", "Only if the job failed."),
    ("always", "Whatever the result."),
];
const PULL: &[Choice] = &[
    ("always", "Asks the registry every time."),
    (
        "if-not-present",
        "Only if the runner does not have the image yet.",
    ),
    ("never", "Only uses what the runner has."),
];

/// The values a keyword knows, if there is a fixed choice.
#[expect(clippy::too_many_lines, reason = "it is a table")]
pub fn values(scope: &str, name: &str) -> &'static [Choice] {
    match (scope, name) {
        ("job.artifacts" | "job.cache", "when") => KEEP_WHEN,
        ("workflow.rules" | "include.rules", "when") => &[
            ("always", "The rule lets it through."),
            ("never", "The rule keeps it out."),
        ],
        ("job" | "job.rules", "when") => &[
            (
                "on_success",
                "Runs if everything before it succeeded. This is the usual case.",
            ),
            ("manual", "Waits until somebody starts it by hand."),
            ("always", "Runs whatever happened before."),
            ("on_failure", "Runs only if something before it failed."),
            ("delayed", "Starts after the time in `start_in`."),
            ("never", "Does not run."),
        ],
        ("job.retry", "when") => &[
            ("always", "Any failure."),
            (
                "runner_system_failure",
                "The runner had a problem, not the job.",
            ),
            (
                "stuck_or_timeout_failure",
                "The job got stuck or took too long.",
            ),
            ("script_failure", "A command failed."),
            ("api_failure", "The runner could not reach GitLab."),
            ("job_execution_timeout", "The job took longer than allowed."),
            ("unknown_failure", "The reason is not known."),
            ("data_integrity_failure", "Data was damaged on the way."),
        ],
        ("job.cache", "policy") => &[
            (
                "pull-push",
                "Reads the cache and saves it at the end. This is the usual case.",
            ),
            (
                "pull",
                "Only reads it, which is quicker for jobs that change nothing.",
            ),
            ("push", "Only writes it."),
        ],
        ("job.image" | "job.services", "pull_policy") => PULL,
        ("job.trigger", "strategy") => &[
            (
                "depend",
                "Waits for the other pipeline and takes over its result.",
            ),
            ("mirror", "Shows exactly the state of the other pipeline."),
        ],
        ("job.environment", "action") => &[
            ("start", "The job deploys. This is the usual case."),
            ("prepare", "The job only prepares; nothing is deployed."),
            ("verify", "The job only checks what is deployed."),
            ("access", "The job only uses the environment."),
            ("stop", "The job takes the environment down."),
        ],
        ("job.environment", "deployment_tier") => &[
            ("production", ""),
            ("staging", ""),
            ("testing", ""),
            ("development", ""),
            ("other", ""),
        ],
        ("job.artifacts", "access") => &[
            ("all", "Everybody who can see the pipeline."),
            ("developer", "Developers and above."),
            ("maintainer", "Maintainers and above."),
            ("none", "Nobody, except later jobs."),
        ],
        ("workflow.auto_cancel" | "workflow.rules.auto_cancel", "on_new_commit") => &[
            (
                "conservative",
                "The whole pipeline, as long as no job that must not be interrupted has started.",
            ),
            ("interruptible", "Only the jobs with `interruptible: true`."),
            ("none", "Nothing."),
        ],
        ("workflow.auto_cancel" | "workflow.rules.auto_cancel", "on_job_failure") => {
            &[("all", "Everything that still runs."), ("none", "Nothing.")]
        }
        ("spec.inputs.*", "type") => &[
            ("string", "Text. This is the usual case."),
            ("number", ""),
            ("boolean", "`true` or `false`."),
            ("array", "A list."),
        ],
        ("job.artifacts.reports.coverage_report", "coverage_format") => {
            &[("cobertura", ""), ("jacoco", "")]
        }
        ("spec", "component") => &[
            ("name", ""),
            ("sha", ""),
            ("version", ""),
            ("reference", ""),
        ],
        (
            "job"
            | "job.rules"
            | "job.artifacts"
            | "job.cache"
            | "job.needs"
            | "job.inherit"
            | "job.trigger.forward"
            | "job.secrets.*"
            | "variables.*"
            | "job.variables.*",
            "allow_failure" | "interruptible" | "untracked" | "unprotect" | "public" | "artifacts"
            | "optional" | "default" | "variables" | "yaml_variables" | "pipeline_variables"
            | "file" | "expand",
        ) => YES_NO,
        _ => &[],
    }
}

/// What `$CI_PIPELINE_SOURCE` can be.
pub const PIPELINE_SOURCES: &[Choice] = &[
    ("push", "Somebody pushed a branch or a tag."),
    (
        "merge_request_event",
        "A merge request was opened or changed.",
    ),
    ("schedule", "A schedule started it."),
    ("web", "Somebody started it by hand in GitLab."),
    ("api", "It was started through the API."),
    ("trigger", "It was started with a trigger token."),
    ("pipeline", "A pipeline of another project started it."),
    (
        "parent_pipeline",
        "It is the child of another pipeline in this project.",
    ),
    ("external", "Another CI service."),
    ("external_pull_request_event", "A pull request on GitHub."),
    ("chat", "A command in a chat."),
    ("webide", "The Web IDE."),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &[&str]) -> String {
        let path: Vec<_> = path.iter().map(|&key| key.to_owned()).collect();
        scope(&path)
    }

    #[test]
    fn a_place_knows_its_keywords() {
        let cases: [(&[&str], &str); 11] = [
            (&[], ""),
            (&["build"], "job"),
            (&["default"], "default"),
            (&["default", "cache"], "job.cache"),
            (&["cache"], "job.cache"),
            (&["build", "rules", "changes"], "job.rules.changes"),
            (&["build", "rules", "needs"], "job.needs"),
            (&["build", "trigger", "include"], "include"),
            (&["variables", "HOST"], "variables.*"),
            (&["build", "variables", "default"], "job.variables.*"),
            (&["spec", "inputs", "stage"], "spec.inputs.*"),
        ];
        for (path, expected) in cases {
            assert_eq!(at(path), expected, "{path:?}");
            assert!(keywords(expected).count() > 0, "{expected}");
        }
    }

    #[test]
    fn every_keyword_is_there_once_and_has_an_explanation() {
        let mut seen = std::collections::HashSet::new();
        for keyword in KEYWORDS {
            assert!(seen.insert((keyword.scope, keyword.name)), "{keyword:?}");
            assert!(keyword.about.ends_with('.'), "{keyword:?}");
        }
        assert_eq!(
            keyword("job", "script").unwrap().link(),
            "https://docs.gitlab.com/ci/yaml/#script"
        );
        assert_eq!(
            keyword("job.artifacts", "paths").unwrap().link(),
            "https://docs.gitlab.com/ci/yaml/#artifactspaths"
        );
    }
}
