//! The variables GitLab sets itself: what they mean, from when on they have a value, and in which
//! pipelines.

/// From when on a variable has its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    /// Before there is a pipeline: everywhere, `include` among it.
    Before,
    /// While the pipeline is put together: in `rules` and jobs.
    Created,
    /// Once a runner has the job: only in the job itself.
    Job,
}

use Phase::{Before, Created, Job};

impl Phase {
    pub fn describe(self) -> &'static str {
        match self {
            Before => {
                "Known before the pipeline exists, so it can be used everywhere, also in `include`."
            }
            Created => {
                "Known once the pipeline is created: in `rules` and in jobs, but not in `include`."
            }
            Job => "Known only while the job runs, so not in `rules`, `workflow` or `include`.",
        }
    }
}

/// What a variable is about. People look for one by this, not by the alphabet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Topic {
    Commit,
    Pipeline,
    MergeRequest,
    Project,
    Registry,
    Job,
    Environment,
    Server,
    User,
    Runner,
    Trigger,
    Other,
}

impl Topic {
    pub fn label(self) -> &'static str {
        match self {
            Self::Commit => "commit, branch and tag",
            Self::Pipeline => "pipeline",
            Self::MergeRequest => "merge request",
            Self::Project => "project",
            Self::Registry => "registry and images",
            Self::Job => "job",
            Self::Environment => "environment",
            Self::Server => "server",
            Self::User => "user",
            Self::Runner => "runner",
            Self::Trigger => "trigger",
            Self::Other => "other",
        }
    }
}

/// Name, from when on, meaning, and an example where one helps. Checked against GitLab's list for
/// version 19.8.
#[rustfmt::skip]
const PREDEFINED: &[(&str, Phase, &str, &str)] = &[
    ("CHAT_CHANNEL", Created, "The chat channel a ChatOps command came from.", ""),
    ("CHAT_INPUT", Created, "What was written behind a ChatOps command.", ""),
    ("CHAT_USER_ID", Created, "Who sent a ChatOps command.", ""),
    ("CI", Before, "Always `true` in a job. Scripts use it to notice that they run in a pipeline.", "true"),
    ("CI_API_GRAPHQL_URL", Before, "The address of the GraphQL API.", "https://git.example.com/api/graphql"),
    ("CI_API_V4_URL", Before, "The address of the GitLab API, version 4.", "https://git.example.com/api/v4"),
    ("CI_BUILDS_DIR", Job, "The folder on the runner all jobs work below.", "/builds"),
    ("CI_BUILD_NETWORK_NAME", Job, "The Docker network of the job.", ""),
    ("CI_COMMIT_AUTHOR", Before, "Who wrote the commit, as `Name <email>`.", "Alex Example <alex@example.com>"),
    ("CI_COMMIT_BEFORE_SHA", Before, "The commit the branch was on before the push.", ""),
    ("CI_COMMIT_BRANCH", Before, "The branch the pipeline runs for.", "feature/login"),
    ("CI_COMMIT_DEFAULT_BRANCH_BASE_SHA", Before, "The commit where the branch left the default branch. Not set on the default branch itself.", ""),
    ("CI_COMMIT_DESCRIPTION", Before, "The commit message without its first line.", ""),
    ("CI_COMMIT_MESSAGE", Before, "The whole commit message.", ""),
    ("CI_COMMIT_MESSAGE_IS_TRUNCATED", Before, "`true` if the commit message was too long and is cut off.", ""),
    ("CI_COMMIT_REF_NAME", Before, "The branch or tag the pipeline runs for.", "feature/login"),
    ("CI_COMMIT_REF_PROTECTED", Before, "`true` for a protected branch or tag.", "true"),
    ("CI_COMMIT_REF_SLUG", Before, "The branch or tag in a form that fits into addresses: lower case, at most 63 characters, and `-` for everything special.", "feature-login"),
    ("CI_COMMIT_SHA", Before, "The full id of the commit.", "1ecfd275763eff1d6b4844ea3168962458c9f27a"),
    ("CI_COMMIT_SHORT_SHA", Before, "The first eight characters of the commit id.", "1ecfd275"),
    ("CI_COMMIT_TAG", Before, "The tag. It is also the way to notice a pipeline for one.", "v1.4.2"),
    ("CI_COMMIT_TAG_MESSAGE", Before, "The message of the tag.", ""),
    ("CI_COMMIT_TAG_MESSAGE_IS_TRUNCATED", Before, "`true` if the message of the tag was too long and is cut off.", ""),
    ("CI_COMMIT_TIMESTAMP", Before, "When the commit was made.", "2026-01-31T16:47:55Z"),
    ("CI_COMMIT_TITLE", Before, "The first line of the commit message.", "Add a login page"),
    ("CI_COMMIT_USER_LOGIN", Before, "The user name of the commit author, if GitLab can tell it from a public profile.", ""),
    ("CI_CONCURRENT_ID", Job, "Tells apart jobs that run on one runner at the same time.", ""),
    ("CI_CONCURRENT_PROJECT_ID", Job, "Tells apart jobs of this project that run on one runner at the same time.", ""),
    ("CI_CONFIG_PATH", Before, "The file the pipeline is configured in, usually `.gitlab-ci.yml`.", ".gitlab-ci.yml"),
    ("CI_CONFIG_REF_URI", Created, "The file the pipeline starts with, with its server, project and branch.", "git.example.com/group/project//.gitlab-ci.yml@refs/heads/main"),
    ("CI_DEBUG_SERVICES", Created, "`true` if the output of service containers is logged.", ""),
    ("CI_DEBUG_TRACE", Created, "`true` if every step is logged. The log then shows the values of variables.", ""),
    ("CI_DEFAULT_BRANCH", Before, "The default branch of the project, often `main`.", "main"),
    ("CI_DEFAULT_BRANCH_SLUG", Before, "The default branch in a form that fits into addresses.", "main"),
    ("CI_DEPENDENCY_PROXY_DIRECT_GROUP_IMAGE_PREFIX", Before, "Put in front of an image to load it through the cache of the nearest group.", "git.example.com:443/group/subgroup/dependency_proxy/containers"),
    ("CI_DEPENDENCY_PROXY_GROUP_IMAGE_PREFIX", Before, "Put in front of an image to load it through the cache of the top group.", "git.example.com:443/group/dependency_proxy/containers"),
    ("CI_DEPENDENCY_PROXY_PASSWORD", Created, "The password for the image cache.", ""),
    ("CI_DEPENDENCY_PROXY_SERVER", Before, "The server to sign in to for the image cache.", "git.example.com:443"),
    ("CI_DEPENDENCY_PROXY_USER", Created, "The user for the image cache.", ""),
    ("CI_DEPLOY_FREEZE", Before, "`true` during a time in which nothing should be deployed.", ""),
    ("CI_DEPLOY_PASSWORD", Job, "The password of the project's deploy token, if it has one.", ""),
    ("CI_DEPLOY_USER", Job, "The user of the project's deploy token, if it has one.", ""),
    ("CI_DISPOSABLE_ENVIRONMENT", Created, "`true` if the job runs in an environment made for it alone.", ""),
    ("CI_ENVIRONMENT_ACTION", Created, "What the job does with its environment.", "start"),
    ("CI_ENVIRONMENT_ID", Created, "The number of the environment.", ""),
    ("CI_ENVIRONMENT_NAME", Created, "The environment of the job.", "review/feature-login"),
    ("CI_ENVIRONMENT_SLUG", Created, "The environment in a form that fits into addresses.", "review-feature-login-x4k2zt"),
    ("CI_ENVIRONMENT_TIER", Created, "What kind of environment it is.", "production"),
    ("CI_ENVIRONMENT_URL", Created, "The address of the environment.", "https://staging.example.com"),
    ("CI_EXTERNAL_PULL_REQUEST_IID", Before, "The number of the pull request.", ""),
    ("CI_EXTERNAL_PULL_REQUEST_SOURCE_BRANCH_NAME", Before, "The branch with the changes.", ""),
    ("CI_EXTERNAL_PULL_REQUEST_SOURCE_BRANCH_SHA", Before, "The last commit of the branch with the changes.", ""),
    ("CI_EXTERNAL_PULL_REQUEST_SOURCE_REPOSITORY", Before, "The repository the changes come from.", ""),
    ("CI_EXTERNAL_PULL_REQUEST_TARGET_BRANCH_NAME", Before, "The branch the changes go to.", ""),
    ("CI_EXTERNAL_PULL_REQUEST_TARGET_BRANCH_SHA", Before, "The last commit of the branch the changes go to.", ""),
    ("CI_EXTERNAL_PULL_REQUEST_TARGET_REPOSITORY", Before, "The repository the changes go to.", ""),
    ("CI_GITLAB_FIPS_MODE", Before, "`true` if this GitLab runs in FIPS mode, otherwise not set.", ""),
    ("CI_HAS_OPEN_REQUIREMENTS", Created, "`true` if the project has open requirements, otherwise not set.", ""),
    ("CI_JOB_GROUP_NAME", Created, "The common name of jobs that belong together through `parallel`.", "unit tests"),
    ("CI_JOB_ID", Job, "The number of the job in this GitLab.", "50"),
    ("CI_JOB_IMAGE", Job, "The image the job runs in.", "python:3.12"),
    ("CI_JOB_MANUAL", Created, "`true` if somebody started the job by hand.", ""),
    ("CI_JOB_NAME", Created, "The name of the job.", "unit tests: [3.12]"),
    ("CI_JOB_NAME_SLUG", Created, "The name of the job in a form that fits into addresses.", "unit-tests-3-12"),
    ("CI_JOB_RETRY_COUNT", Job, "How often the job was tried again in this pipeline.", "0"),
    ("CI_JOB_STAGE", Created, "The stage of the job.", "test"),
    ("CI_JOB_STARTED_AT", Job, "When the job started.", "2026-01-31T16:47:55Z"),
    ("CI_JOB_STARTED_AT_SLUG", Job, "When the job started, in a form that fits into image tags.", "2026-01-31t16-47-55z"),
    ("CI_JOB_STATUS", Job, "How the job went. For use in `after_script`.", "success"),
    ("CI_JOB_TAGS", Job, "The runner tags of the job, as a list in JSON.", "[\"docker\", \"linux\"]"),
    ("CI_JOB_TIMEOUT", Job, "How long the job may take, in seconds.", "3600"),
    ("CI_JOB_TOKEN", Job, "A token the job can use for the GitLab API and registries. It ends with the job.", ""),
    ("CI_JOB_URL", Job, "The page of the job in GitLab.", "https://git.example.com/group/project/-/jobs/50"),
    ("CI_KUBERNETES_ACTIVE", Before, "`true` if a cluster is connected.", ""),
    ("CI_MERGE_REQUEST_APPROVED", Before, "`true` when the merge request has its approvals.", "true"),
    ("CI_MERGE_REQUEST_ASSIGNEES", Before, "Who the merge request is assigned to.", ""),
    ("CI_MERGE_REQUEST_DESCRIPTION", Before, "The description of the merge request.", ""),
    ("CI_MERGE_REQUEST_DESCRIPTION_IS_TRUNCATED", Before, "`true` if the description was too long and is cut off.", ""),
    ("CI_MERGE_REQUEST_DIFF_BASE_SHA", Before, "The commit the changes are compared with.", ""),
    ("CI_MERGE_REQUEST_DIFF_ID", Before, "The version of the changes in the merge request.", ""),
    ("CI_MERGE_REQUEST_DRAFT", Before, "`true` for a draft.", "false"),
    ("CI_MERGE_REQUEST_EVENT_TYPE", Before, "`detached`, `merged_result` or `merge_train`.", "merged_result"),
    ("CI_MERGE_REQUEST_ID", Before, "The number of the merge request in this GitLab.", ""),
    ("CI_MERGE_REQUEST_IID", Before, "The number of the merge request in its project, as shown with `!`.", "12"),
    ("CI_MERGE_REQUEST_LABELS", Before, "The labels of the merge request.", "bug,backend"),
    ("CI_MERGE_REQUEST_MILESTONE", Before, "The milestone of the merge request.", ""),
    ("CI_MERGE_REQUEST_PIPELINE_BASE_SHA", Before, "The commit of the target branch the pipeline is based on. A comparison with it shows only the changes of the merge request.", ""),
    ("CI_MERGE_REQUEST_PROJECT_ID", Before, "The number of the project the merge request is in.", ""),
    ("CI_MERGE_REQUEST_PROJECT_PATH", Before, "The project the merge request is in.", "group/project"),
    ("CI_MERGE_REQUEST_PROJECT_URL", Before, "The page of the project the merge request is in.", ""),
    ("CI_MERGE_REQUEST_REF_PATH", Before, "The name Git finds the merge request by.", "refs/merge-requests/12/head"),
    ("CI_MERGE_REQUEST_SOURCE_BRANCH_NAME", Before, "The branch with the changes.", "feature/login"),
    ("CI_MERGE_REQUEST_SOURCE_BRANCH_PROTECTED", Before, "`true` if the branch with the changes is protected.", ""),
    ("CI_MERGE_REQUEST_SOURCE_BRANCH_SHA", Before, "The last commit of the branch with the changes.", ""),
    ("CI_MERGE_REQUEST_SOURCE_PROJECT_ID", Before, "The number of the project the changes come from.", ""),
    ("CI_MERGE_REQUEST_SOURCE_PROJECT_PATH", Before, "The project the changes come from, which can be a fork.", ""),
    ("CI_MERGE_REQUEST_SOURCE_PROJECT_URL", Before, "The page of the project the changes come from.", ""),
    ("CI_MERGE_REQUEST_SQUASH_ON_MERGE", Before, "`true` if the commits become one when the merge request is merged.", ""),
    ("CI_MERGE_REQUEST_TARGET_BRANCH_NAME", Before, "The branch the changes go to.", "main"),
    ("CI_MERGE_REQUEST_TARGET_BRANCH_PROTECTED", Before, "`true` if the branch the changes go to is protected.", ""),
    ("CI_MERGE_REQUEST_TARGET_BRANCH_SHA", Before, "The last commit of the branch the changes go to.", ""),
    ("CI_MERGE_REQUEST_TITLE", Before, "The title of the merge request.", "Draft: Add a login page"),
    ("CI_MERGE_REQUEST_TITLE_WITHOUT_DRAFT", Before, "The title of the merge request without `Draft:` in front.", "Add a login page"),
    ("CI_NODE_INDEX", Created, "Which copy this is, from 1, if the job uses `parallel`.", "1"),
    ("CI_NODE_TOTAL", Created, "How many copies of the job run.", "4"),
    ("CI_OPEN_MERGE_REQUESTS", Before, "Open merge requests from this branch. Used to avoid running two pipelines for one push.", "group/project!12"),
    ("CI_PAGES_DOMAIN", Before, "The domain websites of GitLab Pages are under.", "pages.example.com"),
    ("CI_PAGES_HOSTNAME", Job, "The host the website of this project is on.", "group.pages.example.com"),
    ("CI_PAGES_URL", Job, "The address of the website of this project.", "https://group.pages.example.com/project"),
    ("CI_PIPELINE_CREATED_AT", Job, "When the pipeline was created.", "2026-01-31T16:47:55Z"),
    ("CI_PIPELINE_ID", Job, "The number of the pipeline in this GitLab.", "1042"),
    ("CI_PIPELINE_IID", Created, "The number of the pipeline in this project. Handy as a build number.", "17"),
    ("CI_PIPELINE_NAME", Before, "The name from `workflow:name`.", ""),
    ("CI_PIPELINE_SCHEDULE_DESCRIPTION", Before, "The description of the schedule that started the pipeline.", ""),
    ("CI_PIPELINE_SOURCE", Before, "What started the pipeline, such as `push`, `merge_request_event` or `schedule`.", "push"),
    ("CI_PIPELINE_TRIGGERED", Created, "`true` if a trigger token started the pipeline.", ""),
    ("CI_PIPELINE_URL", Job, "The page of the pipeline in GitLab.", "https://git.example.com/group/project/-/pipelines/1042"),
    ("CI_PROJECT_CLASSIFICATION_LABEL", Before, "The label for external authorization of the project.", ""),
    ("CI_PROJECT_DESCRIPTION", Before, "The description of the project.", ""),
    ("CI_PROJECT_DIR", Job, "The folder the repository is in, where the job starts.", "/builds/group/project"),
    ("CI_PROJECT_ID", Before, "The number of the project in this GitLab.", "34"),
    ("CI_PROJECT_NAME", Before, "The last part of the project's address.", "project"),
    ("CI_PROJECT_NAMESPACE", Before, "The groups the project is in, such as `group/subgroup`.", "group/subgroup"),
    ("CI_PROJECT_NAMESPACE_ID", Before, "The number of the group the project is in.", ""),
    ("CI_PROJECT_NAMESPACE_SLUG", Before, "The groups the project is in, in a form that fits into addresses.", "group-subgroup"),
    ("CI_PROJECT_PATH", Before, "The project with its groups, such as `group/project`.", "group/subgroup/project"),
    ("CI_PROJECT_PATH_SLUG", Before, "The project with its groups in a form that fits into addresses.", "group-subgroup-project"),
    ("CI_PROJECT_REPOSITORY_LANGUAGES", Before, "The languages the project is written in.", "rust,typescript"),
    ("CI_PROJECT_ROOT_NAMESPACE", Before, "The top group of the project.", "group"),
    ("CI_PROJECT_ROOT_NAMESPACE_SLUG", Before, "The top group of the project in a form that fits into addresses.", ""),
    ("CI_PROJECT_TITLE", Before, "The name of the project as shown in GitLab.", "My Project"),
    ("CI_PROJECT_TOPICS", Before, "The topics of the project.", ""),
    ("CI_PROJECT_URL", Before, "The page of the project in GitLab.", "https://git.example.com/group/project"),
    ("CI_PROJECT_VISIBILITY", Before, "`private`, `internal` or `public`.", "private"),
    ("CI_REGISTRY", Before, "The address of GitLab's container registry.", "registry.example.com"),
    ("CI_REGISTRY_IMAGE", Before, "Where images of this project belong in the registry. Add a name and a tag to it.", "registry.example.com/group/project"),
    ("CI_REGISTRY_PASSWORD", Job, "The password for the registry. It ends with the job.", ""),
    ("CI_REGISTRY_USER", Job, "The user for the registry.", ""),
    ("CI_RELEASE_DESCRIPTION", Created, "The text of the release.", ""),
    ("CI_RELEASE_NAME", Created, "The name of the release.", "Version 1.4.2"),
    ("CI_REPOSITORY_URL", Job, "The address to clone the repository, with the token of the job in it.", ""),
    ("CI_RUNNER_DESCRIPTION", Job, "The description of the runner.", ""),
    ("CI_RUNNER_EXECUTABLE_ARCH", Job, "System and architecture of the runner.", "linux/amd64"),
    ("CI_RUNNER_ID", Job, "The number of the runner.", "8"),
    ("CI_RUNNER_REVISION", Job, "The commit the runner was built from.", ""),
    ("CI_RUNNER_SHORT_TOKEN", Job, "The first characters of the token of the runner, which tell runners apart.", ""),
    ("CI_RUNNER_TAGS", Job, "The tags of the runner.", "[\"docker\", \"linux\"]"),
    ("CI_RUNNER_VERSION", Job, "The version of the runner.", "18.1.0"),
    ("CI_SERVER", Job, "Always `yes` in a job.", ""),
    ("CI_SERVER_FQDN", Before, "The address of this GitLab with its port, without `https://`. Used in front of components.", "git.example.com:8443"),
    ("CI_SERVER_HOST", Before, "The address of this GitLab without protocol and port.", "git.example.com"),
    ("CI_SERVER_NAME", Before, "The name of the server that hands out the jobs.", ""),
    ("CI_SERVER_PORT", Before, "The port of this GitLab.", "8443"),
    ("CI_SERVER_PROTOCOL", Before, "`https` or `http`.", "https"),
    ("CI_SERVER_REVISION", Before, "The commit this GitLab was built from.", ""),
    ("CI_SERVER_SHELL_SSH_HOST", Before, "The address of this GitLab for Git over SSH.", ""),
    ("CI_SERVER_SHELL_SSH_PORT", Before, "The port for Git over SSH.", ""),
    ("CI_SERVER_TLS_CA_FILE", Created, "A file with the certificates to check this GitLab with.", ""),
    ("CI_SERVER_TLS_CERT_FILE", Created, "A file with the certificate the runner shows this GitLab.", ""),
    ("CI_SERVER_TLS_KEY_FILE", Created, "A file with the key that belongs to that certificate.", ""),
    ("CI_SERVER_URL", Before, "The full address of this GitLab, with protocol and port.", "https://git.example.com:8443"),
    ("CI_SERVER_VERSION", Before, "The version of this GitLab.", "18.1.0"),
    ("CI_SERVER_VERSION_MAJOR", Before, "The first number of the version of this GitLab.", "18"),
    ("CI_SERVER_VERSION_MINOR", Before, "The second number of the version of this GitLab.", "1"),
    ("CI_SERVER_VERSION_PATCH", Before, "The third number of the version of this GitLab.", "0"),
    ("CI_SHARED_ENVIRONMENT", Created, "`true` if jobs share the machine they run on, otherwise not set.", ""),
    ("CI_TEMPLATE_REGISTRY_HOST", Before, "The registry GitLab's own templates take their images from.", ""),
    ("CI_TRACEPARENT", Job, "The trace this job belongs to, as a `traceparent` header.", ""),
    ("CI_TRACESTATE", Job, "What GitLab adds to the trace, as a `tracestate` header.", ""),
    ("CI_TRIGGER_SHORT_TOKEN", Job, "The first characters of the trigger token that was used.", ""),
    ("CI_UPSTREAM_JOB_ID", Before, "The job of another pipeline that started this one.", ""),
    ("CI_UPSTREAM_PIPELINE_ID", Before, "The pipeline that started this one.", ""),
    ("CI_UPSTREAM_PROJECT_ID", Before, "The project of the pipeline that started this one.", ""),
    ("GITLAB_CI", Before, "Always `true` in a job on GitLab.", "true"),
    ("GITLAB_FEATURES", Before, "The licensed features of this GitLab.", ""),
    ("GITLAB_USER_EMAIL", Created, "The email address of whoever started the pipeline or the manual job.", "alex@example.com"),
    ("GITLAB_USER_ID", Created, "The number of whoever started the pipeline or the manual job.", ""),
    ("GITLAB_USER_LOGIN", Created, "The user name of whoever started the pipeline or the manual job.", "alex"),
    ("GITLAB_USER_NAME", Created, "The name of whoever started the pipeline or the manual job.", "Alex Example"),
    ("KUBECONFIG", Created, "The file with access to the clusters that share an agent with this project.", ""),
    ("TRIGGER_PAYLOAD", Created, "What a webhook sent, as a file.", ""),
    ("TRIGGER_REQUEST_BODY", Created, "What was sent as JSON to start the pipeline.", ""),
];

/// A variable GitLab sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Predefined {
    pub name: &'static str,
    pub phase: Phase,
    pub about: &'static str,
    pub example: &'static str,
}

impl Predefined {
    pub fn topic(&self) -> Topic {
        // The first that fits counts.
        const TOPICS: [(&str, Topic); 26] = [
            ("CI_MERGE_REQUEST_", Topic::MergeRequest),
            ("CI_OPEN_MERGE_REQUESTS", Topic::MergeRequest),
            ("CI_EXTERNAL_PULL_REQUEST_", Topic::MergeRequest),
            ("CI_COMMIT_", Topic::Commit),
            ("CI_DEFAULT_BRANCH", Topic::Commit),
            ("CI_RELEASE_", Topic::Commit),
            ("CI_PIPELINE_", Topic::Pipeline),
            ("CI_CONFIG_", Topic::Pipeline),
            ("CI_DEPLOY_FREEZE", Topic::Pipeline),
            ("CI_PROJECT_", Topic::Project),
            ("CI_PAGES_", Topic::Project),
            ("CI_REPOSITORY_URL", Topic::Project),
            ("CI_REGISTRY", Topic::Registry),
            ("CI_DEPENDENCY_PROXY_", Topic::Registry),
            ("CI_TEMPLATE_REGISTRY_HOST", Topic::Registry),
            ("CI_DEPLOY_", Topic::Registry),
            ("CI_JOB_", Topic::Job),
            ("CI_NODE_", Topic::Job),
            ("CI_ENVIRONMENT_", Topic::Environment),
            ("CI_SERVER", Topic::Server),
            ("CI_API_", Topic::Server),
            ("GITLAB_USER_", Topic::User),
            ("CI_RUNNER_", Topic::Runner),
            ("CI_UPSTREAM_", Topic::Trigger),
            ("CHAT_", Topic::Trigger),
            ("TRIGGER_", Topic::Trigger),
        ];
        let mut topics = TOPICS.iter();
        let found = topics.find(|(start, _)| self.name.starts_with(start));
        found.map_or(Topic::Other, |(_, topic)| *topic)
    }

    /// In which pipelines or jobs it is set, if not in all.
    pub fn only(&self) -> Option<&'static str> {
        const ONLY: [(&str, &str); 14] = [
            ("CI_MERGE_REQUEST_", "in pipelines for merge requests"),
            (
                "CI_EXTERNAL_PULL_REQUEST_",
                "in pipelines for pull requests of another service",
            ),
            (
                "CI_OPEN_MERGE_REQUESTS",
                "in pipelines for branches and merge requests, if there are open ones",
            ),
            (
                "CI_COMMIT_BRANCH",
                "in pipelines for branches, not in those for merge requests and tags",
            ),
            ("CI_COMMIT_TAG", "in pipelines for tags"),
            (
                "CI_RELEASE_",
                "in pipelines for tags that belong to a release",
            ),
            ("CI_ENVIRONMENT_", "in jobs with an `environment`"),
            (
                "CI_PIPELINE_SCHEDULE_DESCRIPTION",
                "in pipelines a schedule started",
            ),
            ("CI_DEPLOY_FREEZE", "during a deploy freeze"),
            ("CI_JOB_MANUAL", "in jobs that somebody starts by hand"),
            ("CI_UPSTREAM_", "in pipelines another pipeline started"),
            (
                "CI_TRIGGER_SHORT_TOKEN",
                "in pipelines a trigger token started",
            ),
            ("TRIGGER_", "in pipelines a trigger token started"),
            ("CHAT_", "in pipelines a chat command started"),
        ];
        let mut only = ONLY.iter();
        let found = only.find(|(start, _)| self.name.starts_with(start));
        found.map(|(_, only)| *only)
    }
}

pub fn all() -> impl Iterator<Item = Predefined> {
    let known = PREDEFINED.iter();
    known.map(|&(name, phase, about, example)| Predefined {
        name,
        phase,
        about,
        example,
    })
}

pub fn predefined(name: &str) -> Option<Predefined> {
    let place = PREDEFINED.binary_search_by_key(&name, |entry| entry.0);
    all().nth(place.ok()?)
}

pub const DOCS: &str = "https://docs.gitlab.com/ci/variables/predefined_variables/";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_can_be_searched() {
        assert!(PREDEFINED.is_sorted_by_key(|entry| entry.0));
        assert!(all().all(|one| one.about.ends_with('.')));
        assert!(predefined("CI_NOPE").is_none());
        let job = predefined("CI_JOB_TOKEN").unwrap();
        assert_eq!(
            (job.phase, job.topic(), job.only()),
            (Phase::Job, Topic::Job, None)
        );
        let tag = predefined("CI_COMMIT_TAG").unwrap();
        assert_eq!((tag.phase, tag.topic()), (Phase::Before, Topic::Commit));
        assert_eq!(tag.only(), Some("in pipelines for tags"));
    }
}
