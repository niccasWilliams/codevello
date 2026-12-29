// What the program answers about a repository, read field by field. Every text in it comes
// from a file or a server, so nothing is taken on trust: a field that is missing or of
// another type is left out or gets the most careful value, and no list grows without end.

import { ACTIONS } from './workbench';
import type {
  ActionKind,
  ActionRequest,
  Branch,
  Certainty,
  Environment,
  EnvironmentRules,
  Finding,
  GitStatus,
  GitlabStatus,
  JobLog,
  JobRun,
  MapEdge,
  MapNode,
  MergeRequest,
  NextStep,
  Origin,
  Outcome,
  Overview,
  PipelineDetail,
  PipelineRun,
  Place,
  PlanAnswers,
  PlanOption,
  PlanQuestion,
  PlanStep,
  Prepared,
  ProtectedRefs,
  RepoMap,
  RunState,
  Strategy,
  StrategyAnswer,
  StrategyPlan,
  VersionUse,
  Versions,
  WrittenJob,
  WrittenPipeline,
} from './workbench';
import { count, defined, isRecord, list, record, text, texts } from './read';

/** More entries than this in one list are not drawn; the answer says that it was cut. */
export const MAX_ENTRIES = 5_000;
const MAX_LOG_LINES = 2_000;

function oneOf<T extends string>(all: readonly T[], value: unknown, otherwise: T): T {
  return all.find((entry) => entry === value) ?? otherwise;
}

function many<T>(value: unknown, read: (entry: unknown) => T | undefined, most = MAX_ENTRIES): T[] {
  return list(value).slice(0, most).map(read).filter(defined);
}

function whole(value: unknown): number {
  const number = count(value);
  return number === undefined ? 0 : Math.floor(number);
}

function optional<K extends string, V>(key: K, value: V | undefined): Partial<Record<K, V>> {
  return value === undefined ? {} : ({ [key]: value } as Record<K, V>);
}

const CERTAINTIES = ['stated', 'read', 'guessed'] as const;
/** What is not said to be sure counts as a guess. */
const certainty = (value: unknown): Certainty => oneOf(CERTAINTIES, value, 'guessed');
const ORIGINS = ['private', 'shared', 'guessed'] as const;
const origin = (value: unknown): Origin => oneOf(ORIGINS, value, 'guessed');
const KINDS = ['application', 'library', 'component', 'infrastructure', 'unknown'] as const;
export const RUN_STATES = ['created', 'waiting', 'pending', 'running', 'success', 'failed', 'canceled', 'skipped', 'manual'] as const;
const runState = (value: unknown): RunState => oneOf(RUN_STATES, value, 'created');

export function place(value: unknown): Place | undefined {
  const path = text(record(value)['path']);
  const line = count(record(value)['line']);
  return path === undefined || path === '' ? undefined : { path, ...(line !== undefined && line >= 1 ? { line: Math.floor(line) } : {}) };
}

/** A change to ask for: one of the kinds there are, with what it names. */
export function actionRequest(value: unknown): ActionRequest | undefined {
  if (!isRecord(value)) {
    return undefined;
  }
  const kind: ActionKind | undefined = ACTIONS.find((known) => known === value['kind']);
  return kind === undefined ? undefined : { ...value, kind };
}

function finding(value: unknown): Finding | undefined {
  const entry = record(value);
  const said = text(entry['text']);
  if (said === undefined) {
    return undefined;
  }
  const fix = actionRequest(entry['fix']);
  const label = text(record(entry['fix'])['label']);
  return {
    id: text(entry['id']) ?? '',
    severity: oneOf(['error', 'warning', 'note'] as const, entry['severity'], 'note'),
    text: said,
    ...optional('place', place(entry['place'])),
    ...(fix === undefined || label === undefined ? {} : { fix: { ...fix, label } }),
  };
}

function nextStep(value: unknown): NextStep | undefined {
  const entry = record(value);
  const action = actionRequest(entry['action']);
  const label = text(entry['label']);
  return action === undefined || label === undefined ? undefined : { text: text(entry['text']) ?? label, why: text(entry['why']) ?? '', action, label };
}

function rules(value: unknown): EnvironmentRules {
  const entry = record(value);
  const internet = (['yes', 'no', 'proxy'] as const).find((known) => known === entry['internet']);
  return {
    ...optional('name', text(entry['name'])),
    ...optional('internet', internet),
    ...(Array.isArray(entry['registries']) ? { registries: texts(entry['registries']) } : {}),
    ...(Array.isArray(entry['reachable']) ? { reachable: texts(entry['reachable']) } : {}),
    ...optional('notes', text(entry['notes'])),
  };
}

export function environment(value: unknown): Environment {
  const entry = record(value);
  const origins: Partial<Record<keyof EnvironmentRules, Origin>> = {};
  for (const key of ['name', 'internet', 'registries', 'reachable', 'notes'] as const) {
    if (record(entry['origins'])[key] !== undefined) {
      origins[key] = origin(record(entry['origins'])[key]);
    }
  }
  return {
    rules: rules(entry['rules']),
    origins,
    layers: many(entry['layers'], (layer) => {
      const folder = text(record(layer)['folder']);
      return folder === undefined ? undefined : { folder, origin: origin(record(layer)['origin']), rules: rules(record(layer)['rules']) };
    }, 64),
    suggested: rules(entry['suggested']),
  };
}

export function overview(value: unknown): Overview {
  const entry = record(value);
  const counts = record(entry['counts']);
  return {
    name: text(entry['name']) ?? '',
    ...optional('project', text(entry['project'])),
    ...optional('host', text(entry['host'])),
    kind: oneOf(KINDS, entry['kind'], 'unknown'),
    kindCertainty: certainty(entry['kindCertainty']),
    ...optional('description', text(entry['description'])),
    environment: environment(entry['environment']),
    ...optional('version', text(entry['version'])),
    counts: { jobs: whole(counts['jobs']), includes: whole(counts['includes']), outdated: whole(counts['outdated']), users: whole(counts['users']) },
    findings: many(entry['findings'], finding),
  };
}

const NODE_KINDS = ['repository', 'component', 'package', 'image', 'registry', 'internet', 'artifact'] as const;
const EDGE_KINDS = ['includes', 'component', 'package', 'image', 'triggers', 'publishes', 'reaches'] as const;

function mapNode(value: unknown): MapNode | undefined {
  const entry = record(value);
  const id = text(entry['id']);
  const kind = NODE_KINDS.find((known) => known === entry['kind']);
  if (id === undefined || id === '' || kind === undefined) {
    return undefined;
  }
  const repositoryKind = KINDS.find((known) => known === entry['repositoryKind']);
  return {
    id,
    kind,
    label: text(entry['label']) ?? id,
    ...optional('detail', text(entry['detail'])),
    ...optional('folder', text(entry['folder'])),
    ...optional('repositoryKind', repositoryKind),
    ...optional('version', text(entry['version'])),
    certainty: certainty(entry['certainty']),
    findings: many(entry['findings'], finding, 50),
  };
}

function mapEdge(value: unknown): MapEdge | undefined {
  const entry = record(value);
  const [from, to] = [text(entry['from']), text(entry['to'])];
  const kind = EDGE_KINDS.find((known) => known === entry['kind']);
  if (from === undefined || to === undefined || kind === undefined) {
    return undefined;
  }
  const pin = (['pinned', 'moving'] as const).find((known) => known === entry['pin']);
  return {
    from,
    to,
    kind,
    ...optional('label', text(entry['label'])),
    ...optional('pin', pin),
    ...(entry['blocked'] === true ? { blocked: true } : {}),
    places: many(entry['places'], place, 50),
    certainty: certainty(entry['certainty']),
  };
}

/** The map. An edge that names a node the answer does not have is left out. */
export function repoMap(value: unknown): RepoMap {
  const entry = record(value);
  const nodes = many(entry['nodes'], mapNode);
  const known = new Set(nodes.map((node) => node.id));
  const edges = many(entry['edges'], mapEdge, MAX_ENTRIES * 4).filter((edge) => known.has(edge.from) && known.has(edge.to) && edge.from !== edge.to);
  return {
    scope: entry['scope'] === 'folder' ? 'folder' : 'repository',
    nodes,
    edges,
    findings: many(entry['findings'], finding),
    truncated: entry['truncated'] === true || list(entry['nodes']).length > MAX_ENTRIES,
  };
}

function writtenJob(value: unknown): WrittenJob | undefined {
  const entry = record(value);
  const name = text(entry['name']);
  return name === undefined
    ? undefined
    : {
        name,
        ...optional('place', place(entry['place'])),
        ...optional('from', text(entry['from'])),
        ...optional('image', text(entry['image'])),
        needs: texts(entry['needs']),
        artifacts: texts(entry['artifacts']),
        when: texts(entry['when']),
        tags: texts(entry['tags']),
        ...optional('environment', text(entry['environment'])),
      };
}

export function writtenPipeline(value: unknown): WrittenPipeline {
  const entry = record(value);
  return {
    ...optional('entry', place(entry['entry'])),
    stages: many(entry['stages'], (stage) => {
      const name = text(record(stage)['name']);
      return name === undefined ? undefined : { name, jobs: many(record(stage)['jobs'], writtenJob) };
    }, 200),
    findings: many(entry['findings'], finding),
    incomplete: entry['incomplete'] === true,
  };
}

const PINS = ['tag', 'commit', 'branch', 'latest', 'range', 'none'] as const;
const USE_STATES = ['current', 'outdated', 'moving', 'missing', 'unknown'] as const;

function versionUse(value: unknown): VersionUse | undefined {
  const entry = record(value);
  const [id, name, at] = [text(entry['id']), text(entry['name']), place(entry['place'])];
  const kind = (['component', 'include', 'image', 'package'] as const).find((known) => known === entry['kind']);
  if (id === undefined || name === undefined || at === undefined || kind === undefined) {
    return undefined;
  }
  return {
    id,
    kind,
    name,
    ...optional('written', text(entry['written'])),
    pin: oneOf(PINS, entry['pin'], 'none'),
    ...optional('newest', text(entry['newest'])),
    state: oneOf(USE_STATES, entry['state'], 'unknown'),
    available: texts(entry['available']).slice(0, 200),
    place: at,
  };
}

export function versions(value: unknown): Versions {
  const entry = record(value);
  return {
    uses: many(entry['uses'], versionUse),
    users: many(entry['users'], (user) => {
      const [project, folder, use] = [text(record(user)['project']), text(record(user)['folder']), versionUse(record(user)['use'])];
      return project === undefined || folder === undefined || use === undefined ? undefined : { project, folder, use };
    }),
    usersAreLocalOnly: true,
  };
}

export function gitStatus(value: unknown): GitStatus {
  const entry = record(value);
  const upstream = record(entry['upstream']);
  const base = record(entry['base']);
  const changes = record(entry['changes']);
  const [upstreamName, baseName] = [text(upstream['name']), text(base['name'])];
  const underway = (['merge', 'rebase', 'cherryPick', 'revert', 'bisect'] as const).find((known) => known === entry['underway']);
  return {
    ...optional('branch', text(entry['branch'])),
    ...optional('head', text(entry['head'])),
    ...optional('defaultBranch', text(entry['defaultBranch'])),
    ...(upstreamName === undefined ? {} : { upstream: { name: upstreamName, ahead: whole(upstream['ahead']), behind: whole(upstream['behind']), gone: upstream['gone'] === true } }),
    ...(baseName === undefined ? {} : { base: { name: baseName, ahead: whole(base['ahead']), behind: whole(base['behind']), conflicts: oneOf(['none', 'likely', 'unknown'] as const, base['conflicts'], 'unknown') } }),
    changes: { staged: whole(changes['staged']), unstaged: whole(changes['unstaged']), untracked: whole(changes['untracked']), conflicted: whole(changes['conflicted']) },
    ...optional('underway', underway),
    ...optional('lastFetch', text(entry['lastFetch'])),
    stages: many(entry['stages'], (stage) => {
      const branch = text(record(stage)['branch']);
      return branch === undefined ? undefined : { branch, state: oneOf(['arrived', 'partly', 'missing', 'noBranch'] as const, record(stage)['state'], 'missing'), missing: whole(record(stage)['missing']) };
    }, 32),
    next: many(entry['next'], nextStep, 3),
  };
}

function strategy(value: unknown): Strategy {
  const entry = record(value);
  const request = record(entry['mergeRequest']);
  const versioned = record(entry['versions']);
  const flag = <K extends string>(key: K): Partial<Record<K, boolean>> => (typeof request[key] === 'boolean' ? ({ [key]: request[key] } as Record<K, boolean>) : {});
  return {
    kind: oneOf(['stages', 'trunk', 'releaseBranches', 'custom'] as const, entry['kind'], 'custom'),
    name: text(entry['name']) ?? '',
    stages: texts(entry['stages']).slice(0, 32),
    startFrom: text(entry['startFrom']) ?? '',
    names: many(entry['names'], (name) => {
      const [label, template] = [text(record(name)['label']), text(record(name)['template'])];
      return label === undefined || template === undefined ? undefined : { label, template };
    }, 32),
    mergeRequest: { ...optional('title', text(request['title'])), ...optional('description', text(request['description'])), ...flag('draft'), ...flag('removeBranch'), ...flag('squash') },
    versions: { from: versioned['from'] === 'tags' ? 'tags' : 'none', ...optional('branch', text(versioned['branch'])), ...optional('pattern', text(versioned['pattern'])) },
    summary: text(entry['summary']) ?? '',
  };
}

export function strategyAnswer(value: unknown): StrategyAnswer {
  const entry = record(value);
  return {
    strategy: strategy(entry['strategy']),
    origin: origin(entry['origin']),
    evidence: texts(entry['evidence']).slice(0, 20),
    detected: strategy(entry['detected']),
    presets: many(entry['presets'], (preset) => (isRecord(preset) ? strategy(preset) : undefined), 16),
  };
}

const PLAN_QUESTIONS = ['role', 'tryOut', 'review', 'oldVersions'] as const;
const PLAN_OPTIONS = ['asIs', 'versions', 'releaseBranches', 'trunk', 'stages'] as const;

/** A web address of a page to set something by hand, or nothing. */
function webPage(value: unknown): string | undefined {
  const address = text(value);
  return address !== undefined && /^https?:\/\//i.test(address) ? address : undefined;
}

function planStep(value: unknown): PlanStep | undefined {
  const entry = record(value);
  const [id, said] = [text(entry['id']), text(entry['text'])];
  if (id === undefined || id === '' || said === undefined) {
    return undefined;
  }
  const action = actionRequest(entry['action']);
  const label = text(record(entry['action'])['label']);
  const folder = text(entry['in']);
  return {
    id,
    text: said,
    ...optional('detail', text(entry['detail'])),
    // A step whose state is not one of the three is not counted as done.
    state: oneOf(['done', 'todo', 'others'] as const, entry['state'], 'todo'),
    certainty: certainty(entry['certainty']),
    ...optional('who', text(entry['who'])),
    affects: text(entry['affects']) ?? '',
    undo: text(entry['undo']) ?? '',
    ...(action === undefined || label === undefined || label.trim() === '' ? {} : { action: { ...action, label } }),
    ...(folder === undefined || folder === '' ? {} : { in: folder }),
    ...optional('url', webPage(entry['url'])),
    ...(Array.isArray(entry['after']) ? { after: texts(entry['after']).slice(0, 50) } : {}),
    ask: entry['ask'] === true,
  };
}

/** A plan for another way of working. Without options or with a choice nobody offered it is none. */
export function strategyPlan(value: unknown): StrategyPlan | undefined {
  const entry = record(value);
  const options = many(entry['options'], (option): PlanOption | undefined => {
    const given = record(option);
    const id = PLAN_OPTIONS.find((known) => known === given['id']);
    const name = text(given['name']);
    return id === undefined || name === undefined
      ? undefined
      : {
          id,
          name,
          // Changing nothing has no strategy, whatever is sent with it.
          strategy: id === 'asIs' || !isRecord(given['strategy']) ? null : strategy(given['strategy']),
          why: text(given['why']) ?? '',
          costs: many(given['costs'], (cost) => {
            const [who, what] = [text(record(cost)['who']), text(record(cost)['what'])];
            return who === undefined || what === undefined ? undefined : { who, what };
          }, 12),
          suggested: given['suggested'] === true,
        };
  }, 8);
  const choice = text(entry['choice']);
  if (options.length === 0 || !options.some((option) => option.id === choice) || choice === undefined) {
    return undefined;
  }
  const questions = many(entry['questions'], (question): PlanQuestion | undefined => {
    const given = record(question);
    const id = PLAN_QUESTIONS.find((known) => known === given['id']);
    const said = text(given['text']);
    const answers = many(given['options'], (answer) => {
      const [answerValue, label] = [text(record(answer)['value']), text(record(answer)['label'])];
      return answerValue === undefined || label === undefined ? undefined : { value: answerValue, label, means: text(record(answer)['means']) ?? '' };
    }, 8);
    const known = (answer: unknown): string | undefined => answers.find((candidate) => candidate.value === answer)?.value;
    const suggested = known(given['suggested']);
    return id === undefined || said === undefined || answers.length === 0 || suggested === undefined
      ? undefined
      : { id, text: said, why: text(given['why']) ?? '', options: answers, ...optional('answer', known(given['answer'])), suggested };
  }, 3);
  const steps = many(entry['steps'], planStep, 100);
  return {
    now: many(entry['now'], (fact) => {
      const given = record(fact);
      const [id, said] = [text(given['id']), text(given['text'])];
      return id === undefined || said === undefined
        ? undefined
        : { id, text: said, ...(Array.isArray(given['evidence']) ? { evidence: texts(given['evidence']).slice(0, 20) } : {}), certainty: certainty(given['certainty']) };
    }, 20),
    questions,
    options,
    choice,
    steps,
    unseen: texts(entry['unseen']).slice(0, 20),
    // Only steps there are can be said to be done.
    done: texts(entry['done']).filter((id) => steps.some((step) => step.id === id)),
    ...optional('savedAt', text(entry['savedAt'])),
    since: texts(entry['since']).slice(0, 20),
  };
}

/** The answers a user gave, as they are sent back: only questions and values the plan knows. */
export function planAnswers(plan: StrategyPlan, given: Readonly<Record<string, string>>): PlanAnswers {
  const kept: Record<string, string> = {};
  for (const question of plan.questions) {
    const answer = given[question.id] ?? question.answer;
    if (answer !== undefined && question.options.some((option) => option.value === answer)) {
      kept[question.id] = answer;
    }
  }
  return kept as PlanAnswers;
}

export function branches(value: unknown): Branch[] {
  const from = Array.isArray(value) ? value : record(value)['branches'];
  return many(from, (branch) => {
    const entry = record(branch);
    const name = text(entry['name']);
    return name === undefined
      ? undefined
      : {
          name,
          current: entry['current'] === true,
          local: entry['local'] === true,
          remote: entry['remote'] === true,
          ahead: whole(entry['ahead']),
          behind: whole(entry['behind']),
          merged: entry['merged'] === true,
          lastCommit: text(entry['lastCommit']) ?? '',
          ...optional('author', text(entry['author'])),
        };
  });
}

export function gitlabStatus(value: unknown): GitlabStatus {
  const entry = record(value);
  return {
    ...optional('host', text(entry['host'])),
    ...optional('project', text(entry['project'])),
    signedIn: entry['signedIn'] === true,
    ...optional('user', text(entry['user'])),
    ...optional('expires', text(entry['expires'])),
    features: many(entry['features'], (feature) => {
      const one = record(feature);
      const [id, name] = [text(one['id']), text(one['name'])];
      return id === undefined || name === undefined ? undefined : { id, name, why: text(one['why']) ?? '', scope: one['scope'] === 'api' ? ('api' as const) : ('read_api' as const), available: one['available'] === true };
    }, 64),
    ...optional('problem', text(entry['problem'])),
    ...optional('tokenPage', text(entry['tokenPage'])),
  };
}

function pipelineRun(value: unknown): PipelineRun | undefined {
  const entry = record(value);
  const id = count(entry['id']);
  return id === undefined
    ? undefined
    : {
        id,
        state: runState(entry['state']),
        ref: text(entry['ref']) ?? '',
        tag: entry['tag'] === true,
        commit: text(entry['commit']) ?? '',
        ...optional('title', text(entry['title'])),
        created: text(entry['created']) ?? '',
        ...optional('seconds', count(entry['seconds'])),
        url: text(entry['url']) ?? '',
      };
}

export function pipelineRuns(value: unknown): PipelineRun[] {
  return many(Array.isArray(value) ? value : record(value)['pipelines'], pipelineRun, 200);
}

function jobRun(value: unknown): JobRun | undefined {
  const entry = record(value);
  const [id, name] = [count(entry['id']), text(entry['name'])];
  return id === undefined || name === undefined
    ? undefined
    : {
        id,
        name,
        state: runState(entry['state']),
        allowFailure: entry['allowFailure'] === true,
        ...optional('seconds', count(entry['seconds'])),
        ...optional('failure', text(entry['failure'])),
        ...optional('runner', text(entry['runner'])),
        artifacts: texts(entry['artifacts']),
        url: text(entry['url']) ?? '',
      };
}

export function pipelineDetail(value: unknown): PipelineDetail | undefined {
  const run = pipelineRun(value);
  const entry = record(value);
  return run === undefined
    ? undefined
    : {
        ...run,
        stages: many(entry['stages'], (stage) => {
          const name = text(record(stage)['name']);
          return name === undefined ? undefined : { name, jobs: many(record(stage)['jobs'], jobRun) };
        }, 200),
        downstream: many(entry['downstream'], (down) => {
          const one = pipelineRun(down);
          const project = text(record(down)['project']);
          return one === undefined || project === undefined ? undefined : { ...one, project };
        }, 50),
      };
}

export function jobLog(value: unknown): JobLog {
  const entry = record(value);
  const diagnosis = record(entry['diagnosis']);
  const [said, at] = [text(diagnosis['text']), count(diagnosis['line'])];
  let kept = 0;
  return {
    job: whole(entry['job']),
    totalLines: whole(entry['totalLines']),
    complete: entry['complete'] === true,
    sections: many(entry['sections'], (section) => {
      const one = record(section);
      const lines = texts(one['lines']).slice(0, Math.max(0, MAX_LOG_LINES - kept));
      kept += lines.length;
      return lines.length === 0
        ? undefined
        : { title: text(one['title']) ?? '', reason: oneOf(['error', 'command', 'end', 'asked'] as const, one['reason'], 'asked'), firstLine: Math.max(1, whole(one['firstLine'])), lines };
    }, 100),
    ...(said === undefined ? {} : { diagnosis: { text: said, line: Math.max(1, whole(at)) } }),
  };
}

export function protectedRefs(value: unknown): ProtectedRefs {
  const entry = record(value);
  return {
    branches: many(entry['branches'], (branch) => {
      const one = record(branch);
      const name = text(one['name']);
      return name === undefined
        ? undefined
        : { name, protected: one['protected'] === true, ...optional('push', text(one['push'])), ...optional('merge', text(one['merge'])), forcePush: one['forcePush'] === true, default: one['default'] === true };
    }),
    tags: many(entry['tags'], (tag) => {
      const one = record(tag);
      const name = text(one['name']);
      return name === undefined
        ? undefined
        : {
            name,
            commit: text(one['commit']) ?? '',
            ...optional('created', text(one['created'])),
            protected: one['protected'] === true,
            release: one['release'] === true,
            ...(typeof one['inCatalog'] === 'boolean' ? { inCatalog: one['inCatalog'] } : {}),
          };
    }),
  };
}

export function mergeRequests(value: unknown): MergeRequest[] {
  return many(Array.isArray(value) ? value : record(value)['mergeRequests'], (request) => {
    const one = record(request);
    const [number, title] = [count(one['number']), text(one['title'])];
    const pipeline = RUN_STATES.find((known) => known === one['pipeline']);
    return number === undefined || title === undefined
      ? undefined
      : { number, title, from: text(one['from']) ?? '', to: text(one['to']) ?? '', draft: one['draft'] === true, mine: one['mine'] === true, ...optional('pipeline', pipeline), conflicts: one['conflicts'] === true, url: text(one['url']) ?? '' };
  }, 500);
}

/** A change as the program would make it. Without the words that say what it does, there is none. */
export function prepared(value: unknown): Prepared | undefined {
  const entry = record(value);
  const preview = record(entry['preview']);
  const [id, title, button] = [text(entry['id']), text(preview['title']), text(preview['button'])];
  if (id === undefined || id === '' || title === undefined || button === undefined || !isRecord(entry['preview'])) {
    return undefined;
  }
  // A grade of care that is not known is the highest: nothing unknown may look harmless.
  const care = oneOf(['safe', 'shared', 'danger'] as const, preview['care'], 'danger');
  // A gentler way counts only whole: an action the workbench knows, with words for its button.
  const other = actionRequest(preview['alternative']);
  const otherLabel = text(record(preview['alternative'])['label']);
  return {
    id,
    preview: {
      title,
      care,
      steps: many(preview['steps'], (step) => {
        const said = text(record(step)['text']);
        return said === undefined ? undefined : { text: said, detail: text(record(step)['detail']) ?? null };
      }, 100),
      warnings: texts(preview['warnings']).slice(0, 50),
      blocked: text(preview['blocked']) ?? null,
      undo: text(preview['undo']) ?? null,
      button,
      confirm: text(preview['confirm']) ?? null,
      ...(other === undefined || otherLabel === undefined || otherLabel.trim() === '' ? {} : { alternative: { ...other, label: otherLabel } }),
    },
  };
}

export function outcome(value: unknown): Outcome {
  const entry = record(value);
  return { text: text(entry['text']) ?? 'Done.', ...optional('url', text(entry['url'])), ...optional('next', nextStep(entry['next'])) };
}
