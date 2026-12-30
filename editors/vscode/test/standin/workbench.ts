// A stand-in for the part of the program behind the workbench: it answers the same methods
// with the same shapes and refuses with the same reasons, from an invented repository that
// it keeps in memory. Tests and the page outside the editor use it; the package never does.
//
// Everything in it is made up: a shop's checkout service on gitlab.example.com that takes
// components from platform/ci-modules and runs where jobs do not reach the internet.

import type {
  ActionRequest,
  Around,
  AroundPlace,
  Branch,
  Environment,
  EnvironmentRules,
  Finding,
  GitStatus,
  GitlabStatus,
  JobLink,
  JobLog,
  JobRun,
  LogMark,
  LogStep,
  MapEdge,
  MapNode,
  MergeRequest,
  NextStep,
  Outcome,
  Overview,
  PipelineDetail,
  PipelineRun,
  PlanAnswers,
  PlanStep,
  Prepared,
  Preview,
  ProtectedRefs,
  RepoMap,
  RunState,
  Strategy,
  StrategyAnswer,
  StrategyPlan,
  Versions,
  VersionUse,
  Works,
  WorksJob,
  WrittenPipeline,
} from '../../src/shared/workbench';
import { branchName } from '../../src/shared/workbenchWords';
import { StandInSync, type SyncScene } from './sync';
import { distanceOf, moduleOf, templateAction, templateMap, templateOf, templateState } from './template';
import type { Here, TemplateOption } from './template';
import { DOWNSTREAM_PIPELINE, NO_TERRAFORM, PLAN_JOBS, planOf, terraformMap, terraformOf, terraformUses, versionChange, writtenIn } from './terraform';
import type { TerraformState } from './terraform';

export interface StandInOptions {
  /** Whether a token is stored. With `read`, one that may only look. */
  readonly signedIn?: boolean | 'read';
  readonly offline?: boolean;
  /** The folder is no Git repository. */
  readonly noGit?: boolean;
  /** The repository has no remote on a GitLab server. */
  readonly noGitlab?: boolean;
  /** A repository with nothing in it yet: no pipeline file, no versions, one branch. */
  readonly empty?: boolean;
  /** This many repositories in the folder, for a map that has to stay quick. */
  readonly huge?: number;
  /** This many jobs in the pipeline of the map, with images and registries to match: a large repository. */
  readonly jobs?: number;
  /** A small repository: four jobs in four stages, one image that is built, no Terraform. */
  readonly small?: boolean;
  /** Areas the program does not have, as an older one: `repo`, `git`, `gitlab`, `actions`. */
  readonly missing?: readonly string[];
  /** The next change is refused once because something moved since it was shown. */
  readonly changeOnce?: boolean;
  /** How long every answer takes, in milliseconds. */
  readonly delay?: number;
  /** The branch one is on, in place of the feature branch: `test` shows what protection does. */
  readonly branch?: string;
  /** The next replacement of a version stops after its first step, as when the server goes away. */
  readonly halfway?: boolean;
  /** How far the running pipeline has come already: from 2 on it has failed. */
  readonly looks?: number;
  /** Somebody else has just started a pipeline on `dev`: it is the newest run from now on. */
  readonly newRun?: boolean;
  /** The running pipeline stays where it is, however often it is looked at. */
  readonly holds?: boolean;
  /** The role in the project. A reporter sees the jobs and may not start, retry or cancel them. */
  readonly role?: 'developer' | 'reporter';
  /** The job `unit` runs this many times side by side, as with `parallel`. */
  readonly parallel?: number;
  /** The time it is, in milliseconds. Without it, the morning all dates in here are written for. */
  readonly now?: number;
  /** A plan was saved three days ago, and things have happened since. */
  readonly planSaved?: boolean;
  /** Another window replaces a version right now: doing the same here is refused meanwhile. */
  readonly busy?: boolean;
  /** The repository and those beside it have no Terraform, and no job plans with it. */
  readonly noTerraform?: boolean;
  /** About this many resources in `shop/infrastructure`, up to 5000, for a view that has to stay quick. */
  readonly resources?: number;
  /** Nobody said yet what jobs reach: no rule is saved, for the repository or a folder around it. */
  readonly unanswered?: boolean;
  /** `none`: nobody named a template. `own`: the repository is the template. `missing`: the one that is named is not on this machine. */
  readonly template?: TemplateOption;
}

/** The moment the invented repository is looked at, if nothing else is said. */
export const MORNING = '2031-03-04T09:20:00Z';
export const HOST = 'gitlab.example.com';
export const PROJECT = 'shop/checkout-service';
export const BRANCH = 'feature/SHOP-412-retry-payments';
export const PIPELINE_FILE = '.gitlab-ci.yml';
/** The file the project of a run needs for the places named here to open. */
export const PIPELINE_TEXT = `stages: [build, test, package, deploy]

include:
  - component: gitlab.example.com/platform/ci-modules/build@1.4.0
  - component: gitlab.example.com/platform/ci-modules/deploy@~latest
  - project: platform/ci-templates
    file: /jobs/node.yml

default:
  image: registry.example.com/docker/node:22

compile:
  stage: build
  script:
    - npm ci
    - npm run build
  artifacts:
    paths: [dist/]

lint:
  stage: build
  script:
    - npm run lint

unit:
  stage: test
  needs: [compile]
  script:
    - npm test

contract:
  stage: test
  image: python:3.12
  script:
    - pip install schemathesis
    - schemathesis run openapi.yml

browser:
  stage: test
  when: manual
  script:
    - npm run test:browser
`;

/** An error as the program answers it: a code, words for the user and a reason for the editor. */
export class Refusal extends Error {
  readonly data: Record<string, unknown>;

  constructor(
    readonly code: number,
    message: string,
    reason?: string,
    more: Record<string, unknown> = {},
  ) {
    super(message);
    this.name = 'Refusal';
    this.data = reason === undefined ? more : { reason, ...more };
  }
}

const refused = (reason: string, message: string, more: Record<string, unknown> = {}): Refusal => new Refusal(-32000, message, reason, more);

const STRATEGY: Strategy = {
  kind: 'stages',
  name: 'dev, test, main',
  stages: ['dev', 'test', 'main'],
  startFrom: 'dev',
  names: [
    { label: 'Feature', template: 'feature/{ticket}-{text}' },
    { label: 'Fix', template: 'fix/{ticket}-{text}' },
    { label: 'Anything else', template: 'chore/{text}' },
  ],
  mergeRequest: { title: '{ticket}: {text}', draft: false, removeBranch: true, squash: false },
  versions: { from: 'tags', branch: 'main', pattern: '{major}.{minor}.{patch}' },
  summary: 'Work starts from dev and goes on through test to main. A version is a tag on main.',
};

const TRUNK: Strategy = { ...STRATEGY, kind: 'trunk', name: 'main only', stages: ['main'], startFrom: 'main', summary: 'Work starts from main and goes back into it.' };

interface Job {
  readonly id: number;
  readonly name: string;
  readonly stage: string;
  /** Its states, one for each time the pipeline was looked at; the last one stays. */
  readonly states: readonly RunState[];
  readonly allowFailure?: boolean;
  readonly failure?: string;
  /** It is there only if the repository has Terraform. */
  readonly terraform?: true;
}

/** The run somebody else starts with `newRun`. */
const NEW_RUN = 8131;

const TESTS = ['a cart keeps its lines', 'a voucher is taken off once', 'tax is rounded per line', 'an empty cart cannot be paid', 'a payment is tried again', 'a refund names its payment', 'an address without a country is refused'];

/** A line of a log nobody wrote down: what a test runner says, one test after the other. */
function madeUpLine(number: number): string {
  if (number % 23 === 0) {
    return `npm warn deprecated left-shim@1.${number % 9}.0: use the platform instead`;
  }
  return `ok ${number} - ${TESTS[number % TESTS.length] ?? 'a test'} (${(number * 7) % 41} ms)`;
}

function madeUpMark(number: number): LogMark {
  return number % 23 === 0 ? { kind: 'warning', runs: [{ from: 4, to: 8, fg: 3, bold: true }] } : { runs: [{ from: 0, to: 2, fg: 2 }] };
}

/** The newest version of the build component there is. */
const NEWEST_BUILD = '1.6.0';

const JOBS: readonly Job[] = [
  { id: 9101, name: 'compile', stage: 'build', states: ['success'] },
  { id: 9102, name: 'lint', stage: 'build', states: ['success'] },
  { id: 9103, name: 'unit', stage: 'test', states: ['running', 'running', 'failed'], failure: 'A command in the script failed.' },
  { id: 9104, name: 'contract', stage: 'test', states: ['pending', 'running', 'failed'], failure: 'The runner could not set up the job.' },
  { id: 9105, name: 'browser', stage: 'test', states: ['manual'] },
  { id: 9106, name: 'build-image', stage: 'package', states: ['created', 'created', 'skipped'] },
  { id: 9107, name: 'deploy-dev', stage: 'deploy', states: ['created', 'created', 'skipped'] },
  { id: PLAN_JOBS.dev, name: 'plan:dev', stage: 'plan', states: ['success'], terraform: true },
  { id: PLAN_JOBS.test, name: 'plan:test', stage: 'plan', states: ['success'], terraform: true },
  { id: PLAN_JOBS.prod, name: 'plan:prod', stage: 'plan', states: ['success'], terraform: true },
  { id: PLAN_JOBS.apply, name: 'apply:prod', stage: 'deploy', states: ['manual'], terraform: true },
];

/** The version after this one, a patch further. */
function nextPatch(version: string): string {
  const found = /^(\D*\d+\.\d+\.)(\d+)$/.exec(version);
  return found === null ? `${version}.1` : `${found[1] ?? ''}${Number(found[2]) + 1}`;
}

export class StandIn {
  private options: StandInOptions;
  private signedIn: boolean | 'read';
  private branch = BRANCH;
  private behind = 2;
  private unpushed = 3;
  private looks = 0;
  /** Lines the running job has written since its log was looked at first. */
  private logLines = 0;
  private serial = 0;
  private extraBranches: string[] = [];
  private tags = ['2.8.0', '2.7.3', '2.7.2'];
  private buildVersion = '1.4.0';
  /** The versions of modules and providers that `repo.changeVersion` wrote, by the id of the use. */
  private readonly terraformVersions: Record<string, string> = {};
  private template = templateState();
  private rules: EnvironmentRules = { name: 'Company network', internet: 'no', registries: ['registry.example.com/docker'] };
  private shared = false;
  private changeOnce: boolean;
  private halfway: boolean;
  private readonly prepared = new Map<string, { preview: Preview; request: ActionRequest; cwd: string; run: () => Outcome }>();
  /** The plan as it was last saved, and what holds of it: answers, the way chosen, steps said to be done. */
  private plan: { answers: PlanAnswers; choice?: string; done: string[]; savedAt?: string } = { answers: {}, done: [] };
  private strategySaved = false;
  /** How the checkout stands against the server, and what was put right meanwhile. */
  private readonly synced = new StandInSync();
  /** The repository beside this one that followed `main` takes a version now. */
  private followerMoved = false;
  /** The methods of requests that were called off while they were answered. */
  readonly calledOff: string[] = [];
  /** Every call, for a test that asks what the page did. Tokens are never kept. */
  readonly calls: { readonly method: string; readonly params: Record<string, unknown> }[] = [];

  constructor(options: StandInOptions = {}) {
    this.options = options;
    this.signedIn = options.signedIn ?? true;
    this.changeOnce = options.changeOnce === true;
    this.halfway = options.halfway === true;
    this.branch = options.branch ?? BRANCH;
    this.looks = options.looks ?? 0;
    this.template = templateState(options.template);
    if (options.unanswered === true) {
      this.rules = {};
    }
    if (options.planSaved === true) {
      this.plan = { answers: { role: 'shared', review: 'own' }, choice: 'versions', done: [], savedAt: '2031-03-01T09:20:00Z' };
    }
    if (options.empty === true) {
      this.branch = 'main';
      this.behind = 0;
      this.unpushed = 0;
      this.tags = [];
    }
  }

  /** Changes what the stand-in is like while a page is open, as when the network goes away. */
  set(options: StandInOptions): void {
    this.options = { ...this.options, ...options };
    if (options.signedIn !== undefined) {
      this.signedIn = options.signedIn;
    }
    if (options.changeOnce !== undefined) {
      this.changeOnce = options.changeOnce;
    }
    if (options.halfway !== undefined) {
      this.halfway = options.halfway;
    }
    if (options.looks !== undefined) {
      this.looks = options.looks;
      this.logLines = 0;
    }
    if (options.branch !== undefined) {
      this.branch = options.branch;
    }
    if (options.template !== undefined) {
      this.template = templateState(options.template);
    }
  }

  async call(method: string, params: Record<string, unknown>, calledOff?: AbortSignal): Promise<unknown> {
    // What was asked is kept for the tests to look at, without the one secret.
    const kept = Object.fromEntries(Object.entries(params).filter(([key]) => key !== 'token'));
    this.calls.push({ method, params: kept });
    const wait = this.options.delay ?? 0;
    // As the program does: a request that is called off ends at once, and says so. A change
    // that runs, and signing in or out, are finished whatever is asked.
    const lasting = method === 'actions/run' || method === 'gitlab/signIn' || method === 'gitlab/signOut';
    const signal = lasting ? undefined : calledOff;
    if (wait > 0) {
      await new Promise<void>((done) => {
        const timer = setTimeout(done, wait);
        signal?.addEventListener('abort', () => (clearTimeout(timer), done()), { once: true });
      });
    }
    if (signal?.aborted === true) {
      this.calledOff.push(method);
      throw new Refusal(-32800, 'The request was called off.', 'cancelled');
    }
    const [area = '', ...rest] = method.split('/');
    const action = rest.join('/');
    const cwd = typeof params['cwd'] === 'string' ? params['cwd'] : '';
    if (cwd === '' || this.options.missing?.includes(area) === true) {
      throw new Refusal(-32601, `Method not found: _codevello/${method}`);
    }
    // What goes over the wire is text: an answer never shares anything with what is kept here.
    const text = JSON.stringify(this.answer(area, action, params, cwd));
    // The invented repository lives on one morning. For a picture, that morning is today.
    const now = this.options.now;
    const moved = now === undefined ? text : text.replace(/"(20\d\d-\d\d-\d\dT\d\d:\d\d:\d\dZ)"/g, (_, time: string) => JSON.stringify(new Date(Date.parse(time) + now - Date.parse(MORNING)).toISOString()));
    return JSON.parse(moved) as unknown;
  }

  private answer(area: string, action: string, params: Record<string, unknown>, cwd: string): unknown {
    if (area !== 'gitlab' && area !== 'actions' && this.options.noGit === true && !(area === 'repo' && action === 'environment')) {
      throw refused('no_repository', 'This folder is not a Git repository.');
    }
    switch (`${area}/${action}`) {
      case 'repo/overview':
        return this.overview(cwd);
      case 'repo/environment':
        return this.environment(cwd);
      case 'repo/map':
        return this.map(cwd, params['scope'] === 'folder');
      case 'repo/pipeline':
        return this.written(cwd);
      case 'repo/versions':
        return this.versions(cwd);
      case 'repo/terraform':
        return this.hasTerraform() ? terraformOf(cwd, this.terraformState()) : NO_TERRAFORM;
      case 'repo/template':
        return templateOf(this.here(cwd), typeof params['with'] === 'string' ? params['with'] : undefined);
      case 'repo/distance':
        return distanceOf(this.here(cwd), typeof params['with'] === 'string' ? params['with'] : undefined);
      case 'repo/module':
        return moduleOf(this.here(cwd), params);
      case 'git/status':
        return this.status();
      case 'git/strategy':
        return this.strategy();
      case 'git/strategy/plan':
        return this.planned(cwd, params);
      case 'git/branches':
        return this.branches();
      case 'git/sync':
        return this.synced.answer(this.syncScene());
      case 'gitlab/status':
        return this.gitlab();
      case 'gitlab/signIn':
        return this.signIn(String(params['host']), String(params['token']));
      case 'gitlab/signOut':
        this.signedIn = false;
        return this.gitlab();
      case 'gitlab/pipelines':
        this.server('read_api');
        return this.options.empty === true ? [] : this.runs();
      case 'gitlab/pipeline':
        this.server('read_api');
        return this.pipeline(Number(params['id']));
      case 'gitlab/plan': {
        this.server('read_api');
        if (!this.hasTerraform()) {
          return { ...(typeof params['pipeline'] === 'number' ? { pipeline: params['pipeline'] } : {}), plans: [], notes: [] };
        }
        const plans = planOf(cwd, params, this.terraformState());
        if (typeof plans === 'string') {
          throw refused('other', plans);
        }
        return plans;
      }
      case 'gitlab/log':
        this.server('read_api');
        return this.log(Number(params['job']), typeof params['from'] === 'number' ? params['from'] : undefined, typeof params['lines'] === 'number' ? params['lines'] : 40, typeof params['find'] === 'string' && params['find'] !== '' ? params['find'] : undefined);
      case 'gitlab/refs':
        this.server('read_api');
        return this.refs();
      case 'gitlab/mergeRequests':
        this.server('read_api');
        return this.mergeRequests();
      case 'actions/preview':
        return this.preview(params as ActionRequest, cwd);
      case 'actions/run':
        return this.run(String(params['id']), typeof params['confirm'] === 'string' ? params['confirm'] : undefined, cwd);
      default:
        throw new Refusal(-32601, `Method not found: _codevello/${area}/${action}`);
    }
  }

  /** What the comparison with the server rests on. It never refuses: it says why the server was not asked. */
  private syncScene(): SyncScene {
    const unseen =
      this.options.noGitlab === true
        ? { reason: 'no_remote', message: 'The remote of this repository is not a project on a server.' }
        : this.options.offline === true
          ? { reason: 'offline', message: `${HOST} cannot be reached. What is local still works.` }
          : this.signedIn === false
            ? { reason: 'signed_out', message: `You are not signed in to ${HOST}, so the server was not asked.` }
            : undefined;
    return { host: HOST, branch: this.branch, unpushed: this.unpushed, tags: this.tags, extraBranches: this.extraBranches, empty: this.options.empty === true, ...(unseen === undefined ? {} : { unseen }), acts: this.signedIn === true };
  }

  /** Refuses what needs the server when it cannot be reached or the token does not allow it. */
  private server(scope: 'read_api' | 'api'): void {
    if (this.options.noGitlab === true) {
      throw refused('other', 'This repository has no remote on a GitLab server.');
    }
    if (this.options.offline === true) {
      throw refused('offline', `${HOST} cannot be reached. What is local still works.`);
    }
    if (this.signedIn === false) {
      throw refused('signed_out', `Sign in to ${HOST} to see this.`, { scope });
    }
    if (scope === 'api' && this.signedIn === 'read') {
      throw refused('forbidden', 'The token may only read. To do this it needs the scope `api`.', { scope: 'api' });
    }
  }

  private hasTerraform(): boolean {
    return this.options.noTerraform !== true && this.options.empty !== true && this.options.small !== true;
  }

  private terraformState(): TerraformState {
    return { versions: this.terraformVersions, ...(this.options.resources === undefined ? {} : { resources: this.options.resources }) };
  }

  /** What the answers about templates and modules depend on. */
  private here(cwd: string): Here {
    return { cwd, buildVersion: this.buildVersion, ...(this.hasTerraform() ? { postgres: writtenIn(this.terraformState()).postgres } : {}), state: this.template, refused };
  }

  private place(cwd: string, line?: number): { path: string; line?: number } {
    const separator = cwd.includes('\\') ? '\\' : '/';
    return { path: `${cwd}${separator}${PIPELINE_FILE}`, ...(line === undefined ? {} : { line }) };
  }

  private findings(cwd: string): Finding[] {
    if (this.options.empty === true) {
      return [];
    }
    return [
      {
        id: 'image-not-reachable',
        severity: 'error',
        text: 'The job `contract` uses `python:3.12`, which comes from docker.io. Jobs here do not reach the internet, so it cannot be pulled.',
        place: this.place(cwd, 33),
        fix: { kind: 'repo.changeVersion', use: 'image:python', to: 'registry.example.com/docker/python:3.12', label: 'Use registry.example.com/docker/python:3.12' },
      },
      ...(this.buildVersion === '1.4.0'
        ? [{ id: 'component-outdated', severity: 'warning' as const, text: '`platform/ci-modules/build` is at 1.4.0, the newest is 1.6.0.', place: this.place(cwd, 4), fix: { kind: 'repo.changeVersion' as const, use: 'component:build', to: '1.6.0', label: 'Change to 1.6.0' } }]
        : []),
      { id: 'moving-version', severity: 'note', text: '`platform/ci-modules/deploy` moves with every new version: a pipeline can change without a change here.', place: this.place(cwd, 5) },
    ];
  }

  private overview(cwd: string): Overview {
    const empty = this.options.empty === true;
    return {
      name: 'checkout-service',
      ...(this.options.noGitlab === true ? {} : { project: PROJECT, host: HOST }),
      kind: 'application',
      kindCertainty: 'guessed',
      description: 'Takes orders to payment.',
      environment: this.environment(cwd),
      ...(empty ? {} : { version: this.tags[0] ?? '2.8.0' }),
      counts: empty ? { jobs: 0, includes: 0, outdated: 0, users: 0 } : { jobs: JOBS.filter((job) => job.terraform !== true || this.hasTerraform()).length, includes: 3, outdated: this.uses(cwd).filter((use) => use.state === 'outdated').length, users: 2 },
      findings: this.findings(cwd),
    };
  }

  private environment(cwd: string): Environment {
    const outer = cwd.replace(/[\\/][^\\/]+$/, '');
    if (this.options.unanswered === true && Object.keys(this.rules).length === 0) {
      return { rules: {}, origins: {}, layers: [], suggested: { registries: ['registry.example.com/docker'], internet: 'no' }, around: this.around(cwd) };
    }
    return {
      rules: { ...this.rules, reachable: this.rules.reachable ?? ['npm.example.com'] },
      origins: { name: 'private', internet: 'private', registries: this.shared ? 'shared' : 'private', reachable: this.rules.reachable === undefined ? 'guessed' : 'private' },
      layers: [
        { folder: outer, origin: 'private', rules: { name: this.rules.name ?? 'Company network', internet: this.rules.internet ?? 'no' } },
        { folder: cwd, origin: this.shared ? 'shared' : 'private', rules: { registries: this.rules.registries ?? [] } },
      ],
      suggested: { registries: ['registry.example.com/docker'], reachable: ['npm.example.com'], internet: 'no' },
      around: this.around(cwd),
    };
  }

  /** What the files name around the jobs, and whether the rules let a job get there. */
  private around(cwd: string): Around {
    if (this.options.empty === true) {
      return { places: [], runners: [], untagged: 0, targets: [], variables: [], findings: [], jobs: 0, incomplete: false };
    }
    const { internet, registries } = this.rules;
    const reachable = this.rules.reachable ?? (this.options.unanswered === true ? [] : ['npm.example.com']);
    const open: Pick<AroundPlace, 'reach' | 'why'> =
      internet === 'yes'
        ? { reach: 'yes', why: 'Jobs here reach the internet.' }
        : internet === 'proxy'
          ? { reach: 'unknown', why: 'Jobs here go through a proxy. Whether it lets this through is not known.' }
          : internet === 'no'
            ? { reach: 'unknown', why: 'Jobs here do not reach the internet, and nobody said whether this is inside your network.' }
            : { reach: 'unknown', why: 'Nobody said yet what jobs here reach.' };
    const listed = (host: string): boolean => (registries ?? []).some((entry) => entry === host || entry.startsWith(`${host}/`));
    const failing = this.findings(cwd).filter((finding) => finding.id === 'image-not-reachable' && (registries !== undefined || internet === 'no'));
    const outside = failing.length > 0;
    const places: AroundPlace[] = [
      { kind: 'registry', name: 'docker.io', ...(outside ? { reach: 'no' as const, why: registries !== undefined ? 'It is not among the registries images may come from.' : 'It is on the internet, which jobs here do not reach.' } : open), takes: [{ name: 'python:3.12', blocked: outside, place: this.place(cwd, 33) }], more: 0 },
      { kind: 'registry', name: 'registry.example.com', ...(listed('registry.example.com') ? { reach: 'yes' as const, why: 'It is among the registries images may come from.' } : registries !== undefined ? { reach: 'no' as const, why: 'It is not among the registries images may come from.' } : open), takes: [{ name: 'registry.example.com/docker/node:22', blocked: false, place: this.place(cwd, 12) }], more: 0 },
      { kind: 'index', name: 'npm.example.com', ...(reachable.includes('npm.example.com') ? { reach: 'yes' as const, why: 'It is among the hosts jobs reach.' } : open), takes: [], more: 0 },
      { kind: 'index', name: 'pypi.org', ...(reachable.includes('pypi.org') ? { reach: 'yes' as const, why: 'It is among the hosts jobs reach.' } : internet === 'no' ? { reach: 'no' as const, why: 'It is a package index on the internet, which jobs here do not reach.' } : open), takes: [], more: 0 },
      { kind: 'web', name: 'templates.example.com', reach: 'unknown', why: 'The server fetches a file of the pipeline from there, not a job. The rules for jobs say nothing about it.', takes: [], more: 0 },
    ];
    const order = { no: 0, unknown: 1, yes: 2 };
    return {
      places: places.sort((one, other) => order[one.reach] - order[other.reach]),
      runners: [{ tag: 'docker', jobs: ['build-image'], more: 0 }],
      untagged: this.hasTerraform() ? 12 : 8,
      targets: [
        { name: 'dev', jobs: ['deploy-dev'], more: 0, stacks: this.hasTerraform() ? ['infra/stacks/dev'] : [], certainty: 'read' },
        { name: 'test', jobs: ['deploy-test'], more: 0, stacks: this.hasTerraform() ? ['infra/stacks/test'] : [], certainty: 'read' },
        { name: 'production', jobs: ['deploy-production'], more: 0, stacks: [], certainty: 'read' },
        ...(this.hasTerraform() ? [{ name: 'prod', jobs: ['apply:prod'], more: 0, stacks: ['infra/stacks/prod'], certainty: 'guessed' as const }] : []),
      ],
      // Names only. A stand-in has no values either: nothing here could show one.
      variables: [
        { name: 'DEPLOY_TOKEN', given: 'nowhere', jobs: ['deploy-dev', 'deploy-test', 'deploy-production'], more: 0, certainty: 'guessed' },
        { name: 'SONAR_HOST_URL', given: 'nowhere', jobs: ['lint'], more: 0, certainty: 'guessed' },
        { name: 'NODE_ENV', given: 'file', jobs: ['compile', 'unit'], more: 0, place: this.place(cwd, 8), certainty: 'guessed' },
        { name: 'REPORT_DIR', given: 'file', jobs: ['unit'], more: 0, place: this.place(cwd, 9), certainty: 'guessed' },
      ],
      findings: failing,
      jobs: this.hasTerraform() ? 13 : 9,
      incomplete: false,
    };
  }

  private map(cwd: string, folder: boolean): RepoMap {
    if (this.options.empty === true) {
      return { scope: folder ? 'folder' : 'repository', nodes: [{ id: 'repo:checkout', kind: 'repository', label: PROJECT, folder: cwd, repositoryKind: 'application', certainty: 'read', findings: [] }], edges: [], findings: [], truncated: false };
    }
    const at = (line: number): { path: string; line?: number }[] => [this.place(cwd, line)];
    const nodes: MapNode[] = [
      { id: 'repo:checkout', kind: 'repository', label: PROJECT, detail: 'Takes orders to payment.', folder: cwd, repositoryKind: 'application', version: this.tags[0] ?? '2.8.0', certainty: 'read', findings: this.findings(cwd).filter((finding) => finding.severity === 'error') },
      { id: 'component:build', kind: 'component', label: 'platform/ci-modules/build', detail: 'Builds and pushes the image of a service.', version: this.buildVersion, certainty: 'read', findings: this.findings(cwd).filter((finding) => finding.id === 'component-outdated') },
      { id: 'component:deploy', kind: 'component', label: 'platform/ci-modules/deploy', detail: 'Deploys an image to a stage.', version: '~latest', certainty: 'read', findings: [] },
      { id: 'repo:templates', kind: 'repository', label: 'platform/ci-templates', detail: 'Jobs for Node.js projects.', repositoryKind: 'library', certainty: 'read', findings: [] },
      { id: 'package:orders', kind: 'package', label: '@shop/orders-sdk', version: '2.3.1', certainty: 'read', findings: [] },
      { id: 'image:node', kind: 'image', label: 'registry.example.com/docker/node', detail: 'registry.example.com', certainty: 'read', findings: [] },
      { id: 'image:docker', kind: 'image', label: 'registry.example.com/docker/docker', detail: 'registry.example.com', certainty: 'read', findings: [] },
      { id: 'image:python', kind: 'image', label: 'python', detail: 'docker.io', certainty: 'read', findings: [{ id: 'image-not-reachable', severity: 'error', text: 'Comes from docker.io, which jobs here do not reach.', place: this.place(cwd, 33) }] },
      { id: 'image:checkout', kind: 'image', label: 'registry.example.com/shop/checkout-service', detail: 'registry.example.com', certainty: 'read', findings: [] },
      { id: 'registry:internal', kind: 'registry', label: 'registry.example.com', detail: 'Images and packages inside the company network.', certainty: 'stated', findings: [] },
      { id: 'registry:docker', kind: 'registry', label: 'docker.io', certainty: 'read', findings: [] },
      { id: 'registry:npm', kind: 'registry', label: 'npm.example.com', certainty: 'read', findings: [] },
      { id: 'repo:deploy-config', kind: 'repository', label: 'shop/deploy-config', detail: 'Its pipeline is started when an image is published.', repositoryKind: 'infrastructure', certainty: 'guessed', findings: [] },
      { id: 'internet:pypi', kind: 'internet', label: 'pypi.org', certainty: 'guessed', findings: [] },
    ];
    const behind = this.buildVersion !== NEWEST_BUILD;
    const edges: MapEdge[] = [
      { from: 'repo:checkout', to: 'component:build', kind: 'component', label: `@${this.buildVersion}`, pin: 'pinned', state: behind ? 'outdated' : 'current', newest: NEWEST_BUILD, places: at(4), certainty: 'read' },
      { from: 'repo:checkout', to: 'component:deploy', kind: 'component', label: '@~latest', pin: 'moving', state: 'moving', newest: '1.2.0', places: at(5), certainty: 'read' },
      { from: 'repo:checkout', to: 'repo:templates', kind: 'includes', label: 'default branch', pin: 'moving', state: 'moving', places: at(6), certainty: 'read' },
      { from: 'repo:checkout', to: 'package:orders', kind: 'package', label: '^2.3.0', pin: 'moving', state: 'current', newest: '2.4.0', places: [{ path: this.place(cwd).path.replace(PIPELINE_FILE, 'package.json'), line: 14 }], certainty: 'read' },
      { from: 'repo:checkout', to: 'image:node', kind: 'image', label: '22', pin: 'pinned', places: at(10), certainty: 'read' },
      { from: 'repo:checkout', to: 'image:docker', kind: 'image', label: '27', pin: 'pinned', places: at(40), certainty: 'read' },
      { from: 'repo:checkout', to: 'image:python', kind: 'image', label: '3.12', pin: 'pinned', blocked: true, places: at(33), certainty: 'read' },
      { from: 'image:node', to: 'registry:internal', kind: 'reaches', places: [], certainty: 'read' },
      { from: 'image:docker', to: 'registry:internal', kind: 'reaches', places: [], certainty: 'read' },
      { from: 'image:python', to: 'registry:docker', kind: 'reaches', places: [], certainty: 'read' },
      { from: 'image:python', to: 'internet:pypi', kind: 'reaches', blocked: true, label: 'pip install', places: at(35), certainty: 'guessed' },
      { from: 'repo:checkout', to: 'registry:npm', kind: 'reaches', places: [], certainty: 'read' },
      // Which registry `$CI_REGISTRY_IMAGE` means is concluded from the one who uses the image.
      { from: 'repo:checkout', to: 'image:checkout', kind: 'publishes', label: '$CI_COMMIT_TAG', places: at(41), certainty: 'guessed' },
      { from: 'image:checkout', to: 'registry:internal', kind: 'reaches', places: [], certainty: 'read' },
      { from: 'repo:checkout', to: 'repo:deploy-config', kind: 'triggers', places: at(52), certainty: 'guessed' },
    ];
    if (folder) {
      const extra: [string, string, MapNode['repositoryKind'], string[]][] = [
        ['shop/storefront', 'The shop itself.', 'application', ['component:build', 'component:deploy', 'package:orders', 'image:node']],
        ['shop/orders-sdk', 'Client for the orders service.', 'library', ['repo:templates', 'image:node']],
        ['shop/payments', 'Talks to the payment provider.', 'application', ['component:build', 'component:deploy', 'package:orders']],
        ['shop/search', 'Search over the catalogue.', 'application', ['component:build', 'image:python']],
        ['platform/ci-modules', 'Components every pipeline uses.', 'component', ['image:node']],
        ['platform/base-images', 'Images with the tools jobs need.', 'infrastructure', ['registry:internal']],
        ['platform/runner-fleet', 'The runners.', 'infrastructure', ['repo:base-images']],
      ];
      for (const [label, detail, repositoryKind, uses] of extra) {
        const id = `repo:${label.split('/')[1] ?? label}`;
        nodes.push({ id, kind: 'repository', label, detail, folder: `${cwd.replace(/[\\/][^\\/]+$/, '')}/${label.split('/')[1] ?? ''}`, ...(repositoryKind === undefined ? {} : { repositoryKind }), certainty: 'read', findings: [] });
        for (const to of uses) {
          const old = (label === 'shop/payments' && to === 'component:build') || (label === 'shop/storefront' && to === 'package:orders');
          const version = to === 'component:build' ? (old ? '1.3.2' : NEWEST_BUILD) : to === 'component:deploy' ? (label === 'shop/payments' ? '~latest' : '1.2.0') : to === 'package:orders' ? (old ? '2.1.0' : '2.4.0') : to === 'image:node' ? (label === 'shop/orders-sdk' ? '20' : '22') : to === 'image:python' ? '3.12' : undefined;
          const moving = version === '~latest' || version === undefined;
          edges.push({ from: id, to, kind: to.startsWith('component') ? 'component' : to.startsWith('package') ? 'package' : to.startsWith('image') ? 'image' : 'includes', ...(version === undefined ? {} : { label: version }), pin: moving ? 'moving' : 'pinned', ...(to.startsWith('image') ? {} : { state: old ? ('outdated' as const) : moving ? ('moving' as const) : ('current' as const) }), ...(to === 'component:build' ? { newest: NEWEST_BUILD } : to === 'package:orders' ? { newest: '2.4.0' } : {}), places: [], certainty: 'read' });
        }
      }
      edges.push({ from: 'repo:storefront', to: 'image:checkout', kind: 'image', label: '2.8.0', pin: 'pinned', places: [], certainty: 'read' }, { from: 'repo:search', to: 'image:checkout', kind: 'image', label: 'latest', pin: 'moving', state: 'moving', places: [], certainty: 'read' });
      edges.push({ from: 'repo:orders-sdk', to: 'package:orders', kind: 'publishes', places: [], certainty: 'read' }, { from: 'repo:ci-modules', to: 'component:build', kind: 'publishes', places: [], certainty: 'read' }, { from: 'repo:ci-modules', to: 'component:deploy', kind: 'publishes', places: [], certainty: 'read' });
      const many = this.options.huge ?? 0;
      const spaces = ['shop', 'platform', 'billing', 'logistics', 'data', 'identity', 'mobile', 'internal-tools'];
      const words = ['api', 'worker', 'gateway', 'sync', 'reports', 'mailer', 'importer', 'console', 'events', 'cache'];
      for (let index = 0; index < many; index += 1) {
        const space = spaces[index % spaces.length] ?? 'shop';
        const id = `repo:generated-${index}`;
        nodes.push({ id, kind: 'repository', label: `${space}/${words[index % words.length] ?? 'service'}-${Math.floor(index / words.length) + 1}`, repositoryKind: index % 7 === 0 ? 'library' : 'application', certainty: 'read', findings: index % 23 === 0 ? [{ id: 'component-outdated', severity: 'warning', text: 'Uses an outdated component.' }] : [] });
        edges.push(index % 3 === 0 ? { from: id, to: 'component:deploy', kind: 'component', label: '~latest', pin: 'moving', state: 'moving', places: [], certainty: 'read' } : { from: id, to: 'component:build', kind: 'component', label: index % 4 === 1 ? '1.4.0' : NEWEST_BUILD, pin: 'pinned', state: index % 4 === 1 ? 'outdated' : 'current', newest: NEWEST_BUILD, places: [], certainty: 'read' });
        if (index % 2 === 0) {
          edges.push({ from: id, to: 'image:node', kind: 'image', label: index % 6 === 0 ? '20' : '22', pin: 'pinned', places: [], certainty: 'read' });
        }
        if (index % 5 === 0) {
          edges.push({ from: id, to: 'package:orders', kind: 'package', label: '^2.3.0', pin: 'moving', state: 'current', newest: '2.4.0', places: [], certainty: index % 10 === 0 ? 'guessed' : 'read' });
        }
        if (index % 11 === 0 && index > 0) {
          edges.push({ from: id, to: `repo:generated-${index - 1}`, kind: 'triggers', places: [], certainty: 'guessed' });
        }
      }
    }
    if (folder) {
      const template = templateMap(cwd);
      nodes.push(...template.nodes);
      edges.push(...template.edges);
    }
    if (this.hasTerraform()) {
      const terraform = terraformMap(cwd, folder, 'repo:checkout', this.terraformState());
      nodes.push(...terraform.nodes);
      edges.push(...terraform.edges);
    }
    if (folder) {
      return { scope: 'folder', nodes, edges, findings: this.findings(cwd), truncated: false };
    }
    // Who makes what this repository takes is on its map too, as far as it is known.
    nodes.push({ id: 'repo:ci-modules', kind: 'repository', label: 'platform/ci-modules', detail: 'Components every pipeline uses.', repositoryKind: 'component', certainty: 'read', findings: [] }, { id: 'repo:orders-sdk', kind: 'repository', label: 'shop/orders-sdk', detail: 'Client for the orders service.', repositoryKind: 'library', certainty: 'read', findings: [] });
    edges.push({ from: 'repo:ci-modules', to: 'component:build', kind: 'publishes', places: [], certainty: 'read' }, { from: 'repo:ci-modules', to: 'component:deploy', kind: 'publishes', places: [], certainty: 'read' }, { from: 'repo:orders-sdk', to: 'package:orders', kind: 'publishes', places: [], certainty: 'guessed' });
    if (this.options.small === true) {
      // Nothing that is out of reach, and no other repository that is started.
      const gone = new Set(['image:python', 'registry:docker', 'internet:pypi', 'repo:deploy-config']);
      const works = this.works(cwd, nodes, edges);
      const link = (job: WorksJob): WorksJob => ({ ...job, links: job.links.filter((one) => !gone.has(one.to)) });
      return { scope: 'repository', nodes: nodes.filter((node) => !gone.has(node.id)), edges: edges.filter((edge) => !gone.has(edge.from) && !gone.has(edge.to)), findings: [], truncated: false, works: { ...works, stages: works.stages.map((stage) => ({ ...stage, jobs: stage.jobs.map(link) })) } };
    }
    return { scope: 'repository', nodes, edges, findings: this.findings(cwd), truncated: false, works: this.works(cwd, nodes, edges) };
  }

  /** The jobs of the map, each with what it has to do with it. With `jobs`, a pipeline of that size. */
  private works(cwd: string, nodes: MapNode[], edges: MapEdge[]): Works {
    const at = (line: number): { path: string; line?: number } => this.place(cwd, line);
    const node: JobLink = { to: 'image:node', how: 'image', label: '22', certainty: 'read' };
    const terraform = this.hasTerraform();
    const stack = nodes.find((one) => one.kind === 'stack' && one.detail === PROJECT)?.id;
    const delivers = (name: string): JobLink[] => (stack === undefined ? [] : [{ to: stack, how: 'deploys', label: name, certainty: 'guessed' }]);
    const stages: { name: string; jobs: WorksJob[] }[] = [
      {
        name: 'build',
        jobs: [
          { name: 'compile', place: at(12), does: ['builds'], certainty: 'read', manual: false, needs: [], artifacts: ['dist/'], links: [{ to: 'repo:templates', how: 'from', certainty: 'read' }, node, { to: 'package:orders', how: 'installs', certainty: 'guessed' }] },
          { name: 'lint', place: at(20), does: ['checks the code'], certainty: 'guessed', manual: false, needs: [], artifacts: [], links: [node] },
        ],
      },
      ...(terraform ? [{ name: 'plan', jobs: ['dev', 'test', 'prod'].map((name): WorksJob => ({ name: `plan:${name}`, does: ['plans what would change'], certainty: 'read', manual: false, needs: [], artifacts: ['infra/plan.json'], plans: name, links: [{ to: 'component:deploy', how: 'from', certainty: 'read' }, ...(stack === undefined ? [] : [{ to: stack, how: 'plans' as const, certainty: 'guessed' as const }])] })) }] : []),
      {
        name: 'test',
        jobs: [
          { name: 'unit', place: at(25), does: ['runs tests'], certainty: 'read', manual: false, needs: ['compile'], artifacts: ['report.xml'], links: [node] },
          { name: 'contract', place: at(31), does: ['runs tests'], certainty: 'guessed', manual: false, needs: [], artifacts: [], links: [{ to: 'image:python', how: 'image', label: '3.12', blocked: true, place: at(33), certainty: 'read' }] },
          { name: 'browser', place: at(36), does: ['runs tests'], certainty: 'guessed', manual: true, needs: [], artifacts: [], links: [node] },
        ],
      },
      {
        name: 'package',
        jobs: [
          {
            name: 'build-image',
            does: ['builds an image'],
            certainty: 'read',
            manual: false,
            needs: ['unit'],
            artifacts: [],
            links: [
              { to: 'component:build', how: 'from', certainty: 'read' },
              { to: 'image:docker', how: 'image', label: '27', certainty: 'read' },
              { to: 'image:checkout', how: 'builds', label: '$CI_COMMIT_TAG', certainty: 'guessed' },
              { to: 'image:checkout', how: 'pushes', label: '$CI_COMMIT_TAG', certainty: 'guessed' },
              { to: 'image:node', how: 'base', label: '22', place: { path: this.place(cwd).path.replace(PIPELINE_FILE, 'Dockerfile'), line: 1 }, certainty: 'guessed' },
            ],
          },
        ],
      },
      {
        name: 'deploy',
        jobs: [
          { name: 'deploy-dev', does: ['deploys'], certainty: 'read', manual: false, needs: ['build-image'], artifacts: [], environment: 'dev', links: [{ to: 'component:deploy', how: 'from', certainty: 'read' }, ...delivers('dev'), { to: 'repo:deploy-config', how: 'starts', place: at(52), certainty: 'read' }] },
          ...(terraform ? [{ name: 'apply:prod', does: ['applies with Terraform'], certainty: 'read' as const, manual: true, needs: ['plan:prod'], artifacts: [], environment: 'prod', links: [{ to: 'component:deploy', how: 'from' as const, certainty: 'read' as const }, ...delivers('prod')] }] : []),
        ],
      },
    ];
    // A large repository: many jobs in many stages, images from several registries, some built here.
    const many = this.options.jobs ?? 0;
    if (many > 0) {
      const hosts = ['registry.example.com', 'ghcr.example.org', 'harbor.example.net'];
      const tools = ['golang', 'rust', 'maven', 'gradle', 'node', 'python', 'ruby', 'php', 'dotnet', 'alpine', 'debian', 'playwright', 'cypress', 'terraform', 'helm', 'kubectl'];
      hosts.slice(1).forEach((host, index) => nodes.push({ id: `registry:extra-${index}`, kind: 'registry', label: host, certainty: 'read', findings: [] }));
      tools.forEach((tool, index) => {
        const host = hosts[index % hosts.length] ?? 'registry.example.com';
        nodes.push({ id: `image:tool-${index}`, kind: 'image', label: `${host}/tools/${tool}`, detail: host, certainty: 'read', findings: [] });
        edges.push({ from: 'repo:checkout', to: `image:tool-${index}`, kind: 'image', label: `${index + 1}.0`, pin: 'pinned', places: [], certainty: 'read' }, { from: `image:tool-${index}`, to: index % hosts.length === 0 ? 'registry:internal' : `registry:extra-${(index % hosts.length) - 1}`, kind: 'reaches', places: [], certainty: 'read' });
      });
      for (let index = 0; index < 5; index += 1) {
        nodes.push({ id: `image:own-${index}`, kind: 'image', label: `registry.example.com/shop/checkout-${['api', 'worker', 'migrations', 'docs', 'e2e'][index] ?? index}`, detail: 'registry.example.com', certainty: 'read', findings: [] });
        edges.push({ from: 'repo:checkout', to: `image:own-${index}`, kind: 'publishes', places: [], certainty: 'read' }, { from: `image:own-${index}`, to: 'registry:internal', kind: 'reaches', places: [], certainty: 'read' });
      }
      for (let index = 0; index < 9; index += 1) {
        nodes.push({ id: `package:npm:lib-${index}`, kind: 'package', label: `@shop/lib-${['auth', 'cart', 'mail', 'tax', 'i18n', 'log', 'http', 'cache', 'flags'][index] ?? index}`, certainty: 'read', findings: [] });
        edges.push({ from: 'repo:checkout', to: `package:npm:lib-${index}`, kind: 'package', label: `^${index + 1}.2.0`, pin: 'moving', state: index % 4 === 0 ? 'outdated' : 'current', places: [], certainty: 'read' });
      }
      for (let index = 0; index < 4; index += 1) {
        nodes.push({ id: `component:extra-${index}`, kind: 'component', label: `platform/ci-modules/${['scan', 'sign', 'notify', 'release'][index] ?? index}`, certainty: 'read', findings: [] });
        edges.push({ from: 'repo:checkout', to: `component:extra-${index}`, kind: 'component', label: `@2.${index}.0`, pin: 'pinned', state: index === 1 ? 'outdated' : 'current', newest: '2.4.0', places: [], certainty: 'read' }, { from: 'repo:ci-modules', to: `component:extra-${index}`, kind: 'publishes', places: [], certainty: 'read' });
      }
      const names = ['prepare', 'build', 'test', 'scan', 'package', 'release', 'deploy', 'verify'];
      const have = stages.reduce((sum, stage) => sum + stage.jobs.length, 0);
      for (let index = 0; index < many - have; index += 1) {
        const name = names[index % names.length] ?? 'test';
        const stage = stages.find((one) => one.name === name) ?? (() => {
          const fresh = { name, jobs: [] as WorksJob[] };
          stages.splice(Math.min(stages.length, names.indexOf(name)), 0, fresh);
          return fresh;
        })();
        const tool = index % tools.length;
        const links: JobLink[] = [{ to: `image:tool-${tool}`, how: 'image', label: `${tool + 1}.0`, certainty: 'read' }];
        if (index % 9 === 0) {
          links.unshift({ to: `component:extra-${index % 4}`, how: 'from', certainty: 'read' });
        }
        if (index % 13 === 0) {
          links.push({ to: `image:own-${index % 5}`, how: 'builds', certainty: 'read' }, { to: `image:own-${index % 5}`, how: 'pushes', certainty: 'read' });
        }
        if (index % 7 === 0) {
          links.push(...[0, 1, 2, 3, 4, 5, 6, 7, 8].map((lib): JobLink => ({ to: `package:npm:lib-${lib}`, how: 'installs', certainty: 'guessed' })));
        }
        stage.jobs.push({ name: `${name}:${tools[tool] ?? 'job'}-${Math.floor(index / tools.length) + 1}`, does: index % 3 === 0 ? ['runs tests'] : [], certainty: 'guessed', manual: index % 17 === 0, needs: [], artifacts: index % 5 === 0 ? ['out/report.xml', 'out/coverage/'] : [], ...(name === 'deploy' ? { environment: ['dev', 'test', 'prod', 'preview'][index % 4] ?? 'dev' } : {}), links });
      }
    }
    if (this.options.small === true) {
      const kept = new Set(['compile', 'unit', 'build-image', 'deploy-dev']);
      return { entry: at(1), stages: stages.map((stage) => ({ ...stage, jobs: stage.jobs.filter((job) => kept.has(job.name)) })).filter((stage) => stage.jobs.length > 0), incomplete: false, cut: false };
    }
    return { entry: at(1), stages, incomplete: false, cut: false };
  }

  private written(cwd: string): WrittenPipeline {
    if (this.options.empty === true) {
      return { stages: [], findings: [], incomplete: false };
    }
    const here = (line: number): { place: { path: string; line?: number } } => ({ place: this.place(cwd, line) });
    return {
      entry: this.place(cwd, 1),
      stages: [
        {
          name: 'build',
          jobs: [
            { name: 'compile', ...here(12), image: 'registry.example.com/docker/node:22', needs: [], artifacts: ['dist/'], when: ['on every push'], tags: [] },
            { name: 'lint', ...here(20), image: 'registry.example.com/docker/node:22', needs: [], artifacts: [], when: ['on every push'], tags: [] },
          ],
        },
        ...(this.hasTerraform() ? [{ name: 'plan', jobs: ['dev', 'test', 'prod'].map((stage) => ({ name: `plan:${stage}`, from: 'platform/ci-modules/deploy@~latest', needs: [], artifacts: ['infra/plan.json'], when: ['in merge requests', 'on main'], tags: [], environment: stage })) }] : []),
        {
          name: 'test',
          jobs: [
            { name: 'unit', ...here(25), image: 'registry.example.com/docker/node:22', needs: ['compile'], artifacts: ['report.xml'], when: ['on every push'], tags: [] },
            { name: 'contract', ...here(31), image: 'python:3.12', needs: [], artifacts: [], when: ['on every push'], tags: [] },
            { name: 'browser', ...here(38), image: 'registry.example.com/docker/node:22', needs: [], artifacts: [], when: ['by hand'], tags: [] },
          ],
        },
        { name: 'package', jobs: [{ name: 'build-image', from: `platform/ci-modules/build@${this.buildVersion}`, needs: ['compile'], artifacts: ['checkout-service image'], when: ['on dev, test and main'], tags: ['docker'] }] },
        {
          name: 'deploy',
          jobs: [
            { name: 'deploy-dev', from: 'platform/ci-modules/deploy@~latest', needs: ['build-image'], artifacts: [], when: ['on dev'], tags: [], environment: 'dev' },
            { name: 'deploy-test', from: 'platform/ci-modules/deploy@~latest', needs: ['build-image'], artifacts: [], when: ['on test'], tags: [], environment: 'test' },
            { name: 'deploy-production', from: 'platform/ci-modules/deploy@~latest', needs: ['build-image'], artifacts: [], when: ['on main', 'by hand'], tags: [], environment: 'production' },
            ...(this.hasTerraform() ? [{ name: 'apply:prod', from: 'platform/ci-modules/deploy@~latest', needs: ['plan:prod'], artifacts: [], when: ['on main', 'by hand'], tags: [], environment: 'prod' }] : []),
          ],
        },
      ],
      findings: this.findings(cwd).filter((finding) => finding.id === 'image-not-reachable'),
      incomplete: false,
    };
  }

  private uses(cwd: string): VersionUse[] {
    return [
      { id: 'component:build', kind: 'component', name: 'platform/ci-modules/build', written: this.buildVersion, pin: 'tag', newest: '1.6.0', state: this.buildVersion === '1.6.0' ? 'current' : 'outdated', available: ['1.6.0', '1.5.2', '1.5.0', '1.4.1', '1.4.0', '1.3.0'], place: this.place(cwd, 4) },
      { id: 'component:deploy', kind: 'component', name: 'platform/ci-modules/deploy', written: '~latest', pin: 'latest', newest: '3.1.0', state: 'moving', available: ['3.1.0', '3.0.2', '3.0.0', '2.9.4'], place: this.place(cwd, 5) },
      { id: 'include:templates', kind: 'include', name: 'platform/ci-templates', pin: 'none', newest: '0.9.0', state: 'moving', available: ['0.9.0', '0.8.1'], place: this.place(cwd, 6) },
      { id: 'image:node', kind: 'image', name: 'registry.example.com/docker/node', written: '22', pin: 'tag', newest: '22', state: 'current', available: ['22', '20'], place: this.place(cwd, 10) },
      { id: 'image:python', kind: 'image', name: 'python', written: '3.12', pin: 'tag', state: 'unknown', available: [], place: this.place(cwd, 33) },
      { id: 'package:orders', kind: 'package', name: '@shop/orders-sdk', written: '^2.3.0', pin: 'range', newest: '2.4.0', state: 'current', available: ['2.4.0', '2.3.1', '2.3.0'], place: { path: this.place(cwd).path.replace(PIPELINE_FILE, 'package.json'), line: 14 } },
      ...(this.hasTerraform() ? terraformUses(cwd, this.terraformState()) : []),
    ];
  }

  private versions(cwd: string): Versions {
    if (this.options.empty === true) {
      return { uses: [], users: [], usersAreLocalOnly: true };
    }
    const beside = (name: string): string => `${cwd.replace(/[\\/][^\\/]+$/, '')}/${name}`;
    return {
      uses: this.uses(cwd),
      users: [
        { project: 'shop/storefront', folder: beside('storefront'), use: { id: 'user:storefront', kind: 'include', name: PROJECT, written: '2.7.3', pin: 'tag', newest: this.tags[0] ?? '2.8.0', state: 'outdated', available: this.tags, place: { path: `${beside('storefront')}/.gitlab-ci.yml`, line: 8 } } },
        { project: 'shop/deploy-config', folder: beside('deploy-config'), use: { id: 'user:deploy-config', kind: 'include', name: PROJECT, written: 'main', pin: 'branch', state: 'moving', available: this.tags, place: { path: `${beside('deploy-config')}/.gitlab-ci.yml`, line: 3 } } },
      ],
      usersAreLocalOnly: true,
    };
  }

  private next(): NextStep[] {
    if (this.options.empty === true) {
      return [{ text: 'Start a branch for your first change.', why: 'main is the only branch.', action: { kind: 'git.newBranch', text: '', takeChanges: true }, label: 'New Branch' }];
    }
    if (this.branch !== BRANCH) {
      return [{ text: 'Push the new branch so that others can see it.', why: 'It exists only on this machine.', action: { kind: 'git.push' }, label: 'Push Branch' }];
    }
    if (this.behind > 0) {
      return [
        { text: `Bring ${this.behind} new commits of dev into this branch.`, why: `dev has moved on by ${this.behind} commits since this branch started.`, action: { kind: 'git.updateBranch' }, label: 'Update from dev' },
        { text: 'Push your commits.', why: `${this.unpushed} commits are only on this machine.`, action: { kind: 'git.push' }, label: 'Push' },
      ];
    }
    if (this.unpushed > 0) {
      return [{ text: 'Push your commits.', why: `${this.unpushed} commits are only on this machine.`, action: { kind: 'git.push' }, label: `Push ${this.unpushed} Commits` }];
    }
    return [{ text: 'Open a merge request into dev.', why: 'Everything is pushed and the branch is up to date with dev.', action: { kind: 'git.openMergeRequest', to: 'dev' }, label: 'Open Merge Request' }];
  }

  private status(): GitStatus {
    if (this.options.empty === true) {
      return { branch: 'main', head: '0000000', defaultBranch: 'main', changes: { staged: 0, unstaged: 0, untracked: 1, conflicted: 0 }, stages: [], next: this.next() };
    }
    const fresh = this.branch !== BRANCH;
    return {
      branch: this.branch,
      head: 'a41c9e7',
      defaultBranch: 'main',
      ...(fresh ? {} : { upstream: { name: `origin/${this.branch}`, ahead: this.unpushed, behind: 0, gone: false } }),
      base: { name: 'dev', ahead: fresh ? 0 : 5, behind: fresh ? 0 : this.behind, conflicts: 'none' },
      changes: { staged: 0, unstaged: 2, untracked: 1, conflicted: 0 },
      lastFetch: '2031-03-04T09:12:00Z',
      stages: [
        { branch: 'dev', state: fresh ? 'missing' : 'partly', missing: fresh ? 0 : 3 },
        { branch: 'test', state: 'missing', missing: fresh ? 0 : 5 },
        { branch: 'main', state: 'missing', missing: fresh ? 0 : 5 },
      ],
      next: this.next(),
    };
  }

  private strategy(): StrategyAnswer {
    return {
      strategy: this.options.empty === true ? TRUNK : STRATEGY,
      origin: 'guessed',
      evidence: this.options.empty === true ? ['main is the only branch.'] : ['12 of 14 merges into main came from test.', '31 of 33 merges into test came from dev.', '27 of 30 branch names begin with feature/ or fix/ and a ticket.'],
      detected: this.options.empty === true ? TRUNK : STRATEGY,
      presets: [STRATEGY, TRUNK],
    };
  }

  /** What a request says about the plan, over what is saved: what is left out stays as it was. */
  private given(params: Record<string, unknown>): { answers: PlanAnswers; choice?: string; done: string[] } {
    const answers = typeof params['answers'] === 'object' && params['answers'] !== null ? (params['answers'] as PlanAnswers) : {};
    const choice = typeof params['choice'] === 'string' ? params['choice'] : this.plan.choice;
    const done = Array.isArray(params['done']) ? params['done'].filter((id): id is string => typeof id === 'string') : this.plan.done;
    return { answers: { ...this.plan.answers, ...answers }, ...(choice === undefined ? {} : { choice }), done };
  }

  /**
   * A plan as the program makes one: from what it sees, the same for the same facts. Two
   * repositories beside this one take something from it, and one of them follows `main`.
   */
  private planned(cwd: string, params: Record<string, unknown>): StrategyPlan {
    const { answers, choice: asked, done } = this.given(params);
    const beside = (name: string): string => `${cwd.replace(/[\\/][^\\/]+$/, '')}/${name}`;
    const sees = this.signedIn !== false && this.options.offline !== true && this.options.noGitlab !== true;
    const role = answers.role ?? 'shared';
    const newest = this.tags[0] ?? '2.8.0';
    const suggested = role === 'shared' ? 'versions' : 'stages';
    const choice = asked === 'asIs' || asked === 'versions' || asked === 'stages' ? asked : suggested;
    const maintainer = 'Somebody with the role Maintainer on the server';
    const said = (id: string): boolean => done.includes(id);
    const save: PlanStep = {
      id: 'save',
      text: 'Write down how changes travel here',
      detail: STRATEGY.summary,
      state: this.strategySaved ? 'done' : 'todo',
      certainty: 'read',
      affects: 'You alone. Shared with the team it becomes a file of the repository.',
      undo: 'Forget the choice, or choose another one.',
      ...(this.strategySaved ? {} : { action: { kind: 'git.saveStrategy', strategy: STRATEGY, origin: 'private', label: 'Save' } }),
      ask: false,
    };
    const protect = (id: string, branch: string, isDone: boolean, after: string[]): PlanStep => ({
      id,
      text: `Protect the branch \`${branch}\``,
      detail: `Settings, Repository, Protected branches, \`${branch}\`: allowed to merge: Developers and Maintainers; allowed to push and merge: no one; force push off. If a job pushes to it, allow its token first.`,
      state: isDone || said(id) ? 'done' : 'others',
      certainty: sees ? 'read' : said(id) ? 'stated' : 'guessed',
      ...(isDone ? {} : { who: maintainer }),
      affects: 'Everybody who pushes there today. Repositories that take something from here notice nothing.',
      undo: 'Change the rule on the same page. No commit is touched.',
      url: `https://${HOST}/${PROJECT}/-/settings/repository`,
      after,
      ask: !sees,
    });
    const steps: PlanStep[] =
      choice === 'asIs'
        ? []
        : choice === 'versions'
          ? [
              { id: 'followers', text: 'See who follows a branch of this repository', detail: '`shop/deploy-config` takes `main`. `shop/storefront` names the version `2.7.3`.', state: 'done', certainty: 'read', affects: 'Nobody. It is only a look.', undo: 'Nothing to take back.', ask: false },
              { id: 'publish', text: `Publish a version of what is on main now`, detail: `\`${newest}\` is what is on main, so there is nothing to publish.`, state: 'done', certainty: 'read', affects: 'Nobody until somebody names it.', undo: 'A version that nobody uses yet can be deleted.', ask: false },
              save,
              {
                id: 'move:deploy-config',
                text: `Move \`shop/deploy-config\` from \`main\` to \`${newest}\``,
                detail: 'Until then every merge into main reaches it at once, whoever merged.',
                state: this.followerMoved ? 'done' : 'todo',
                certainty: 'read',
                affects: `The pipelines of \`shop/deploy-config\`. They get what ${newest} is, and nothing new until somebody changes the number there.`,
                undo: 'Write `main` again in the same line.',
                ...(this.followerMoved ? {} : { action: { kind: 'repo.changeVersion', use: 'user:deploy-config', to: newest, label: 'Look at the Change' }, in: beside('deploy-config') }),
                after: ['publish'],
                ask: false,
              },
              {
                id: 'protect:tags',
                text: 'Protect the version tags',
                detail: 'Settings, Repository, Protected tags, `*.*.*`: allowed to create: Maintainers.',
                state: said('protect:tags') ? 'done' : 'others',
                certainty: said('protect:tags') ? 'stated' : 'guessed',
                who: maintainer,
                affects: 'Everybody who creates a version tag today. From then on a version cannot be moved by a slip.',
                undo: 'Remove the rule on the same page. No tag is touched.',
                url: `https://${HOST}/${PROJECT}/-/settings/repository`,
                after: ['move:deploy-config'],
                ask: true,
              },
              protect('protectMain', 'main', sees, ['protect:tags']),
            ]
          : [
              { id: 'branch:dev', text: 'Have a branch `dev`', state: 'done', certainty: 'read', affects: 'Nobody until somebody uses it.', undo: 'Delete `dev` while nothing else is on it.', ask: false },
              { id: 'branch:test', text: 'Have a branch `test`', state: 'done', certainty: 'read', affects: 'Nobody until somebody uses it.', undo: 'Delete `test` while nothing else is on it.', ask: false },
              save,
              protect('protect:dev', 'dev', false, ['save']),
              protect('protect:test', 'test', sees, ['protect:dev']),
              protect('protectMain', 'main', sees, ['protect:test']),
            ];
    return {
      now: [
        { id: 'strategy', text: 'A change goes to dev, then test, then main.', evidence: ['12 of 14 merges into main came from test.', '31 of 33 merges into test came from dev.'], certainty: this.strategySaved ? 'stated' : 'guessed' },
        { id: 'versions', text: `The newest version \`${newest}\` is what is on main.`, certainty: 'read' },
        ...(sees ? [{ id: 'protection', text: '`main` and `test` take merge requests only. `dev` can be pushed to by Developers and Maintainers.', certainty: 'read' as const }] : []),
        {
          id: 'who',
          text: this.followerMoved ? '2 repositories on this machine take something from here, both at a version.' : '2 repositories on this machine take something from here. One of them follows `main`.',
          evidence: ['shop/storefront names `2.7.3`.', this.followerMoved ? `shop/deploy-config names \`${newest}\`.` : 'shop/deploy-config takes `ref: main`: every merge reaches it at once.'],
          certainty: 'read',
        },
      ],
      questions: [
        {
          id: 'role',
          text: 'Do other repositories take something from this one?',
          why: 'Then a change here can break their work, and versions protect them better than any rule for the main branch.',
          options: [
            { value: 'shared', label: 'Yes', means: 'It is a component, a library or an SDK.' },
            { value: 'application', label: 'No', means: 'It is an application, or used by nobody else.' },
          ],
          ...(answers.role === undefined ? {} : { answer: answers.role }),
          suggested: 'shared',
        },
        {
          id: 'tryOut',
          text: 'Is a change tried on a system of its own before it counts as done?',
          why: 'Each such system can have a branch that says what runs there.',
          options: [
            { value: 'none', label: 'No', means: 'The pipeline of the merge request is enough.' },
            { value: 'one', label: 'On one', means: 'A branch dev comes before the main one.' },
            { value: 'two', label: 'On two', means: 'Two branches, dev and test, come before it.' },
          ],
          ...(answers.tryOut === undefined ? {} : { answer: answers.tryOut }),
          suggested: 'two',
        },
        {
          id: 'review',
          text: 'How does a change get into the main branch?',
          why: 'It decides what the protection of the branch has to say.',
          options: [
            { value: 'own', label: 'By merge request', means: 'Whoever made it may merge it.' },
            { value: 'others', label: 'Somebody else merges', means: 'Maintainers merge for the others.' },
            { value: 'none', label: 'Directly as well', means: 'Maintainers may push without one.' },
          ],
          ...(answers.review === undefined ? {} : { answer: answers.review }),
          suggested: 'own',
        },
      ],
      options: [
        { id: 'asIs', name: 'Change nothing', strategy: null, why: 'Nothing here is urgent. It is a good choice while nobody has had trouble.', costs: [{ who: 'You', what: 'Nothing to do. The plan can be made later as well.' }], suggested: false },
        {
          id: 'versions',
          name: 'Versions for others',
          strategy: STRATEGY,
          why: 'Who takes something from here names a version and gets nothing new until they change it. Then protecting main is about who may merge, not about who breaks.',
          costs: [
            { who: 'shop/deploy-config', what: 'One merge request that names a version instead of main.' },
            { who: 'Whoever publishes', what: 'A version tag for each change others should get.' },
          ],
          suggested: suggested === 'versions',
        },
        { id: 'stages', name: 'dev, then test, then main', strategy: STRATEGY, why: 'What runs on each system is what is on its branch, and nothing is done before it was tried there.', costs: [{ who: 'Everybody here', what: '2 merge requests more for each change until it is on main.' }], suggested: suggested === 'stages' },
      ],
      choice,
      steps,
      unseen: [
        'Repositories that exist only on the server are not looked at: somebody there may follow `main` as well.',
        ...(sees ? [] : [`Who may change the branches and tags on the server is not known. You are not signed in to ${HOST}. Sign in with a token to see more.`]),
      ],
      done: done.filter((id) => steps.some((step) => step.id === id)),
      ...(this.plan.savedAt === undefined ? {} : { savedAt: this.plan.savedAt }),
      since: this.options.planSaved === true && this.plan.savedAt !== undefined ? ['`dev` got 2 new commits.', ...(this.followerMoved ? [`\`shop/deploy-config\` takes \`${newest}\` now.`] : [])] : [],
    };
  }

  private branches(): Branch[] {
    if (this.options.empty === true) {
      return [{ name: 'main', current: true, local: true, remote: true, ahead: 0, behind: 0, merged: false, lastCommit: '2031-03-01T08:00:00Z', author: 'Robin Example', against: 'main' }];
    }
    const fixed: Branch[] = [
      { name: BRANCH, current: this.branch === BRANCH, local: true, remote: true, ahead: 5, behind: this.behind, merged: false, lastCommit: '2031-03-04T08:41:00Z', author: 'Robin Example' },
      { name: 'dev', current: false, local: true, remote: true, ahead: 0, behind: 0, merged: false, lastCommit: '2031-03-04T07:55:00Z', author: 'Kim Sample' },
      { name: 'test', current: false, local: false, remote: true, ahead: 0, behind: 0, merged: false, lastCommit: '2031-03-02T15:20:00Z', author: 'Kim Sample' },
      { name: 'main', current: false, local: true, remote: true, ahead: 0, behind: 4, merged: false, lastCommit: '2031-02-27T10:02:00Z', author: 'Kim Sample' },
      { name: 'fix/SHOP-398-rounding', current: false, local: true, remote: true, ahead: 0, behind: 12, merged: true, lastCommit: '2031-02-20T13:30:00Z', author: 'Robin Example' },
      { name: 'feature/SHOP-377-a-very-long-name-for-a-branch-that-somebody-typed-in-a-hurry-and-never-shortened', current: false, local: false, remote: true, ahead: 9, behind: 40, merged: false, lastCommit: '2031-01-11T09:00:00Z', author: 'Alex Placeholder' },
    ];
    const all = [...this.extraBranches.map((name): Branch => ({ name, current: name === this.branch, local: true, remote: false, ahead: 0, behind: 0, merged: false, lastCommit: '2031-03-04T09:20:00Z', author: 'Robin Example' })), ...fixed];
    // Counted against the branch new work starts from, as the program says with every branch.
    return all.map((branch) => ({ ...branch, against: 'dev' }));
  }

  private gitlab(): GitlabStatus {
    if (this.options.noGitlab === true) {
      return { signedIn: false, features: [] };
    }
    const signedIn = this.signedIn !== false;
    const acts = this.signedIn === true;
    const feature = (id: string, name: string, why: string, scope: 'read_api' | 'api'): GitlabStatus['features'][number] => ({ id, name, why, scope, available: scope === 'api' ? acts : signedIn });
    return {
      host: HOST,
      project: PROJECT,
      signedIn,
      ...(signedIn ? { user: 'robin.example', expires: '2031-06-30' } : {}),
      features: [
        feature('pipelines', 'See pipelines and jobs', 'Reads their state, so that you see here what runs and what failed.', 'read_api'),
        feature('logs', 'Read job logs', 'Fetches the log of a job and shows the lines that matter.', 'read_api'),
        feature('refs', 'See protected branches and tags', 'Warns before a push or a tag that GitLab would refuse.', 'read_api'),
        feature('mergeRequests', 'See merge requests', 'Shows what is open, and finds one that exists before another is created.', 'read_api'),
        feature('runJobs', 'Retry, run and cancel jobs', 'Starts or stops something on the server. GitLab has no smaller scope for that.', 'api'),
        feature('createMergeRequest', 'Create merge requests', 'Writes to the project. Without it the page of GitLab does the same.', 'api'),
        feature('replaceVersion', 'Replace a published version', 'Deletes a package and moves its tag, for emergencies. Best left out until needed.', 'api'),
      ],
      ...(this.options.offline === true ? { problem: `${HOST} cannot be reached.` } : {}),
      tokenPage: `https://${HOST}/-/user_settings/personal_access_tokens?name=Codevello&scopes=read_api`,
    };
  }

  private signIn(host: string, token: string): GitlabStatus {
    if (this.options.offline === true) {
      throw refused('offline', `${HOST} cannot be reached, so the token could not be checked. It was not stored.`);
    }
    if (host !== HOST || !token.startsWith('glpat-')) {
      throw refused('forbidden', `${HOST} did not accept this token. Check that it was copied whole and has not expired.`);
    }
    this.signedIn = token.startsWith('glpat-read') ? 'read' : true;
    return this.gitlab();
  }

  private runs(): PipelineRun[] {
    const state = this.pipelineState();
    return [
      ...(this.options.newRun === true ? [{ id: NEW_RUN, state: 'running' as const, ref: 'dev', tag: false, commit: 'c08d2b4', title: 'Merge branch feature/SHOP-420-gift-cards into dev', created: '2031-03-04T09:19:00Z', source: 'web', url: `https://${HOST}/${PROJECT}/-/pipelines/${NEW_RUN}` }] : []),
      { id: 8124, state, ref: BRANCH, tag: false, commit: 'a41c9e7', title: 'Retry a payment that timed out', created: '2031-03-04T08:42:00Z', ...(state === 'running' ? {} : { seconds: 341 }), source: 'push', url: `https://${HOST}/${PROJECT}/-/pipelines/8124` },
      { id: 8102, state: 'success', ref: 'dev', tag: false, commit: '77b02d1', title: 'Merge branch fix/SHOP-398-rounding into dev', created: '2031-03-04T07:55:00Z', seconds: 512, source: 'push', url: `https://${HOST}/${PROJECT}/-/pipelines/8102` },
      { id: 8067, state: 'success', ref: '2.8.0', tag: true, commit: '5d0f3aa', title: 'Release 2.8.0', created: '2031-02-27T10:05:00Z', seconds: 731, source: 'push', url: `https://${HOST}/${PROJECT}/-/pipelines/8067` },
      { id: 8011, state: 'canceled', ref: 'test', tag: false, commit: '19e7c44', title: 'Merge dev into test', created: '2031-02-25T16:10:00Z', seconds: 64, source: 'schedule', url: `https://${HOST}/${PROJECT}/-/pipelines/8011` },
    ];
  }

  /** Why starting, retrying and canceling jobs is not for this user, where it is not. */
  private cannotRun(): string | undefined {
    if (this.signedIn === 'read') {
      return 'The token may only read. Starting, retrying and canceling jobs needs the scope `api`.';
    }
    return this.options.role === 'reporter' ? `Your role in ${PROJECT} is Reporter. Starting, retrying and canceling jobs takes the role Developer: ask a maintainer of the project.` : undefined;
  }

  private jobState(job: Job): RunState {
    return job.states[Math.min(this.looks, job.states.length - 1)] ?? 'created';
  }

  private pipelineState(): RunState {
    return this.looks >= 2 ? 'failed' : 'running';
  }

  private pipeline(id: number): PipelineDetail {
    const run = this.runs().find((candidate) => candidate.id === id);
    if (run === undefined) {
      throw refused('other', `There is no pipeline ${id} in this project.`);
    }
    const stages = this.hasTerraform() ? ['build', 'plan', 'test', 'package', 'deploy'] : ['build', 'test', 'package', 'deploy'];
    const stateOf = (job: Job): RunState => {
      if (id === 8124) {
        return this.jobState(job);
      }
      if (id === NEW_RUN) {
        // A run that has only just begun: its first stage runs, the rest waits for it.
        return job.stage === 'build' ? 'running' : job.states[0] === 'manual' ? 'manual' : 'created';
      }
      return job.states[0] === 'manual' ? 'manual' : run.state === 'canceled' ? 'canceled' : 'success';
    };
    // What stands in the way of a job that has not run, as the program says it.
    const why = (job: Job, state: RunState): string | undefined => {
      const before = stages[stages.indexOf(job.stage) - 1];
      switch (state) {
        case 'manual':
          return 'Waits for somebody to start it.';
        case 'pending':
          return 'Waits for a runner.';
        case 'skipped':
          return 'Skipped after a failure before it: unit, contract.';
        case 'created':
          return before === undefined ? undefined : `Waits for the stage ${before}.`;
        default:
          return undefined;
      }
    };
    const copies = Math.max(1, Math.floor(this.options.parallel ?? 1));
    const jobs = (stage: string): JobRun[] =>
      JOBS.filter((job) => job.stage === stage && (job.terraform !== true || this.hasTerraform())).flatMap((job) => {
        const state = stateOf(job);
        const said = why(job, state);
        const one: JobRun = {
          id: job.id + (id === 8124 ? 0 : id),
          name: job.name,
          state,
          allowFailure: job.allowFailure === true,
          ...(state === 'success' || state === 'failed' ? { seconds: 20 + (job.id % 7) * 31 } : {}),
          ...(state === 'failed' && job.failure !== undefined ? { failure: job.failure } : {}),
          ...(state === 'running' ? { started: id === NEW_RUN ? '2031-03-04T09:19:20Z' : '2031-03-04T09:17:50Z' } : {}),
          ...(said === undefined ? {} : { why: said }),
          runner: 'shared-docker-3',
          artifacts: job.name === 'compile' ? ['dist/'] : job.stage === 'plan' ? ['infra/plan.json'] : [],
          url: `https://${HOST}/${PROJECT}/-/jobs/${job.id}`,
        };
        if (job.name !== 'unit' || copies === 1) {
          return [one];
        }
        // Side by side, as `parallel` makes them: the first goes as the one job does, the others pass.
        return Array.from({ length: copies }, (_, index): JobRun =>
          index === 0
            ? { ...one, name: `unit 1/${copies}` }
            : { id: one.id + index * 100_000, name: `unit ${index + 1}/${copies}`, state: 'success', allowFailure: false, seconds: 171 + index * 9, runner: 'shared-docker-3', artifacts: [], url: one.url },
        );
      });
    // The stacks everything else stands on are planned in their own project.
    const downstream: PipelineDetail['downstream'] =
      id === 8124 && this.hasTerraform() ? [{ id: DOWNSTREAM_PIPELINE, project: 'shop/infrastructure', state: 'success', ref: 'main', tag: false, commit: '6b2e91f', title: 'Plan what the checkout service reads', created: '2031-03-04T08:44:00Z', seconds: 187, url: `https://${HOST}/shop/infrastructure/-/pipelines/${DOWNSTREAM_PIPELINE}` }] : [];
    const cannot = this.cannotRun();
    const detail: PipelineDetail = { ...run, by: id === NEW_RUN ? 'Sam Example' : 'Robin Example', stages: stages.map((name) => ({ name, jobs: jobs(name) })), downstream, ...(cannot === undefined ? {} : { cannotRun: cannot }) };
    if (id === 8124 && this.options.holds !== true) {
      // Each look is a moment later: the jobs go on, as on a server.
      this.looks += 1;
    }
    return detail;
  }

  private log(job: number, from: number | undefined, lines: number, find?: string): JobLog {
    const whole = this.wholeLog(job);
    if (find !== undefined) {
      // Looked for in what is shown of the log, which has no hidden value in it any more.
      const needle = find.toLowerCase();
      const hits = whole.sections.flatMap((section) => section.lines.map((line, index) => ({ line, number: section.firstLine + index, mark: section.marks?.[index] ?? {} }))).filter((hit) => hit.line.toLowerCase().includes(needle));
      return { job, totalLines: whole.totalLines, complete: whole.complete, sections: hits.map((hit) => ({ title: '', reason: 'found', firstLine: hit.number, lines: [hit.line], marks: [hit.mark] })), ...(whole.steps === undefined ? {} : { steps: whole.steps }), found: hits.length };
    }
    if (from === undefined) {
      return whole;
    }
    const first = Math.max(1, Math.floor(from));
    const amount = Math.max(0, Math.min(lines, whole.totalLines - first + 1));
    const known = new Map(whole.sections.flatMap((section) => section.lines.map((line, index): [number, { line: string; mark: LogMark }] => [section.firstLine + index, { line, mark: section.marks?.[index] ?? {} }])));
    const numbers = Array.from({ length: amount }, (_, index) => first + index);
    // What a log most likely died of is said about the whole of it, not about some lines.
    return {
      job,
      totalLines: whole.totalLines,
      complete: whole.complete,
      ...(whole.steps === undefined ? {} : { steps: whole.steps }),
      sections: amount === 0 ? [] : [{ title: `Lines ${first} to ${first + amount - 1}`, reason: 'asked', firstLine: first, lines: numbers.map((number) => known.get(number)?.line ?? madeUpLine(number)), marks: numbers.map((number) => known.get(number)?.mark ?? madeUpMark(number)) }],
    };
  }

  /** What a job wrote, as the program gives it without being asked for certain lines. */
  private wholeLog(job: number): JobLog {
    const preparing: LogStep[] = [
      { name: 'prepare_executor', title: 'Preparing the runner', firstLine: 1, lines: 6, seconds: 3 },
      { name: 'prepare_script', title: 'Preparing the environment', firstLine: 7, lines: 3, seconds: 1 },
      { name: 'get_sources', title: 'Getting the sources', firstLine: 10, lines: 9, seconds: 4 },
      { name: 'restore_cache', title: 'Restoring the cache', firstLine: 19, lines: 5, seconds: 6 },
      { name: 'download_artifacts', title: 'Downloading artifacts', firstLine: 24, lines: 4, seconds: 2 },
    ];
    // Only the jobs of the run that goes on have a story; every other job went well.
    const runs = JOBS.find((candidate) => candidate.id === job);
    if (job === 9103 && runs !== undefined && this.jobState(runs) === 'running') {
      // Still running: every look finds a few lines more.
      this.logLines += 3;
      const total = 63 + this.logLines;
      const numbers = Array.from({ length: Math.min(40, total - 60) }, (_, index) => total - Math.min(40, total - 60) + 1 + index);
      return {
        job,
        totalLines: total,
        complete: false,
        sections: [{ title: 'The end of the log', reason: 'end', firstLine: numbers[0] ?? 61, lines: numbers.map(madeUpLine), marks: numbers.map(madeUpMark) }],
        steps: [...preparing, { name: 'step_script', title: 'The script', firstLine: 28, lines: total - 27 }],
      };
    }
    if (job === 9104) {
      const lines = ['Using Docker executor with image python:3.12 ...', 'Pulling docker image python:3.12 ...', 'WARNING: Failed to pull image with policy "always": Error response from daemon: Get "https://registry-1.docker.io/v2/": dial tcp: lookup registry-1.docker.io: no such host', 'ERROR: Job failed: failed to pull image "python:3.12" with specified policies [always]'];
      return {
        job,
        totalLines: 38,
        complete: true,
        sections: [
          {
            title: 'Preparing the environment',
            reason: 'error',
            firstLine: 9,
            lines,
            marks: [{}, {}, { kind: 'warning', runs: [{ from: 0, to: lines[2]?.length ?? 0, fg: 11, bold: true }] }, { kind: 'error', runs: [{ from: 0, to: lines[3]?.length ?? 0, fg: 9, bold: true }] }],
          },
        ],
        steps: [{ name: 'prepare_executor', title: 'Preparing the runner', firstLine: 1, lines: 38, seconds: 41 }],
        diagnosis: { text: 'The image `python:3.12` comes from docker.io, which runners here do not reach. Use it from `registry.example.com/docker` instead.', line: 11 },
      };
    }
    if (job !== 9103) {
      // A job that went well: its end, and nothing to worry about.
      const name = JOBS.find((candidate) => candidate.id === job % 100_000 || candidate.id === (job % 100_000) - 8102 || candidate.id === (job % 100_000) - 8067 || candidate.id === (job % 100_000) - 8011 || candidate.id === (job % 100_000) - NEW_RUN)?.name ?? 'job';
      const end = ['Uploading artifacts for successful job', 'Cleaning up project directory and file based variables', 'Job succeeded'];
      return {
        job,
        totalLines: 96,
        complete: true,
        sections: [
          { title: `The script of ${name}`, reason: 'command', firstLine: 28, lines: [`$ make ${name.replace(/[^a-z-]/g, '-')}`], marks: [{ kind: 'command', runs: [{ from: 0, to: 7 + name.length, fg: 10, bold: true }] }] },
          { title: 'The end of the log', reason: 'end', firstLine: 94, lines: end, marks: [{ runs: [{ from: 0, to: end[0]?.length ?? 0, fg: 14, bold: true }] }, { runs: [{ from: 0, to: end[1]?.length ?? 0, fg: 14, bold: true }] }, { runs: [{ from: 0, to: 13, fg: 10, bold: true }] }] },
        ],
        steps: [...preparing, { name: 'step_script', title: 'The script', firstLine: 28, lines: 62, seconds: 20 + (job % 7) * 31 }, { name: 'upload_artifacts_on_success', title: 'Uploading artifacts', firstLine: 90, lines: 5, seconds: 2 }, { name: 'cleanup_file_variables', title: 'Cleaning up', firstLine: 95, lines: 1, seconds: 1 }],
      };
    }
    return {
      job,
      totalLines: 412,
      complete: true,
      sections: [
        { title: 'npm test', reason: 'command', firstLine: 61, lines: ['$ npm test', '> checkout-service@2.8.0 test', '> node --test'], marks: [{ kind: 'command', runs: [{ from: 0, to: 10, fg: 10, bold: true }] }, {}, {}] },
        {
          title: 'The first failure',
          reason: 'error',
          firstLine: 318,
          lines: [
            'not ok 14 - a payment that timed out is tried again three times',
            '  ---',
            "  error: 'Expected values to be strictly equal:\\n\\n2 !== 3\\n'",
            "  code: 'ERR_ASSERTION'",
            '  stack: |-',
            '    TestContext.<anonymous> (test/retry.test.ts:41:12)',
            '    async Test.run (node:internal/test_runner/test:1054:7)',
            '  ...',
          ],
          marks: [{ kind: 'error', runs: [{ from: 0, to: 9, fg: 1, bold: true }] }, {}, { runs: [{ from: 9, to: 58, fg: 3 }] }, { runs: [{ from: 8, to: 23, fg: 3 }] }, {}, { runs: [{ from: 4, to: 54, dim: true }] }, { runs: [{ from: 4, to: 55, dim: true }] }, {}],
        },
        {
          title: 'The end of the log',
          reason: 'end',
          firstLine: 407,
          lines: ['# tests 52', '# pass 51', '# fail 1', 'npm error Test failed.  See above for more details.', 'Cleaning up project directory and file based variables', 'ERROR: Job failed: exit code 1'],
          marks: [{}, { runs: [{ from: 0, to: 9, fg: 2 }] }, { runs: [{ from: 0, to: 8, fg: 1 }] }, { kind: 'error', runs: [{ from: 0, to: 3, fg: 15 }, { from: 4, to: 9, fg: 1 }] }, { runs: [{ from: 0, to: 54, fg: 14, bold: true }] }, { kind: 'error', runs: [{ from: 0, to: 30, fg: 9, bold: true }] }],
        },
      ],
      steps: [...preparing, { name: 'step_script', title: 'The script', firstLine: 28, lines: 383, seconds: 214 }, { name: 'cleanup_file_variables', title: 'Cleaning up', firstLine: 411, lines: 1, seconds: 1 }],
      diagnosis: { text: 'One test failed: `a payment that timed out is tried again three times` expected 3 and got 2, in `test/retry.test.ts` line 41.', line: 318 },
    };
  }

  private refs(): ProtectedRefs {
    return {
      branches: [
        { name: 'main', protected: true, push: 'No one', merge: 'Maintainers', forcePush: false, default: true },
        { name: 'test', protected: true, push: 'No one', merge: 'Developers and Maintainers', forcePush: false, default: false },
        { name: 'dev', protected: true, push: 'Developers and Maintainers', merge: 'Developers and Maintainers', forcePush: false, default: false },
      ],
      unknown: 'Who may push to `release/*` is set in a group you are not a member of, so it is not shown here.',
      tags: this.tags.map((name, index) => ({ name, commit: ['5d0f3aa', '9c1e77b', '31ab0c2', 'e4f5a6b'][index] ?? '0a0a0a0', created: `2031-0${Math.max(1, 2 - index)}-27T10:02:00Z`, protected: true, release: true })),
    };
  }

  private mergeRequests(): MergeRequest[] {
    if (this.options.empty === true) {
      return [];
    }
    return [
      { number: 231, title: 'SHOP-412: Retry a payment that timed out', from: BRANCH, to: 'dev', draft: true, mine: true, pipeline: this.pipelineState(), conflicts: false, url: `https://${HOST}/${PROJECT}/-/merge_requests/231` },
      { number: 228, title: 'Merge dev into test', from: 'dev', to: 'test', draft: false, mine: false, pipeline: 'success', conflicts: false, url: `https://${HOST}/${PROJECT}/-/merge_requests/228` },
    ];
  }

  private keep(cwd: string, request: ActionRequest, preview: Preview, run: () => Outcome): Prepared {
    this.serial += 1;
    const id = `standin-${this.serial}`;
    this.prepared.set(id, { preview, request, cwd, run });
    return { id, preview };
  }

  private preview(request: ActionRequest, cwd: string): Prepared {
    const word = (key: string, otherwise = ''): string => (typeof request[key] === 'string' ? request[key] : otherwise);
    const safe = (title: string, button: string, steps: Preview['steps'], undo: string | null, warnings: string[] = []): Preview => ({ title, care: 'safe', steps, warnings, blocked: null, undo, button, confirm: null });
    const shared = (title: string, button: string, steps: Preview['steps'], undo: string | null, warnings: string[]): Preview => ({ title, care: 'shared', steps, warnings, blocked: null, undo, button, confirm: null });
    const settled = this.synced.preview(request, this.syncScene());
    if (settled !== undefined) {
      return this.keep(cwd, request, settled.preview, settled.run);
    }
    switch (request.kind) {
      case 'git.pushTag':
      case 'git.fetchTag':
      case 'git.deleteTag':
      case 'git.fetchBranch':
      case 'git.pushBranch':
      case 'git.forwardBranch':
        // Answered above, by the part that knows how the checkout stands.
        throw refused('other', 'There is nothing of that name to put right.');
      case 'git.fetch':
        return this.keep(cwd, request, safe('Look for news on the server', 'Fetch', [{ text: `Fetch all branches and tags from ${HOST}.`, detail: 'git fetch --prune origin' }], 'Nothing of yours changes, so there is nothing to take back.'), () => ({ text: 'Everything is up to date with the server.' }));
      case 'git.newBranch': {
        const template = word('template', 'feature/{text}');
        const values = typeof request['values'] === 'object' && request['values'] !== null ? (request['values'] as Record<string, string>) : {};
        const built = branchName(template, { ...values, text: word('text'), user: 'robin' });
        if (built.problem !== '') {
          throw refused('invalid_value', built.problem);
        }
        const name = built.name;
        const from = word('from', 'dev');
        const start = from === 'HEAD' ? 'the commit you are on' : `\`${from}\`, as fetched 2 hours ago`;
        const preview = safe(`Create \`${name}\``, 'Create branch', [
          { text: `Start from ${start}.`, detail: null },
          { text: `Create \`${name}\` and switch to it.`, detail: `git switch --create ${name} --no-track${from === 'HEAD' ? '' : ` origin/${from}`}` },
        ], `git switch ${this.branch}, then git branch -d ${name}`, request['takeChanges'] === false ? ['Your 3 uncommitted files are put into the stash first.'] : ['Your 3 uncommitted files come along to the new branch.']);
        if (this.branches().some((branch) => branch.name === name)) {
          return this.keep(cwd, request, { ...preview, blocked: `A branch called \`${name}\` exists already. Choose other words, or switch to it.` }, () => ({ text: '' }));
        }
        return this.keep(cwd, request, preview, () => {
          this.extraBranches.unshift(name);
          this.branch = name;
          return { text: `You are on \`${name}\` now.${request['takeChanges'] === false ? ' Your changes are kept in the stash as `stash@{0}`.' : ''}`, next: { text: 'Push the new branch so that others can see it.', why: 'It exists only on this machine.', action: { kind: 'git.push' }, label: 'Push' } };
        });
      }
      case 'git.switchBranch': {
        const name = word('name');
        return this.keep(cwd, request, safe(`Switch to \`${name}\``, 'Switch Branch', [{ text: `Switch to \`${name}\`. Your 2 changed files come along.`, detail: `git switch ${name}` }], `Switch back to \`${this.branch}\`.`), () => {
          this.branch = name;
          return { text: `You are on \`${name}\` now.` };
        });
      }
      case 'git.updateBranch':
        return this.keep(cwd, request, safe(`Bring ${this.behind} commits of dev into this branch`, 'Update Branch', [
          { text: 'Fetch `dev` from the server.', detail: 'git fetch origin dev' },
          { text: 'Put your 5 commits on top of the new `dev`.', detail: 'git rebase origin/dev' },
        ], 'The branch can be put back to where it was, as long as nothing was pushed since.', ['No conflicts are expected: the same lines were not changed on both sides.']), () => {
          this.behind = 0;
          this.unpushed = 5;
          return { text: 'The branch is up to date with dev. Where it was before is kept as `refs/codevello/backup/feature/SHOP-412-retry-payments/2031-03-04T09-14`.', next: { text: 'Push your commits.', why: '5 commits are only on this machine.', action: { kind: 'git.push' }, label: 'Push 5 Commits' } };
        });
      case 'git.push': {
        const name = this.branch;
        const preview = shared(`Push \`${name}\``, this.unpushed > 0 ? `Push ${this.unpushed} Commits` : 'Push Branch', [{ text: `Send ${this.unpushed > 0 ? `${this.unpushed} commits` : 'the branch'} to \`origin/${name}\`.`, detail: `git push --set-upstream origin ${name}` }], 'What is pushed stays on the server. A commit can be reverted with another commit.', ['Everybody with access to the project sees these commits.', 'A pipeline starts for the branch.']);
        if (['main', 'test'].includes(name)) {
          return this.keep(cwd, request, { ...preview, blocked: `\`${name}\` is protected: nobody pushes to it directly. Open a merge request into it instead.` }, () => ({ text: '' }));
        }
        return this.keep(cwd, request, preview, () => {
          this.unpushed = 0;
          this.looks = 0;
          return { text: `Pushed to \`origin/${name}\`. A pipeline has started.`, url: `https://${HOST}/${PROJECT}/-/pipelines/8124`, next: { text: 'Open a merge request into dev.', why: 'Everything is pushed.', action: { kind: 'git.openMergeRequest', to: 'dev' }, label: 'Open Merge Request' } };
        });
      }
      case 'git.openMergeRequest':
      case 'gitlab.createMergeRequest': {
        this.server('api');
        const [from, to] = [word('from', this.branch), word('to', 'dev')];
        return this.keep(cwd, request, shared(`Open a merge request into ${to}`, 'Create Merge Request', [
          { text: `Create a merge request from \`${from}\` into \`${to}\`, titled "SHOP-412: Retry a payment that timed out".`, detail: `POST /projects/${PROJECT}/merge_requests` },
          { text: 'Set it to delete the branch once it is merged, as this repository does.', detail: null },
        ], 'A merge request can be closed again. Nothing is merged by creating it.', ['The members of the project are notified.']), () => ({ text: 'Merge request !232 is open.', url: `https://${HOST}/${PROJECT}/-/merge_requests/232` }));
      }
      case 'git.newTag': {
        const name = word('name');
        const preview = shared(`Publish version ${name}`, `Create Tag ${name}`, [
          { text: `Create the tag \`${name}\` on \`main\` at commit 5d0f3aa.`, detail: `git tag --annotate ${name} origin/main` },
          { text: 'Push the tag. Its pipeline builds and publishes the version.', detail: `git push origin refs/tags/${name}` },
        ], null, ['A published version cannot be taken back cleanly: who uses it may have it already. If it is wrong, publish the next one.', 'Tags are protected here: only maintainers create them. You are one.']);
        if (name === '' || this.tags.includes(name)) {
          return this.keep(cwd, request, { ...preview, blocked: name === '' ? 'The version needs a number.' : `Version \`${name}\` exists already. The next free one is ${this.nextVersion()}.` }, () => ({ text: '' }));
        }
        return this.keep(cwd, request, preview, () => {
          this.tags.unshift(name);
          return { text: `Version ${name} is tagged. Its pipeline is running.`, url: `https://${HOST}/${PROJECT}/-/pipelines/8125` };
        });
      }
      case 'git.deleteBranch': {
        const name = word('name');
        return this.keep(cwd, request, safe(`Delete \`${name}\` on this machine`, 'Delete branch', [{ text: `Delete \`${name}\` here. All of its commits are in \`dev\`. The branch on the server stays.`, detail: `git branch --delete ${name}` }], `git branch ${name} 9c1e77b`, []), () => {
          this.extraBranches = this.extraBranches.filter((branch) => branch !== name);
          this.synced.deleted(name);
          return { text: `\`${name}\` is deleted.` };
        });
      }
      case 'git.savePlan': {
        if (request['forget'] === true) {
          return this.keep(cwd, request, safe('Forget this plan', 'Forget It', [{ text: 'Remove your answers, the way you chose and what you said is done from your own settings for this repository.', detail: null }], 'Make the plan again here at any time. Nothing in the repository was touched.'), () => {
            this.plan = { answers: {}, done: [] };
            return { text: 'The plan is forgotten. Nothing in the repository was changed.' };
          });
        }
        const next = this.given(request);
        return this.keep(cwd, request, safe('Keep this plan', 'Save Plan', [{ text: 'Save your answers, the way you chose and what you said is done in your own settings for this repository.', detail: null }], 'Change or forget it here at any time. Nothing in the repository is touched.'), () => {
          this.plan = { ...next, savedAt: MORNING };
          return { text: 'The plan is kept. Go on with it whenever it suits you.' };
        });
      }
      case 'git.saveStrategy':
        this.strategySaved = request['strategy'] !== null;
        if (request['strategy'] === null) {
          return this.keep(cwd, request, safe('Forget your choice', 'Forget It', [{ text: 'Remove what you chose for this repository from your own settings. What its history says counts again.', detail: null }], 'Choose again here at any time.'), () => ({ text: 'Forgotten.' }));
        }
        return this.keep(cwd, request, safe('Keep this way of working', 'Keep It', [{ text: 'Save the path dev, test, main and the names for branches in your own settings for this repository.', detail: null }], 'Change or remove it here at any time.'), () => ({ text: 'Saved. Codevello will stop asking.' }));
      case 'git.abort':
      case 'git.takeRemote':
        return this.keep(cwd, request, safe('Go back to before', 'Go Back', [{ text: 'Put the branch back to where it was before the update began.', detail: 'git rebase --abort' }], null), () => ({ text: 'The branch is as it was.' }));
      case 'repo.changeVersion': {
        const to = word('to');
        if (/[\\/]deploy-config$/.test(cwd)) {
          // The repository beside this one, which a step of the plan is for.
          return this.keep(cwd, request, safe(`Take ${PROJECT} at ${to} instead of main`, `Change to ${to}`, [{ text: `Write \`ref: ${to}\` in place of \`ref: main\` in \`${PIPELINE_FILE}\`, line 3.`, detail: null }], 'The file is changed and not committed: take it back in the editor or with Git.', ['The change is in the working copy of `shop/deploy-config`. Commit it there and open a merge request.']), () => {
            this.followerMoved = true;
            return { text: `shop/deploy-config takes ${to} now. The change is in its working copy.` };
          });
        }
        const use = this.uses(cwd).find((candidate) => candidate.id === word('use'));
        if (use === undefined) {
          throw new Refusal(-32602, 'Invalid params: there is no such use of a version here.');
        }
        if (use.kind === 'module' || use.kind === 'provider') {
          // The file is the one the use was read from, said from the top of the repository.
          const file = use.place.path.slice(cwd.length + 1).replace(/\\/g, '/');
          const change = versionChange(use, to);
          return this.keep(cwd, request, safe(`Change ${use.name} to ${change.writes}`, `Change to ${to}`, [{ text: `Write \`${change.writes}\` ${use.written === undefined ? 'as the version' : `in place of \`${use.written}\``} in \`${file}\`, line ${use.place.line ?? 1}.`, detail: change.detail }], 'The file is changed and not committed: take it back in the editor or with Git.', [...change.warnings]), () => {
            this.terraformVersions[use.id] = to;
            return { text: `${use.name} is at ${change.writes} now. The change is in your working copy.` };
          });
        }
        return this.keep(cwd, request, safe(`Change ${use.name} to ${to}`, `Change to ${to}`, [{ text: `Write \`${to}\` in place of \`${use.written ?? 'the default branch'}\` in \`${PIPELINE_FILE}\`, line ${use.place.line ?? 1}.`, detail: `- ${use.name}@${use.written ?? ''}\n+ ${use.name}@${to}` }], 'The file is changed and not committed: take it back in the editor or with Git.', use.id === 'component:build' ? ['1.5.0 renamed the input `image_name` to `image`. This pipeline sets neither, so nothing else has to change.'] : []), () => {
          if (use.id === 'component:build') {
            this.buildVersion = to;
          }
          return { text: `${use.name} is at ${to} now. The change is in your working copy.` };
        });
      }
      case 'repo.saveTemplate':
      case 'repo.keepDifference':
      case 'repo.addInclude':
      case 'repo.install':
      case 'repo.align':
      case 'repo.startFromTemplate': {
        const { preview, run } = templateAction(request, this.here(cwd));
        return this.keep(cwd, request, preview, run);
      }
      case 'repo.saveEnvironment': {
        const rules = (typeof request['rules'] === 'object' && request['rules'] !== null ? request['rules'] : {}) as EnvironmentRules;
        const where = word('folder') === '' ? 'this repository' : `everything below \`${word('folder')}\``;
        return this.keep(cwd, request, safe('Save what holds here', 'Save', [{ text: `Save these answers for ${where}, in your own settings.`, detail: null }], 'Change the answers and save again. Nothing in the repository is touched.'), () => {
          this.rules = { ...this.rules, ...rules };
          return { text: 'Saved. Hints and suggestions follow these answers from now on.' };
        });
      }
      case 'repo.shareProfile':
        return this.keep(cwd, request, shared('Share these answers with the team', 'Write the File', [{ text: 'Write `.codevello/repository.json` with the registries and hosts named here. Your notes stay private.', detail: null }, { text: 'The file is not committed: you decide when it goes into a commit.', detail: null }], 'Delete the file, or leave it out of your commit.', ['Colleagues who use Codevello get these answers once the file is merged.']), () => {
          this.shared = true;
          return { text: 'The file is written. Commit it to share it.' };
        });
      case 'gitlab.retryJob':
      case 'gitlab.runManualJob': {
        this.server('api');
        const job = JOBS.find((candidate) => candidate.id === Number(request['job']) % 100_000);
        const again = request.kind === 'gitlab.retryJob';
        const cannot = this.cannotRun();
        if (cannot !== undefined) {
          return this.keep(cwd, request, { ...shared(again ? `Run the job ${job?.name ?? ''} again` : `Start the job ${job?.name ?? ''}`, again ? 'Run Again' : 'Start Job', [], null, []), blocked: cannot }, () => ({ text: '' }));
        }
        return this.keep(cwd, request, shared(again ? `Run the job ${job?.name ?? ''} again` : `Start the job ${job?.name ?? ''}`, again ? 'Run Again' : 'Start Job', [{ text: `${again ? 'Start' : 'Run'} \`${job?.name ?? ''}\` in pipeline #8124${again ? ' once more, with the same commit' : ''}.`, detail: `POST /projects/${PROJECT}/jobs/${job?.id ?? 0}/${again ? 'retry' : 'play'}` }], 'A job that runs can be canceled.', ['It uses minutes of a shared runner.']), () => {
          this.looks = 0;
          this.logLines = 0;
          return { text: `\`${job?.name ?? ''}\` is running.` };
        });
      }
      case 'gitlab.cancelPipeline':
        this.server('api');
        return this.keep(cwd, request, shared('Cancel pipeline #8124', 'Cancel Pipeline', [{ text: 'Stop every job of pipeline #8124 that still runs or waits.', detail: `POST /projects/${PROJECT}/pipelines/8124/cancel` }], 'A canceled pipeline can be started again.', []), () => {
          this.looks = 5;
          return { text: 'Pipeline #8124 is canceled.' };
        });
      case 'gitlab.replaceVersion': {
        this.server('api');
        const version = word('tag', this.tags[0] ?? '');
        const commit = word('commit', 'a41c9e7').slice(0, 7);
        return this.keep(cwd, request, {
          title: `Replace version ${version}`,
          care: 'danger',
          steps: [
            { text: `Delete the package \`${version}\` from the registry of this project.`, detail: `DELETE /projects/${PROJECT}/packages/417` },
            { text: `Delete the tag \`${version}\` at 5d0f3aa and its release.`, detail: `DELETE /projects/${PROJECT}/repository/tags/${version}` },
            { text: `Create the tag \`${version}\` at ${commit}.`, detail: `POST /projects/${PROJECT}/repository/tags` },
            { text: 'The pipeline of the tag builds and publishes the version again.', detail: null },
          ],
          warnings: [
            `2 repositories on this machine use ${version} or follow this repository: shop/storefront, shop/deploy-config. Their next pipeline gets the new content without any change on their side.`,
            'Repositories that exist only on the server are not known here.',
            'Between the first step and the end of the pipeline, the version does not exist.',
          ],
          blocked: null,
          undo: null,
          button: `Replace Version ${version}`,
          confirm: version,
          alternative: { kind: 'git.newTag', name: nextPatch(version), label: `Publish ${nextPatch(version)} Instead` },
        }, () => {
          if (this.options.busy === true) {
            throw refused('busy', 'Another window is replacing a version of this project right now. Nothing was changed here. Try again when it is done.');
          }
          if (this.halfway) {
            this.halfway = false;
            throw new Refusal(-32000, `${HOST} stopped answering after the first step.`, 'incomplete', {
              done: [`Deleted the package ${version}`],
              left: [`Delete the tag ${version} and its release`, `Create the tag ${version} at ${commit}`],
              resume: { kind: 'gitlab.replaceVersion', tag: version, commit: word('commit', 'a41c9e7') },
            });
          }
          return { text: `${version} is at ${commit} now. Pipeline 8126 publishes it now: watch it.`, url: `https://${HOST}/${PROJECT}/-/pipelines/8126` };
        });
      }
    }
  }

  private nextVersion(): string {
    const [major = 0, minor = 0] = (this.tags[0] ?? '0.0.0').split('.').map(Number);
    return `${major}.${minor + 1}.0`;
  }

  private run(id: string, confirm: string | undefined, cwd: string): Outcome {
    const waiting = this.prepared.get(id);
    if (waiting === undefined || waiting.cwd !== cwd) {
      throw refused('expired', 'This preview is no longer valid. Look at the change again.');
    }
    if (waiting.preview.blocked !== null) {
      throw refused('blocked', waiting.preview.blocked);
    }
    if (waiting.preview.care === 'danger' && waiting.preview.confirm !== confirm) {
      throw refused('unconfirmed', 'Type the name exactly as shown to go on.');
    }
    this.prepared.delete(id);
    if (this.changeOnce) {
      this.changeOnce = false;
      this.behind += 1;
      throw refused('changed', 'dev has a new commit since this was shown. Nothing was done.');
    }
    return waiting.run();
  }
}
