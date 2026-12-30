// What the program says about the repository behind a chat, and what may be asked of it.
// The other half is `crates/codevello-acp/src/workbench`; `docs/workbench.md` explains it.
// Every method takes `cwd`, the folder of the project. Field names are the same on both sides.

/** How sure a statement is. What is guessed is drawn differently from what is written down. */
export type Certainty = 'stated' | 'read' | 'guessed';

/** A place in a file, to jump to. `line` counts from 1. `path` is absolute. */
export interface Place {
  readonly path: string;
  readonly line?: number;
}

/** Something that needs attention. `id` names the kind, as in the checks of pipeline files. */
export interface Finding {
  readonly id: string;
  readonly severity: 'error' | 'warning' | 'note';
  readonly text: string;
  readonly place?: Place;
  /** An action that settles it, for `actions/preview`. */
  readonly fix?: ActionRequest & { readonly label: string };
}

// repo/overview: local, fast enough to be asked on every focus.
export interface Overview {
  readonly name: string;
  /** `group/project` on its server, if it has a remote. */
  readonly project?: string;
  readonly host?: string;
  readonly kind: 'application' | 'library' | 'component' | 'infrastructure' | 'unknown';
  readonly kindCertainty: Certainty;
  readonly description?: string;
  readonly environment: Environment;
  /** The newest version tag, if the repository has versions. */
  readonly version?: string;
  readonly counts: { readonly jobs: number; readonly includes: number; readonly outdated: number; readonly users: number };
  readonly findings: readonly Finding[];
}

// repo/environment, and the actions `repo.saveEnvironment` with { folder, rules } and
// `repo.shareProfile` with { rules?, strategy?, templates?, intended? }; without `rules` it shares what
// holds here, without `strategy` the one the user chose, and `strategy: null` leaves it out. An empty
// list says nothing, like a missing one. `templates` (a TemplateName with a project for each kind, or
// `null` for none) and `intended: true` (the differences the user declared) are only in it if asked for.
/** Rules for everything below a folder. A nearer folder and the repository itself win, value by value. */
export interface EnvironmentRules {
  readonly name?: string;
  /** Whether jobs reach the internet. */
  readonly internet?: 'yes' | 'no' | 'proxy';
  /** Registries images may come from. `docker.io` stands for images without an address. */
  readonly registries?: readonly string[];
  /** Hosts jobs reach all the same, such as a package index. */
  readonly reachable?: readonly string[];
  /** What the agent and colleagues should know, in a sentence or two. */
  readonly notes?: string;
}
export interface Environment {
  /** What holds here, and for each value where it comes from. */
  readonly rules: EnvironmentRules;
  readonly origins: Readonly<Partial<Record<keyof EnvironmentRules, Origin>>>;
  /** From the outermost folder to the repository. */
  readonly layers: readonly { readonly folder: string; readonly origin: Origin; readonly rules: EnvironmentRules }[];
  /** Values read from the files that nobody confirmed, to fill the questions with. */
  readonly suggested: EnvironmentRules;
  /** What the files name around the jobs. Absent from a program that does not tell it yet. */
  readonly around?: Around;
}
/**
 * What lies around the jobs of a repository, read from its files. No server is asked: whether a
 * runner with a tag exists, or a variable is set on the server, is not known and never said.
 */
export interface Around {
  /** Registries, package indexes and addresses on the web that the files name; out of reach first. */
  readonly places: readonly AroundPlace[];
  /** The tags jobs ask a runner for. */
  readonly runners: readonly { readonly tag: string; readonly jobs: readonly string[]; readonly more: number }[];
  /** Jobs that ask for no tag. */
  readonly untagged: number;
  /** Where jobs deliver to, and the environments Terraform is run for. */
  readonly targets: readonly AroundTarget[];
  /** Variables the commands of jobs use, by name. There is never a value. */
  readonly variables: readonly AroundVariable[];
  /** Jobs that cannot run as the rules are, each with the change that settles it. */
  readonly findings: readonly Finding[];
  readonly jobs: number;
  /** An include could not be read, so there may be more of everything. */
  readonly incomplete: boolean;
}
export interface AroundPlace {
  /** A `registry` keeps images, packages come from an `index`, the server fetches a file of the pipeline from the `web`. */
  readonly kind: 'registry' | 'index' | 'web';
  readonly name: string;
  /** Whether jobs get there, as the rules have it. `unknown` where no rule says. */
  readonly reach: 'yes' | 'no' | 'unknown';
  readonly why: string;
  /** What is taken from there, as written. `blocked`: the rules keep jobs from this one. */
  readonly takes: readonly { readonly name: string; readonly blocked: boolean; readonly place?: Place }[];
  readonly more: number;
}
export interface AroundTarget {
  readonly name: string;
  readonly jobs: readonly string[];
  readonly more: number;
  /** The folders Terraform is run in for it. */
  readonly stacks: readonly string[];
  readonly certainty: Certainty;
}
export interface AroundVariable {
  readonly name: string;
  /**
   * `nowhere`: no file gives it a value, so it has to come from outside the files, such as the
   * settings of the project on the server. `settings`: the user entered it as one the server sets.
   */
  readonly given: 'nowhere' | 'settings' | 'file';
  /** The jobs that use it; with `nowhere`, only those for which no file gives it a value. */
  readonly jobs: readonly string[];
  readonly more: number;
  readonly place?: Place;
  readonly certainty: Certainty;
}
/** `private` lies in the user's own settings, `shared` in a file of the repository. */
export type Origin = 'private' | 'shared' | 'guessed';

// repo/map { scope?, folder? }. Without `folder`, the folder map shows all repositories that are
// found. This one, `repo/overview`, `repo/pipeline`, `repo/versions`, `repo/terraform` and
// `repo.changeVersion` also
// take `roots`: folders to look for repositories in, only ever from the settings of the user.
export interface RepoMap {
  readonly scope: 'repository' | 'folder';
  readonly nodes: readonly MapNode[];
  readonly edges: readonly MapEdge[];
  readonly findings: readonly Finding[];
  /** Something was left out because a limit was reached. */
  readonly truncated: boolean;
  /** How the jobs of the repository take part in it. Of one repository only. */
  readonly works?: Works;
}
/** The jobs of a pipeline as it is put together, each with what it has to do with the map. */
export interface Works {
  /** The file the pipeline starts with. Without one there are no jobs. */
  readonly entry?: Place;
  readonly stages: readonly { readonly name: string; readonly jobs: readonly WorksJob[] }[];
  /** An include could not be read, so there may be more jobs, and more that they use. */
  readonly incomplete: boolean;
  /** There are more jobs than are told. */
  readonly cut: boolean;
}
export interface WorksJob {
  readonly name: string;
  readonly place?: Place;
  /** What it is for, as `runs tests`. */
  readonly does: readonly string[];
  /** `guessed` if only its name says what it is for. */
  readonly certainty: Certainty;
  /** Somebody has to start it. */
  readonly manual: boolean;
  readonly needs: readonly string[];
  /** What it hands on that is no image. */
  readonly artifacts: readonly string[];
  /** Where it delivers to. */
  readonly environment?: string;
  /** The environment it only plans for: it names it, and what it runs changes nothing there. */
  readonly plans?: string;
  readonly links: readonly JobLink[];
}
/**
 * What a job has to do with a node of the map. `from`: it, or a job it extends, is written in
 * the files of that component or repository. `image`: it runs in it. `service`: the image runs
 * beside it. `base`: the image it builds starts from this one. `installs`: it fetches the
 * package. `deploys`: it delivers to what the stack looks after. `plans`: it shows what would
 * change there and changes nothing. `starts`: it starts a pipeline in the repository.
 */
export interface JobLink {
  readonly to: string;
  readonly how: 'from' | 'image' | 'service' | 'base' | 'builds' | 'pushes' | 'installs' | 'deploys' | 'plans' | 'starts';
  /** The version or tag, as written. */
  readonly label?: string;
  readonly blocked?: boolean;
  readonly place?: Place;
  readonly certainty: Certainty;
}
export interface MapNode {
  readonly id: string;
  /** A `stack` is a folder Terraform is run in, a `module` one that others call. */
  readonly kind: 'repository' | 'component' | 'package' | 'image' | 'registry' | 'internet' | 'stack' | 'module';
  readonly label: string;
  readonly detail?: string;
  /** Repositories only: on this machine, so it can be opened. */
  readonly folder?: string;
  readonly repositoryKind?: Overview['kind'];
  readonly version?: string;
  /** Stacks and modules only: where they are, if they are on this machine. */
  readonly place?: Place;
  /** Stacks only: the environments they are for, and how many resources their files name. */
  readonly environments?: readonly string[];
  readonly resources?: number;
  readonly certainty: Certainty;
  readonly findings: readonly Finding[];
}
export interface MapEdge {
  readonly from: string;
  readonly to: string;
  /**
   * `stack`: a repository has it. `module`: a stack or module calls it. `state`: a stack reads
   * the outputs of another one from its state.
   */
  readonly kind: 'includes' | 'component' | 'package' | 'image' | 'triggers' | 'publishes' | 'reaches' | 'stack' | 'module' | 'state';
  readonly label?: string;
  /** `pinned` stays as it is, `moving` follows a branch or the latest version. */
  readonly pin?: 'pinned' | 'moving';
  readonly blocked?: boolean;
  /** Whether the version that is named is the newest one, where that can be told. */
  readonly state?: 'current' | 'outdated' | 'moving' | 'missing';
  readonly newest?: string;
  readonly places: readonly Place[];
  readonly certainty: Certainty;
}

// repo/pipeline: as written, without asking a server.
export interface WrittenPipeline {
  readonly entry?: Place;
  readonly stages: readonly { readonly name: string; readonly jobs: readonly WrittenJob[] }[];
  readonly findings: readonly Finding[];
  /** An include could not be read, so there may be more. */
  readonly incomplete: boolean;
}
export interface WrittenJob {
  readonly name: string;
  readonly place?: Place;
  /** The project and file a job comes from, if not from here. */
  readonly from?: string;
  readonly image?: string;
  readonly needs: readonly string[];
  /** Files handed to later jobs, and what is published. */
  readonly artifacts: readonly string[];
  /** When it runs, in words: `on main`, `on tags`, `by hand`. */
  readonly when: readonly string[];
  readonly tags: readonly string[];
  readonly environment?: string;
}

// repo/versions, and the action `repo.changeVersion` with { use, to }, or for an image to take
// another one altogether { use, image }.
export interface Versions {
  readonly uses: readonly VersionUse[];
  /** Repositories on this machine that use this one. */
  readonly users: readonly { readonly project: string; readonly folder: string; readonly use: VersionUse }[];
  /** Repositories only on the server are not in `users`. */
  readonly usersAreLocalOnly: true;
}
export interface VersionUse {
  readonly id: string;
  /** A `module` and a `provider` are those of Terraform. */
  readonly kind: 'component' | 'include' | 'image' | 'package' | 'module' | 'provider';
  readonly name: string;
  /** As written; absent where nothing is written and the default branch counts. */
  readonly written?: string;
  readonly pin: 'tag' | 'commit' | 'branch' | 'latest' | 'range' | 'none';
  /** Providers only: the version the lock file holds, which counts whatever `written` admits. */
  readonly locked?: string;
  /**
   * For a provider no registry is asked: it is the newest that a repository on this machine
   * locks or names.
   */
  readonly newest?: string;
  readonly state: 'current' | 'outdated' | 'moving' | 'missing' | 'unknown';
  /** Newest first, for a choice. */
  readonly available: readonly string[];
  readonly place: Place;
}

// repo/template { with?, roots? }: the repository that shows how others of its kind should look.
// `with`, here and below, is the folder of a repository to take as template instead of the one that
// holds. Named with `repo.saveTemplate` { folder, for, template }: `for` is a kind of repository and
// `template` a TemplateName, or `null` to forget it. It holds for everything below `folder`.
export interface TemplateAnswer {
  readonly kind: Overview['kind'];
  readonly kindCertainty: Certainty;
  /** What holds for this repository. Absent if nobody named one for its kind. */
  readonly template?: NamedTemplate;
  /** Why the one that is named cannot be used, such as that it is not on this machine. */
  readonly problem?: string;
  /** From the outermost folder to the repository, like the layers of the environment. */
  readonly layers: readonly { readonly folder: string; readonly origin: Origin; readonly templates: Readonly<Partial<Record<Overview['kind'], TemplateName>>> }[];
  /** Repositories on this machine that could be one, the most likely first. A guess, not a choice. */
  readonly candidates: readonly { readonly name: TemplateName; readonly label: string; readonly folder: string; readonly version?: string; readonly why: string }[];
}
/** Named by `project`, so that it is found wherever it is checked out, or by `folder` without a remote. */
export interface TemplateName {
  readonly project?: string;
  readonly host?: string;
  readonly folder?: string;
}
export interface NamedTemplate {
  readonly name: TemplateName;
  readonly label: string;
  /** Absent if it is not on this machine. */
  readonly folder?: string;
  readonly origin: Origin;
  readonly version?: string;
  /** This repository is the template itself. */
  readonly own: boolean;
  /** What the template says about itself, if it says anything. */
  readonly standard?: TemplateStandard;
}
/** `standard` in `.codevello/repository.json` of the template. Patterns such as `check:tests`, `file:*`. */
export interface TemplateStandard {
  /** If there are any, only these count. */
  readonly parts: readonly string[];
  /** Is meant to be different everywhere, and never mentioned. */
  readonly differs: readonly string[];
  readonly optional: readonly string[];
  readonly notes?: string;
}

// repo/distance { with?, roots? }: how far the repository is from its template, by meaning.
export interface Distance {
  readonly template: NamedTemplate;
  /** The most useful first. */
  readonly differences: readonly Difference[];
  /** What is there as in the template. */
  readonly alike: readonly { readonly id: string; readonly aspect: Aspect; readonly text: string; readonly place?: Place }[];
  /** Differences somebody declared as intended. They count nowhere else. */
  readonly intended: readonly (Difference & { readonly origin: Origin; readonly reason?: string })[];
  /** What could not be compared, in words. */
  readonly unseen: readonly string[];
}
/** Of Terraform are `module`, `provider`, `backend` (where the state is kept) and `environments` (what tells them apart). */
export type Aspect = 'check' | 'component' | 'include' | 'release' | 'package' | 'module' | 'provider' | 'image' | 'versions' | 'branches' | 'tool' | 'stages' | 'backend' | 'environments' | 'job' | 'file' | 'folder';
export interface Difference {
  /** Lasts as long as the difference: `check:tests|missing`. */
  readonly id: string;
  readonly aspect: Aspect;
  readonly state: 'missing' | 'older' | 'changed';
  readonly text: string;
  /** What one has from settling it. */
  readonly why: string;
  readonly use: 'high' | 'medium' | 'low';
  /** The template calls this part optional. */
  readonly optional: boolean;
  readonly certainty: Certainty;
  /** In the template, and here. Without a place where nothing is written, such as for tags. */
  readonly there: Evidence;
  readonly here: Evidence;
  /** The comment above it in this repository, which may say why it differs. */
  readonly comment?: string;
  /** Where it is exact: one change to a file, without an agent. */
  readonly fix?: ActionRequest & { readonly label: string };
}
export interface Evidence {
  readonly text: string;
  readonly place?: Place;
}

// repo/module { module, file?, version?, roots? }: what it takes to use something of another
// repository here. `module` is the id of a node of the map: a component, a package, a module of
// Terraform, or a repository together with the `file` to include from it.
export interface ModuleAnswer {
  readonly id: string;
  /** `terraform`: a module of Terraform. It is never `direct`, because only a plan shows what it does. */
  readonly kind: 'component' | 'include' | 'package' | 'terraform';
  readonly name: string;
  readonly project?: string;
  /** Its repository, if it is on this machine. */
  readonly folder?: string;
  readonly description?: string;
  /** For a repository: the file that is meant. Without one, choose from `files`, the most used first. */
  readonly file?: string;
  readonly files: readonly string[];
  /** With `terraform`: how a call names it, without the version. */
  readonly source?: string;
  /** The version all of this is about: the one asked for, or the newest. */
  readonly version?: string;
  readonly newest?: string;
  readonly available: readonly string[];
  /** `read` from the tags of its repository, `guessed` from what others use. */
  readonly versionCertainty: Certainty;
  readonly inputs: readonly ModuleInput[];
  /** False if its file could not be read in that version, so there may be more. */
  readonly inputsComplete: boolean;
  /**
   * Repositories on this machine that use it, the newest version first. With `terraform`, `inputs`
   * has only those that come from elsewhere, such as `var.region`: a value is not told.
   */
  readonly users: readonly { readonly project: string; readonly folder: string; readonly version?: string; readonly inputs: Readonly<Record<string, string>>; readonly place: Place }[];
  /** It is used here already. */
  readonly installed?: { readonly version?: string; readonly place: Place };
  readonly reach: { readonly state: 'yes' | 'no' | 'unknown'; readonly reasons: readonly { readonly state: 'yes' | 'no' | 'unknown'; readonly text: string }[] };
  /** What stands between this repository and using it. */
  readonly missing: readonly { readonly id: string; readonly text: string; readonly place?: Place }[];
  /** `repo.addInclude` can do it. Otherwise `whyNot`, and `repo.install` hands it to an agent. */
  readonly direct: boolean;
  readonly whyNot?: string;
}
export interface ModuleInput {
  readonly name: string;
  readonly type: string;
  readonly required: boolean;
  readonly description?: string;
  readonly default?: string;
  readonly options: readonly string[];
  /** What most others give it. */
  readonly usual?: string;
  /** With `terraform`: it is a secret, so it is named by a variable and never written. */
  readonly sensitive?: true;
}

// Changes from the above.
//   `repo.keepDifference` { difference, reason?, keep? }: declares it as intended; `keep: false` takes that back.
//   `repo.addInclude` { module, file?, version? }: adds one entry to the pipeline file, nothing else.
// These make a task for an agent and change no file. `targets` are folders of repositories, at most 20.
//   `repo.install` { module, file?, version?, inputs?, targets? }
//   `repo.align` { differences?, with?, targets? }: ids; without them all that are not intended.
//   `repo.startFromTemplate` { folder, with?, for? }: a folder that does not exist yet.
/** What a chat is opened with. The user has read `prompt` in the preview. */
export interface Task {
  readonly title: string;
  readonly prompt: string;
  /** The folder the chat works in. */
  readonly cwd: string;
  /** Files to attach, by their absolute path. */
  readonly attachments?: readonly string[];
}

// repo/terraform: the Terraform of this repository, read from its files. Nothing of Terraform runs,
// and no value of a state or a `.tfvars` file is part of the answer.
export interface Terraform {
  /** Stacks first, then modules, then examples; each by folder. */
  readonly modules: readonly TerraformModule[];
  readonly findings: readonly Finding[];
  /** Files that belong to it and are not understood, such as those of Terragrunt. */
  readonly unread: readonly { readonly what: string; readonly place: Place }[];
  /** Something was left out because a limit was reached. */
  readonly truncated: boolean;
}
export interface TerraformModule {
  /** The same as that of its node on the map. */
  readonly id: string;
  /** A `stack` is a folder Terraform is run in, a `module` is called by others. */
  readonly role: 'stack' | 'module' | 'example';
  readonly roleCertainty: Certainty;
  readonly name: string;
  /** Inside the repository, with `/`; empty for its root. */
  readonly folder: string;
  readonly place: Place;
  readonly environments: readonly TerraformEnvironment[];
  /** It asks for the workspace it runs in, so there may be environments no file names. */
  readonly usesWorkspaces: boolean;
  /** The versions of Terraform it accepts, as written. */
  readonly requires?: string;
  /** Where its state is kept. `state` is the name in there; it can be missing or hold a variable. */
  readonly backend?: { readonly kind: string; readonly state?: string; readonly place: Place };
  readonly providers: readonly TerraformProvider[];
  readonly calls: readonly TerraformCall[];
  readonly groups: readonly TerraformGroup[];
  readonly counts: { readonly resources: number; readonly data: number; readonly variables: number; readonly outputs: number };
  readonly variables: readonly TerraformVariable[];
  readonly outputs: readonly { readonly name: string; readonly description?: string; readonly sensitive: boolean; readonly place: Place }[];
  /** Outputs of other stacks it reads with `terraform_remote_state`. */
  readonly reads: readonly TerraformRead[];
  /** A file is being written or damaged, so there may be more. */
  readonly incomplete: boolean;
}
export interface TerraformEnvironment {
  readonly name: string;
  /** What tells it apart: a folder of its own, a file of variables, a workspace, a file for the backend. */
  readonly by: 'folder' | 'variables' | 'workspace' | 'backend';
  /** `read` if the pipeline or a file names it as one, `guessed` if only a name sounds like it. */
  readonly certainty: Certainty;
  readonly place?: Place;
}
export interface TerraformProvider {
  readonly name: string;
  /** `hashicorp/azurerm`; without `registry.terraform.io` in front. */
  readonly source: string;
  readonly written?: string;
  readonly locked?: string;
  readonly place: Place;
}
export interface TerraformCall {
  readonly name: string;
  /** As written, without credentials. */
  readonly source: string;
  readonly from: 'local' | 'registry' | 'git' | 'other';
  readonly version?: string;
  /** The id of the module on the map. */
  readonly module?: string;
  /** The id of its entry in `repo/versions`, if it has a version. */
  readonly use?: string;
  readonly place: Place;
}
/** What belongs together: in the same resource group or the like, or else of the same service. */
export interface TerraformGroup {
  readonly id: string;
  readonly kind: GroupKind;
  readonly name: string;
  /** `guessed` if it follows from something the resources hang on. */
  readonly certainty: Certainty;
  readonly count: number;
  readonly types: readonly TerraformType[];
}
export type GroupKind = 'resourceGroup' | 'project' | 'namespace' | 'service';
export interface TerraformType {
  /** `azurerm_mssql_database`; for `azapi`, the type of Azure behind it. */
  readonly type: string;
  /** For people: `SQL database`. */
  readonly name: string;
  readonly provider: string;
  /** `Databases`. */
  readonly service: string;
  /** Losing one loses data. */
  readonly holdsData: boolean;
  readonly resources: readonly TerraformResource[];
}
export interface TerraformResource {
  readonly address: string;
  /** It is written with `count` or `for_each`, so there can be several or none. */
  readonly many: boolean;
  /** Addresses in the same module it refers to. */
  readonly uses: readonly string[];
  readonly place: Place;
}
export interface TerraformVariable {
  readonly name: string;
  readonly type?: string;
  readonly description?: string;
  readonly required: boolean;
  /** As written. Never there for a variable that is sensitive or looks like it. */
  readonly default?: string;
  readonly sensitive: boolean;
  readonly place: Place;
}
export interface TerraformRead {
  readonly name: string;
  readonly backend: string;
  readonly state?: string;
  /** The id of the stack that writes this state, if it was found on this machine. */
  readonly stack?: string;
  /** `guessed` if a variable is part of the name or only the name fits. */
  readonly certainty: Certainty;
  readonly place: Place;
}

// git/status
export interface GitStatus {
  readonly branch?: string;
  readonly head?: string;
  readonly defaultBranch?: string;
  readonly upstream?: { readonly name: string; readonly ahead: number; readonly behind: number; readonly gone: boolean };
  /** Against the branch it goes to next. */
  readonly base?: { readonly name: string; readonly ahead: number; readonly behind: number; readonly conflicts: 'none' | 'likely' | 'unknown' };
  readonly changes: { readonly staged: number; readonly unstaged: number; readonly untracked: number; readonly conflicted: number };
  /** A merge, rebase or the like that was begun and not ended. */
  readonly underway?: 'merge' | 'rebase' | 'cherryPick' | 'revert' | 'bisect';
  readonly lastFetch?: string;
  /** Where the branch has arrived, in the order of the strategy. */
  readonly stages: readonly { readonly branch: string; readonly state: 'arrived' | 'partly' | 'missing' | 'noBranch'; readonly missing: number }[];
  readonly next: readonly NextStep[];
}
/** One sensible thing to do now, the most useful first; at most three. */
export interface NextStep {
  readonly text: string;
  readonly why: string;
  readonly action: ActionRequest;
  readonly label: string;
}

// git/strategy, and the action `git.saveStrategy` with { strategy, origin }.
export interface StrategyAnswer {
  readonly strategy: Strategy;
  readonly origin: Origin;
  /** What it was read from, for the user to judge: `12 of 14 merges into main came from test`. */
  readonly evidence: readonly string[];
  /** What the repository's own practice says, if it differs from what was chosen. */
  readonly detected: Strategy;
  readonly presets: readonly Strategy[];
}
export interface Strategy {
  readonly kind: 'stages' | 'trunk' | 'releaseBranches' | 'custom';
  readonly name: string;
  /** Long-lived branches in order, such as dev, test, main. The last one is what counts as done. */
  readonly stages: readonly string[];
  /** Where new branches start. */
  readonly startFrom: string;
  /** Names of new branches: `{prefix}/{user}/{text}`, filled in by the user. */
  readonly names: readonly { readonly label: string; readonly template: string }[];
  readonly mergeRequest: { readonly title?: string; readonly description?: string; readonly draft?: boolean; readonly removeBranch?: boolean; readonly squash?: boolean };
  readonly versions: { readonly from: 'none' | 'tags'; readonly branch?: string; readonly pattern?: string };
  /** One sentence for colleagues and the agent. */
  readonly summary: string;
}
// git/strategy/plan { answers?, choice?, done?, roots? }, and the action `git.savePlan` with the same
// fields or { forget: true }. What is left out comes from the saved plan. Made from facts, without a
// model: local ones, and those of GitLab if the user is signed in.
export interface StrategyPlan {
  /** What holds today. */
  readonly now: readonly { readonly id: string; readonly text: string; readonly evidence?: readonly string[]; readonly certainty: Certainty }[];
  /** At most three. The plan stands without an answer, on what is `suggested`. */
  readonly questions: readonly PlanQuestion[];
  /** Two or three. `asIs` changes nothing and has `strategy: null`. */
  readonly options: readonly PlanOption[];
  /** The option the steps are for. */
  readonly choice: string;
  /** In the order they should be done. */
  readonly steps: readonly PlanStep[];
  /** What the program cannot see, in words. */
  readonly unseen: readonly string[];
  /** Ids of steps the user said are done. */
  readonly done: readonly string[];
  readonly savedAt?: string;
  /** What is different from the saved plan, in words. */
  readonly since: readonly string[];
}
export interface PlanAnswers {
  readonly role?: 'shared' | 'application';
  readonly tryOut?: 'none' | 'one' | 'two';
  readonly review?: 'own' | 'others' | 'none';
  readonly oldVersions?: 'yes' | 'no';
}
export interface PlanQuestion {
  readonly id: keyof PlanAnswers;
  readonly text: string;
  readonly why: string;
  readonly options: readonly { readonly value: string; readonly label: string; readonly means: string }[];
  readonly answer?: string;
  readonly suggested: string;
}
export interface PlanOption {
  readonly id: 'asIs' | 'versions' | 'releaseBranches' | 'trunk' | 'stages';
  readonly name: string;
  readonly strategy: Strategy | null;
  readonly why: string;
  readonly costs: readonly { readonly who: string; readonly what: string }[];
  readonly suggested: boolean;
}
export interface PlanStep {
  readonly id: string;
  readonly text: string;
  readonly detail?: string;
  /** `others`: it takes rights the user does not have. */
  readonly state: 'done' | 'todo' | 'others';
  /** `stated` if only the user says that it is done, `guessed` if it cannot be seen. */
  readonly certainty: Certainty;
  readonly who?: string;
  readonly affects: string;
  readonly undo: string;
  readonly action?: ActionRequest & { readonly label: string };
  /** The folder to send as `cwd` with `action`, if it is another repository. */
  readonly in?: string;
  /** The page of GitLab where it is set by hand. The program sets nothing up there. */
  readonly url?: string;
  /** Ids of steps that come first. */
  readonly after?: readonly string[];
  /** Nothing shows whether it is done, so the user may say so with `done`. */
  readonly ask: boolean;
}
// git/branches
export interface Branch {
  readonly name: string;
  readonly current: boolean;
  readonly local: boolean;
  readonly remote: boolean;
  readonly ahead: number;
  readonly behind: number;
  readonly merged: boolean;
  readonly lastCommit: string;
  readonly author?: string;
  /** The branch `ahead` and `behind` are counted against: the one new work starts from. */
  readonly against?: string;
}

// git/sync
/** How a branch or a tag here stands against the one on the server. */
export type SyncState = 'same' | 'onlyHere' | 'onlyThere' | 'differs' | 'ahead' | 'behind' | 'diverged' | 'unfetched' | 'gone' | 'unknown';
export interface SyncSide {
  readonly commit: string;
  readonly subject?: string;
  readonly date?: string;
}
/** Something to do about a difference: `action` goes to `actions/preview`, like any other change. */
export interface SyncWay {
  readonly label: string;
  /** The same with the name in it, for whoever does not see the row. */
  readonly about: string;
  readonly action: ActionRequest;
}
export interface SyncEntry {
  readonly name: string;
  readonly here?: SyncSide;
  readonly there?: SyncSide;
  readonly ahead: number;
  readonly behind: number;
  readonly current: boolean;
  /** What protects it on the server, in a sentence. */
  readonly protected?: string;
  /** Why no way is offered, or what to know before taking one. */
  readonly note?: string;
  readonly ways: readonly SyncWay[];
}
export interface SyncGroup {
  readonly state: SyncState;
  /** `1 tag is only here` */
  readonly text: string;
  /** The state in a word or two, for a row: `Only here`. */
  readonly label: string;
  /** Nothing to put right: the same on both sides, or a branch of somebody else. */
  readonly quiet: boolean;
  readonly way?: SyncWay;
  readonly entries: readonly SyncEntry[];
  /** How many more there are than `entries` lists. */
  readonly more: number;
}
export interface SyncAnswer {
  readonly remote?: string;
  /** `lastFetch`: the server was not asked, and nothing is known to be the same. */
  readonly basis: 'server' | 'lastFetch' | 'none';
  readonly unseen?: { readonly reason: string; readonly message: string };
  readonly lastFetch?: string;
  readonly tags: readonly SyncGroup[];
  readonly branches: readonly SyncGroup[];
  /** Names that are not as on the server. Zero unless the server was asked. */
  readonly differences: number;
  readonly notes: readonly string[];
}

// gitlab/status, gitlab/signIn { host, token }, gitlab/signOut { host }
export interface GitlabStatus {
  readonly host?: string;
  readonly project?: string;
  readonly signedIn: boolean;
  readonly user?: string;
  readonly expires?: string;
  /** For each thing that can be done: what it needs, why, and whether the token has it. */
  readonly features: readonly { readonly id: string; readonly name: string; readonly why: string; readonly scope: 'read_api' | 'api'; readonly available: boolean }[];
  readonly problem?: string;
  /** The page of the server where a token is made, with name and scopes filled in. */
  readonly tokenPage?: string;
}
export type RunState = 'created' | 'waiting' | 'pending' | 'running' | 'success' | 'failed' | 'canceled' | 'skipped' | 'manual';
// gitlab/pipelines { ref?, limit? }
export interface PipelineRun {
  readonly id: number;
  readonly state: RunState;
  readonly ref: string;
  readonly tag: boolean;
  readonly commit: string;
  readonly title?: string;
  readonly created: string;
  readonly seconds?: number;
  readonly url: string;
  /** What started it, as GitLab names it: `push`, `web`, `schedule`. */
  readonly source?: string;
  /** Who started it. Only `gitlab/pipeline` says so, a list does not. */
  readonly by?: string;
}
// gitlab/pipeline { id }
export interface PipelineDetail extends PipelineRun {
  readonly stages: readonly { readonly name: string; readonly jobs: readonly JobRun[] }[];
  readonly downstream: readonly (PipelineRun & { readonly project: string })[];
  /** Why the user cannot start, retry or cancel jobs here, if so: the token or the role. */
  readonly cannotRun?: string;
}
export interface JobRun {
  readonly id: number;
  readonly name: string;
  readonly state: RunState;
  readonly allowFailure: boolean;
  readonly seconds?: number;
  /** When it began to run, for a job that still does. */
  readonly started?: string;
  readonly failure?: string;
  /** Why it has not run, as far as the other jobs of the pipeline tell. */
  readonly why?: string;
  readonly runner?: string;
  readonly artifacts: readonly string[];
  readonly url: string;
}
/** A colour of a terminal: 0 to 15 are the ones every theme names, three numbers are red, green and blue. */
export type LogColour = number | readonly [number, number, number];
/** A piece of a line that is drawn in one way. `from` and `to` count as a string does. */
export interface LogRun {
  readonly from: number;
  readonly to: number;
  readonly fg?: LogColour;
  readonly bg?: LogColour;
  readonly bold?: boolean;
  readonly dim?: boolean;
  readonly italic?: boolean;
  readonly underline?: boolean;
}
/** How a line is drawn: what it is, and the colours it was written in. */
export interface LogMark {
  readonly kind?: 'command' | 'error' | 'warning';
  readonly runs?: readonly LogRun[];
}
export interface LogSection {
  readonly title: string;
  readonly reason: 'error' | 'command' | 'end' | 'asked' | 'found';
  readonly firstLine: number;
  readonly lines: readonly string[];
  /** One for every line, or none at all. */
  readonly marks?: readonly LogMark[];
}
/** A part of the job as the runner marks it in the log, with how long it took. */
export interface LogStep {
  readonly name: string;
  readonly title: string;
  readonly firstLine: number;
  readonly lines: number;
  readonly seconds?: number;
}
// gitlab/log { job, from?, lines?, find? }: the parts that matter. With `from`, those lines as
// they are. With `find`, the lines that have that text.
export interface JobLog {
  readonly job: number;
  readonly totalLines: number;
  readonly complete: boolean;
  readonly sections: readonly LogSection[];
  /** What it most likely is, where a known pattern fits. */
  readonly diagnosis?: { readonly text: string; readonly line: number };
  /** What the runner did, in order, where the log marks it. */
  readonly steps?: readonly LogStep[];
  /** With `find`: how many lines have it. Of many, only the first are in `sections`. */
  readonly found?: number;
}
// gitlab/plan { pipeline } or { mergeRequest } or { job }: what Terraform would change, as the jobs of
// a pipeline planned it. Read from what the jobs kept; nothing is planned or applied. No value of
// an attribute is ever part of the answer, only names.
export interface PlanAnswer {
  /** The pipeline that was looked at. */
  readonly pipeline?: number;
  /** The commit it ran for, in full. What was committed later is not in the plans. */
  readonly commit?: string;
  /** The most dangerous first. */
  readonly plans: readonly PipelinePlan[];
  /** Why a job that looks like a plan has none here, or only part of one; in words. */
  readonly notes: readonly string[];
}
export interface PipelinePlan {
  /** Of this answer only: a job can plan several times. */
  readonly id: string;
  readonly job: { readonly id: number; readonly name: string; readonly state: RunState; readonly url: string };
  /** The project of the job, if it is another one that this pipeline started. */
  readonly project?: string;
  /** What the name of the job sounds like, so always a guess. */
  readonly environment?: { readonly name: string; readonly production: boolean };
  /** `json`: the whole plan. `log`: read from the text of the job. `counts`: only numbers. */
  readonly source: 'json' | 'log' | 'counts';
  /** With the source `counts`, what is replaced is part of both `create` and `delete`. */
  readonly counts: Readonly<Record<PlannedAction, number>>;
  /** How many of the changes have a `danger`. */
  readonly dangers: number;
  /** The most dangerous first. Empty with the source `counts`. */
  readonly changes: readonly PlannedChange[];
  /** Names of outputs that change. */
  readonly outputs: readonly string[];
  /** Everything the plan changes is in `changes`. */
  readonly complete: boolean;
}
/** `forget`: Terraform no longer looks after it, and it stays. */
export type PlannedAction = 'create' | 'update' | 'replace' | 'delete' | 'forget' | 'none';
export interface PlannedChange {
  readonly address: string;
  readonly action: PlannedAction;
  readonly type: string;
  /** For people: `SQL database`. */
  readonly typeName: string;
  readonly service: string;
  readonly provider: string;
  /** The path of the module it is in, if not in the stack itself. */
  readonly module?: string;
  readonly group: { readonly kind: GroupKind; readonly name: string };
  readonly attributes: readonly PlannedAttribute[];
  /** Attributes that change and are not listed. */
  readonly moreAttributes: number;
  /** Why it is replaced or deleted, where Terraform says more than the attributes do. */
  readonly reason?: string;
  /** What is lost, in a sentence. There for deleting or replacing something that holds data. */
  readonly danger?: string;
  /** Its address so far. */
  readonly movedFrom?: string;
  /** It exists already, and Terraform begins to look after it. */
  readonly imported: boolean;
}
export interface PlannedAttribute {
  /** `sku_name`, or `site_config.always_on` for one inside a block. */
  readonly name: string;
  /** This one is the reason that the resource is replaced. */
  readonly forcesReplacement: boolean;
  readonly sensitive: boolean;
  /** Its new value is known before the change is made. */
  readonly known: boolean;
}

// gitlab/refs
export interface ProtectedRefs {
  readonly branches: readonly { readonly name: string; readonly protected: boolean; readonly push?: string; readonly merge?: string; readonly forcePush: boolean; readonly default: boolean }[];
  readonly tags: readonly { readonly name: string; readonly commit: string; readonly created?: string; readonly protected: boolean; readonly release: boolean; readonly inCatalog?: boolean }[];
  /** What GitLab does not show this user, or that there is more than is listed here. */
  readonly unknown?: string;
}
// gitlab/mergeRequests
export interface MergeRequest {
  readonly number: number;
  readonly title: string;
  readonly from: string;
  readonly to: string;
  readonly draft: boolean;
  readonly mine: boolean;
  readonly pipeline?: RunState;
  readonly conflicts: boolean;
  readonly url: string;
}

// actions/preview and actions/run
/** Every change goes through both. What is not listed here does not exist. */
export const ACTIONS = [
  'repo.saveEnvironment', 'repo.shareProfile', 'repo.changeVersion',
  'repo.saveTemplate', 'repo.keepDifference', 'repo.addInclude', 'repo.install', 'repo.align', 'repo.startFromTemplate',
  'git.fetch', 'git.newBranch', 'git.switchBranch', 'git.updateBranch', 'git.push', 'git.openMergeRequest',
  'git.takeRemote', 'git.deleteBranch', 'git.newTag', 'git.saveStrategy', 'git.savePlan', 'git.abort',
  'git.pushTag', 'git.fetchTag', 'git.deleteTag', 'git.fetchBranch', 'git.pushBranch', 'git.forwardBranch',
  'gitlab.retryJob', 'gitlab.runManualJob', 'gitlab.cancelPipeline', 'gitlab.createMergeRequest', 'gitlab.replaceVersion',
] as const;
export type ActionKind = (typeof ACTIONS)[number];
export interface ActionRequest {
  readonly kind: ActionKind;
  readonly [field: string]: unknown;
}
export interface Prepared {
  readonly id: string;
  readonly preview: Preview;
}
export interface Preview {
  readonly title: string;
  readonly care: 'safe' | 'shared' | 'danger';
  readonly steps: readonly { readonly text: string; readonly detail: string | null }[];
  readonly warnings: readonly string[];
  readonly blocked: string | null;
  readonly undo: string | null;
  readonly button: string;
  readonly confirm: string | null;
  /** A gentler way to the same end, to preview instead. */
  readonly alternative?: ActionRequest & { readonly label: string };
  /** What agents will be asked, one chat for each. The user must be able to read every one of them. */
  readonly tasks?: readonly Task[];
}
/**
 * What the model thinks should hold here. It comes with a `tool_call_update` of its tool `propose`,
 * in `_meta["codevello/proposal"]`, already checked by the program. Nothing holds yet: a click on
 * `action.label` sends `action` to `actions/preview`, like any other action. A conversation that is
 * opened again has none.
 */
export interface Proposal {
  readonly kind: 'environment' | 'strategy';
  readonly title: string;
  /** The words of the model. */
  readonly why: string;
  /** `repo.saveEnvironment` or `git.saveStrategy`. */
  readonly action: ActionRequest & { readonly label: string };
}
/** What an action answers: words for the user, and what to look at next. */
export interface Outcome {
  readonly text: string;
  readonly url?: string;
  readonly next?: NextStep;
  /** Chats to open now, exactly as the preview showed them. */
  readonly tasks?: readonly Task[];
}
