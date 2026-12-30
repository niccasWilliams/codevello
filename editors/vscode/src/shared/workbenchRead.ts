// What the program answers about a repository, read field by field. Every text in it comes
// from a file or a server, so nothing is taken on trust: a field that is missing or of
// another type is left out or gets the most careful value, and no list grows without end.

import { ACTIONS } from './workbench';
import type {
  ActionKind,
  ActionRequest,
  Around,
  AroundPlace,
  AroundTarget,
  AroundVariable,
  Aspect,
  Branch,
  Certainty,
  Difference,
  Distance,
  Environment,
  EnvironmentRules,
  Evidence,
  Finding,
  GitStatus,
  GitlabStatus,
  GroupKind,
  JobLink,
  JobLog,
  LogColour,
  LogMark,
  LogRun,
  LogStep,
  JobRun,
  MapEdge,
  MapNode,
  MergeRequest,
  ModuleAnswer,
  ModuleInput,
  NamedTemplate,
  NextStep,
  Origin,
  Outcome,
  Overview,
  PipelineDetail,
  PipelineRun,
  PipelinePlan,
  Place,
  PlanAnswer,
  PlanAnswers,
  PlanOption,
  PlanQuestion,
  PlanStep,
  PlannedAction,
  PlannedAttribute,
  PlannedChange,
  Prepared,
  ProtectedRefs,
  RepoMap,
  RunState,
  Strategy,
  StrategyAnswer,
  StrategyPlan,
  SyncAnswer,
  SyncEntry,
  SyncGroup,
  SyncSide,
  SyncState,
  SyncWay,
  Task,
  TemplateAnswer,
  TemplateName,
  Terraform,
  TerraformCall,
  TerraformGroup,
  TerraformModule,
  TerraformType,
  VersionUse,
  Versions,
  Works,
  WorksJob,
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
    ...optional('around', around(entry['around'])),
  };
}

/** A few names and how many more there are. */
function few(entry: Record<string, unknown>): { jobs: string[]; more: number } {
  return { jobs: texts(entry['jobs']).slice(0, 20), more: whole(entry['more']) };
}

/** What lies around the jobs. Where the program says nothing about a place, nobody knows whether jobs get there. */
function around(value: unknown): Around | undefined {
  if (!isRecord(value)) {
    return undefined;
  }
  return {
    places: many(value['places'], (one): AroundPlace | undefined => {
      const entry = record(one);
      const name = text(entry['name']);
      return name === undefined
        ? undefined
        : {
            kind: oneOf(['registry', 'index', 'web'] as const, entry['kind'], 'web'),
            name,
            reach: oneOf(['yes', 'no', 'unknown'] as const, entry['reach'], 'unknown'),
            why: text(entry['why']) ?? '',
            takes: many(entry['takes'], (taken) => {
              const image = text(record(taken)['name']);
              return image === undefined ? undefined : { name: image, blocked: record(taken)['blocked'] === true, ...optional('place', place(record(taken)['place'])) };
            }, 50),
            more: whole(entry['more']),
          };
    }, 200),
    runners: many(value['runners'], (one) => {
      const tag = text(record(one)['tag']);
      return tag === undefined ? undefined : { tag, ...few(record(one)) };
    }, 200),
    untagged: whole(value['untagged']),
    targets: many(value['targets'], (one): AroundTarget | undefined => {
      const entry = record(one);
      const name = text(entry['name']);
      return name === undefined ? undefined : { name, ...few(entry), stacks: texts(entry['stacks']).slice(0, 20), certainty: certainty(entry['certainty']) };
    }, 200),
    variables: many(value['variables'], (one): AroundVariable | undefined => {
      const entry = record(one);
      const name = text(entry['name']);
      // A name only: whatever else an answer may carry about a variable is not taken.
      return name === undefined ? undefined : { name, given: oneOf(['nowhere', 'settings', 'file'] as const, entry['given'], 'nowhere'), ...few(entry), ...optional('place', place(entry['place'])), certainty: certainty(entry['certainty']) };
    }, 500),
    findings: many(value['findings'], finding, 200),
    jobs: whole(value['jobs']),
    incomplete: value['incomplete'] === true,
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

const NODE_KINDS = ['repository', 'component', 'package', 'image', 'registry', 'internet', 'stack', 'module'] as const;
const EDGE_STATES = ['current', 'outdated', 'moving', 'missing'] as const;
const LINKS = ['from', 'image', 'service', 'base', 'builds', 'pushes', 'installs', 'deploys', 'plans', 'starts'] as const;
/** More jobs than this are not drawn. */
const MAX_JOBS = 400;
const EDGE_KINDS = ['includes', 'component', 'package', 'image', 'triggers', 'publishes', 'reaches', 'stack', 'module', 'state'] as const;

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
    ...optional('place', place(entry['place'])),
    ...(Array.isArray(entry['environments']) ? { environments: texts(entry['environments']).slice(0, 50) } : {}),
    ...optional('resources', count(entry['resources'])),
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
    ...optional('state', EDGE_STATES.find((known) => known === entry['state'])),
    ...optional('newest', text(entry['newest'])),
    places: many(entry['places'], place, 50),
    certainty: certainty(entry['certainty']),
  };
}

function worksJob(value: unknown, known: ReadonlySet<string>): WorksJob | undefined {
  const entry = record(value);
  const name = text(entry['name']);
  if (name === undefined || name === '') {
    return undefined;
  }
  const links = many(
    entry['links'],
    (raw): JobLink | undefined => {
      const link = record(raw);
      const [to, how] = [text(link['to']), LINKS.find((one) => one === link['how'])];
      // A link to something the map does not have could not be drawn.
      return to === undefined || how === undefined || !known.has(to) ? undefined : { to, how, ...optional('label', text(link['label'])), ...(link['blocked'] === true ? { blocked: true } : {}), ...optional('place', place(link['place'])), certainty: certainty(link['certainty']) };
    },
    100,
  );
  return {
    name,
    ...optional('place', place(entry['place'])),
    does: texts(entry['does']).slice(0, 10),
    certainty: certainty(entry['certainty']),
    manual: entry['manual'] === true,
    needs: texts(entry['needs']).slice(0, 50),
    artifacts: texts(entry['artifacts']).slice(0, 50),
    ...optional('environment', text(entry['environment'])),
    ...optional('plans', text(entry['plans'])),
    links,
  };
}

/** The jobs of the map. Two of one name would be one to everything that draws them: the first counts. */
function works(value: unknown, known: ReadonlySet<string>): Works | undefined {
  if (!isRecord(value)) {
    return undefined;
  }
  const names = new Set<string>();
  let left = MAX_JOBS;
  const stages = many(
    value['stages'],
    (raw) => {
      const stage = record(raw);
      const name = text(stage['name']);
      const jobs = many(stage['jobs'], (job) => worksJob(job, known), Math.max(0, left)).filter((job) => {
        const isNew = !names.has(job.name);
        names.add(job.name);
        return isNew;
      });
      left -= jobs.length;
      return name === undefined || jobs.length === 0 ? undefined : { name, jobs };
    },
    200,
  );
  return { ...optional('entry', place(value['entry'])), stages, incomplete: value['incomplete'] === true, cut: value['cut'] === true || left <= 0 };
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
    ...optional('works', works(entry['works'], known)),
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
  const kind = (['component', 'include', 'image', 'package', 'module', 'provider'] as const).find((known) => known === entry['kind']);
  if (id === undefined || name === undefined || at === undefined || kind === undefined) {
    return undefined;
  }
  return {
    id,
    kind,
    name,
    ...optional('written', text(entry['written'])),
    pin: oneOf(PINS, entry['pin'], 'none'),
    ...optional('locked', text(entry['locked'])),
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

function templateName(value: unknown): TemplateName | undefined {
  const entry = record(value);
  const name = { ...optional('project', text(entry['project'])), ...optional('host', text(entry['host'])), ...optional('folder', text(entry['folder'])) };
  return name.project === undefined && name.folder === undefined ? undefined : name;
}

function namedTemplate(value: unknown): NamedTemplate | undefined {
  const entry = record(value);
  const [name, label] = [templateName(entry['name']), text(entry['label'])];
  if (name === undefined || label === undefined) {
    return undefined;
  }
  const standard = record(entry['standard']);
  return {
    name,
    label,
    ...optional('folder', text(entry['folder'])),
    origin: origin(entry['origin']),
    ...optional('version', text(entry['version'])),
    own: entry['own'] === true,
    ...(isRecord(entry['standard'])
      ? { standard: { parts: texts(standard['parts']), differs: texts(standard['differs']), optional: texts(standard['optional']), ...optional('notes', text(standard['notes'])) } }
      : {}),
  };
}

export function templateAnswer(value: unknown): TemplateAnswer {
  const entry = record(value);
  return {
    kind: oneOf(KINDS, entry['kind'], 'unknown'),
    kindCertainty: certainty(entry['kindCertainty']),
    ...optional('template', namedTemplate(entry['template'])),
    ...optional('problem', text(entry['problem'])),
    layers: many(entry['layers'], (layer) => {
      const folder = text(record(layer)['folder']);
      const templates: Partial<Record<(typeof KINDS)[number], TemplateName>> = {};
      for (const kind of KINDS) {
        const name = templateName(record(record(layer)['templates'])[kind]);
        if (name !== undefined) {
          templates[kind] = name;
        }
      }
      return folder === undefined ? undefined : { folder, origin: origin(record(layer)['origin']), templates };
    }, 64),
    candidates: many(entry['candidates'], (candidate) => {
      const one = record(candidate);
      const [name, label, folder] = [templateName(one['name']), text(one['label']), text(one['folder'])];
      return name === undefined || label === undefined || folder === undefined ? undefined : { name, label, folder, ...optional('version', text(one['version'])), why: text(one['why']) ?? '' };
    }, 50),
  };
}

const ASPECTS = ['check', 'component', 'include', 'release', 'package', 'module', 'provider', 'image', 'versions', 'branches', 'tool', 'stages', 'backend', 'environments', 'job', 'file', 'folder'] as const satisfies readonly Aspect[];

function evidence(value: unknown): Evidence {
  const entry = record(value);
  return { text: text(entry['text']) ?? '', ...optional('place', place(entry['place'])) };
}

function difference(value: unknown): Difference | undefined {
  const entry = record(value);
  const [id, said] = [text(entry['id']), text(entry['text'])];
  const aspect = ASPECTS.find((known) => known === entry['aspect']);
  if (id === undefined || id === '' || said === undefined || aspect === undefined) {
    return undefined;
  }
  const fix = actionRequest(entry['fix']);
  const label = text(record(entry['fix'])['label']);
  return {
    id,
    aspect,
    state: oneOf(['missing', 'older', 'changed'] as const, entry['state'], 'changed'),
    text: said,
    why: text(entry['why']) ?? '',
    use: oneOf(['high', 'medium', 'low'] as const, entry['use'], 'low'),
    optional: entry['optional'] === true,
    certainty: certainty(entry['certainty']),
    there: evidence(entry['there']),
    here: evidence(entry['here']),
    ...optional('comment', text(entry['comment'])),
    ...(fix === undefined || label === undefined || label.trim() === '' ? {} : { fix: { ...fix, label } }),
  };
}

/** The distance to a template. Without a template there is nothing to be far from. */
export function distance(value: unknown): Distance | undefined {
  const entry = record(value);
  const template = namedTemplate(entry['template']);
  return template === undefined
    ? undefined
    : {
        template,
        differences: many(entry['differences'], difference, 500),
        alike: many(entry['alike'], (part) => {
          const one = record(part);
          const [id, said] = [text(one['id']), text(one['text'])];
          const aspect = ASPECTS.find((known) => known === one['aspect']);
          return id === undefined || said === undefined || aspect === undefined ? undefined : { id, aspect, text: said, ...optional('place', place(one['place'])) };
        }, 500),
        intended: many(entry['intended'], (kept) => {
          const one = difference(kept);
          return one === undefined ? undefined : { ...one, origin: origin(record(kept)['origin']), ...optional('reason', text(record(kept)['reason'])) };
        }, 500),
        unseen: texts(entry['unseen']).slice(0, 50),
      };
}

function moduleInput(value: unknown): ModuleInput | undefined {
  const entry = record(value);
  const name = text(entry['name']);
  return name === undefined
    ? undefined
    : {
        name,
        type: text(entry['type']) ?? 'string',
        // An input nobody said is optional has to be asked for.
        required: entry['required'] !== false,
        ...optional('description', text(entry['description'])),
        ...optional('default', text(entry['default'])),
        options: texts(entry['options']).slice(0, 200),
        ...optional('usual', text(entry['usual'])),
        ...(entry['sensitive'] === true ? { sensitive: true } : {}),
      };
}

export function moduleAnswer(value: unknown): ModuleAnswer | undefined {
  const entry = record(value);
  const [id, name] = [text(entry['id']), text(entry['name'])];
  const kind = (['component', 'include', 'package', 'terraform'] as const).find((known) => known === entry['kind']);
  if (id === undefined || name === undefined || kind === undefined) {
    return undefined;
  }
  const reach = record(entry['reach']);
  const installed = record(entry['installed']);
  const installedAt = place(installed['place']);
  const reachable = (state: unknown): 'yes' | 'no' | 'unknown' => oneOf(['yes', 'no', 'unknown'] as const, state, 'unknown');
  return {
    id,
    kind,
    name,
    ...optional('project', text(entry['project'])),
    ...optional('folder', text(entry['folder'])),
    ...optional('description', text(entry['description'])),
    ...optional('file', text(entry['file'])),
    files: texts(entry['files']).slice(0, 200),
    ...optional('source', text(entry['source'])),
    ...optional('version', text(entry['version'])),
    ...optional('newest', text(entry['newest'])),
    available: texts(entry['available']).slice(0, 200),
    versionCertainty: certainty(entry['versionCertainty']),
    inputs: many(entry['inputs'], moduleInput, 200),
    inputsComplete: entry['inputsComplete'] === true,
    users: many(entry['users'], (user) => {
      const one = record(user);
      const [project, folder, at] = [text(one['project']), text(one['folder']), place(one['place'])];
      const given = Object.entries(record(one['inputs'])).filter((input): input is [string, string] => typeof input[1] === 'string');
      return project === undefined || folder === undefined || at === undefined ? undefined : { project, folder, ...optional('version', text(one['version'])), inputs: Object.fromEntries(given), place: at };
    }, 200),
    ...(installedAt === undefined ? {} : { installed: { ...optional('version', text(installed['version'])), place: installedAt } }),
    reach: {
      state: reachable(reach['state']),
      reasons: many(reach['reasons'], (reason) => {
        const said = text(record(reason)['text']);
        return said === undefined ? undefined : { state: reachable(record(reason)['state']), text: said };
      }, 50),
    },
    missing: many(entry['missing'], (one) => {
      const [what, said] = [text(record(one)['id']), text(record(one)['text'])];
      return what === undefined || said === undefined ? undefined : { id: what, text: said, ...optional('place', place(record(one)['place'])) };
    }, 100),
    direct: entry['direct'] === true,
    ...optional('whyNot', text(entry['whyNot'])),
  };
}

/** What an agent is to be asked. Without a prompt or a folder to work in there is no task. */
export function task(value: unknown): Task | undefined {
  const entry = record(value);
  const [title, prompt, cwd] = [text(entry['title']), text(entry['prompt']), text(entry['cwd'])];
  if (title === undefined || prompt === undefined || prompt.trim() === '' || cwd === undefined || cwd === '') {
    return undefined;
  }
  return { title, prompt, cwd, ...(Array.isArray(entry['attachments']) ? { attachments: texts(entry['attachments']).slice(0, 20) } : {}) };
}

function tasks(value: unknown): { readonly tasks?: readonly Task[] } {
  const all = many(value, task, 20);
  return all.length === 0 ? {} : { tasks: all };
}

const GROUP_KINDS = ['resourceGroup', 'project', 'namespace', 'service'] as const;
const groupKind = (value: unknown): GroupKind => oneOf(GROUP_KINDS, value, 'service');

/** An entry with a name and a place, which most of a Terraform module are. */
function named<T>(value: unknown, read: (entry: Record<string, unknown>, name: string, at: Place) => T): T | undefined {
  const entry = record(value);
  const [name, at] = [text(entry['name']), place(entry['place'])];
  return name === undefined || at === undefined ? undefined : read(entry, name, at);
}

function terraformType(value: unknown): TerraformType | undefined {
  const entry = record(value);
  const type = text(entry['type']);
  return type === undefined
    ? undefined
    : {
        type,
        name: text(entry['name']) ?? type,
        provider: text(entry['provider']) ?? '',
        service: text(entry['service']) ?? '',
        holdsData: entry['holdsData'] === true,
        resources: many(entry['resources'], (resource) => {
          const one = record(resource);
          const [address, at] = [text(one['address']), place(one['place'])];
          return address === undefined || at === undefined ? undefined : { address, many: one['many'] === true, uses: texts(one['uses']).slice(0, 200), place: at };
        }),
      };
}

function terraformGroup(value: unknown): TerraformGroup | undefined {
  const entry = record(value);
  const [id, name] = [text(entry['id']), text(entry['name'])];
  return id === undefined || name === undefined
    ? undefined
    : { id, kind: groupKind(entry['kind']), name, certainty: certainty(entry['certainty']), count: whole(entry['count']), types: many(entry['types'], terraformType, 1_000) };
}

function terraformCall(value: unknown): TerraformCall | undefined {
  return named(value, (entry, name, at) => ({
    name,
    source: text(entry['source']) ?? '',
    from: oneOf(['local', 'registry', 'git', 'other'] as const, entry['from'], 'other'),
    ...optional('version', text(entry['version'])),
    ...optional('module', text(entry['module'])),
    ...optional('use', text(entry['use'])),
    place: at,
  }));
}

function terraformModule(value: unknown): TerraformModule | undefined {
  return named(value, (entry, name, at): TerraformModule | undefined => {
    const id = text(entry['id']);
    const backend = record(entry['backend']);
    const [backendKind, backendPlace] = [text(backend['kind']), place(backend['place'])];
    const counts = record(entry['counts']);
    return id === undefined || id === ''
      ? undefined
      : {
          id,
          role: oneOf(['stack', 'module', 'example'] as const, entry['role'], 'module'),
          roleCertainty: certainty(entry['roleCertainty']),
          name,
          folder: text(entry['folder']) ?? '',
          place: at,
          environments: many(entry['environments'], (environment) => {
            const one = record(environment);
            const called = text(one['name']);
            return called === undefined
              ? undefined
              : { name: called, by: oneOf(['folder', 'variables', 'workspace', 'backend'] as const, one['by'], 'folder'), certainty: certainty(one['certainty']), ...optional('place', place(one['place'])) };
          }, 100),
          usesWorkspaces: entry['usesWorkspaces'] === true,
          ...optional('requires', text(entry['requires'])),
          ...(backendKind === undefined || backendPlace === undefined ? {} : { backend: { kind: backendKind, ...optional('state', text(backend['state'])), place: backendPlace } }),
          providers: many(entry['providers'], (provider) =>
            named(provider, (one, called, where) => ({ name: called, source: text(one['source']) ?? '', ...optional('written', text(one['written'])), ...optional('locked', text(one['locked'])), place: where })), 200),
          calls: many(entry['calls'], terraformCall),
          groups: many(entry['groups'], terraformGroup),
          counts: { resources: whole(counts['resources']), data: whole(counts['data']), variables: whole(counts['variables']), outputs: whole(counts['outputs']) },
          variables: many(entry['variables'], (variable) =>
            named(variable, (one, called, where) => {
              // Sensitive unless the program says it is not, and then nothing is shown of it.
              const sensitive = one['sensitive'] !== false;
              return { name: called, ...optional('type', text(one['type'])), ...optional('description', text(one['description'])), required: one['required'] === true, ...(sensitive ? {} : optional('default', text(one['default']))), sensitive, place: where };
            })),
          outputs: many(entry['outputs'], (output) => named(output, (one, called, where) => ({ name: called, ...optional('description', text(one['description'])), sensitive: one['sensitive'] !== false, place: where }))),
          reads: many(entry['reads'], (read) =>
            named(read, (one, called, where) => ({ name: called, backend: text(one['backend']) ?? '', ...optional('state', text(one['state'])), ...optional('stack', text(one['stack'])), certainty: certainty(one['certainty']), place: where }))),
          incomplete: entry['incomplete'] === true,
        };
  });
}

export function terraform(value: unknown): Terraform {
  const entry = record(value);
  return {
    modules: many(entry['modules'], terraformModule),
    findings: many(entry['findings'], finding),
    unread: many(entry['unread'], (file) => {
      const [what, at] = [text(record(file)['what']), place(record(file)['place'])];
      return what === undefined || at === undefined ? undefined : { what, place: at };
    }, 200),
    truncated: entry['truncated'] === true || list(entry['modules']).length > MAX_ENTRIES,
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
  return kept;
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
          ...optional('against', text(entry['against'])),
        };
  });
}

const SYNC_STATES = ['same', 'onlyHere', 'onlyThere', 'differs', 'ahead', 'behind', 'diverged', 'unfetched', 'gone', 'unknown'] as const satisfies readonly SyncState[];
/** Rows of one group that are drawn. The program sends no more than a hundred. */
const MAX_SYNC_ROWS = 200;

function syncSide(value: unknown): SyncSide | undefined {
  const entry = record(value);
  const commit = text(entry['commit']);
  return commit === undefined ? undefined : { commit, ...optional('subject', text(entry['subject'])), ...optional('date', text(entry['date'])) };
}

/** A way without a change the page knows is no way: it is left out, never shown as a dead button. */
function syncWay(value: unknown): SyncWay | undefined {
  const entry = record(value);
  const label = text(entry['label']);
  const action = actionRequest(entry['action']);
  return label === undefined || label === '' || action === undefined ? undefined : { label, about: text(entry['about']) ?? label, action };
}

function syncEntry(value: unknown): SyncEntry | undefined {
  const entry = record(value);
  const name = text(entry['name']);
  return name === undefined
    ? undefined
    : {
        name,
        ...optional('here', syncSide(entry['here'])),
        ...optional('there', syncSide(entry['there'])),
        ahead: whole(entry['ahead']),
        behind: whole(entry['behind']),
        current: entry['current'] === true,
        ...optional('protected', text(entry['protected'])),
        ...optional('note', text(entry['note'])),
        ways: many(entry['ways'], syncWay, 4),
      };
}

function syncGroup(value: unknown): SyncGroup | undefined {
  const entry = record(value);
  const state = SYNC_STATES.find((known) => known === entry['state']);
  const said = text(entry['text']);
  if (state === undefined || said === undefined) {
    return undefined;
  }
  // Only the program says that nothing is to be put right. A state it calls the same is believed
  // to be quiet; anything else stays in sight unless it says otherwise.
  return { state, text: said, label: text(entry['label']) ?? '', quiet: entry['quiet'] === true, ...optional('way', syncWay(entry['way'])), entries: many(entry['entries'], syncEntry, MAX_SYNC_ROWS), more: whole(entry['more']) };
}

/** What `git/sync` answers. An answer that does not say what it rests on rests on nothing. */
export function syncAnswer(value: unknown): SyncAnswer {
  const entry = record(value);
  const unseen = record(entry['unseen']);
  const reason = text(unseen['reason']);
  const basis = oneOf(['server', 'lastFetch', 'none'] as const, entry['basis'], 'none');
  return {
    ...optional('remote', text(entry['remote'])),
    basis,
    ...(reason === undefined ? {} : { unseen: { reason, message: text(unseen['message']) ?? '' } }),
    ...optional('lastFetch', text(entry['lastFetch'])),
    tags: many(entry['tags'], syncGroup, 12),
    branches: many(entry['branches'], syncGroup, 12),
    // Without the server nothing is known to differ, whatever the answer counts.
    differences: basis === 'server' ? whole(entry['differences']) : 0,
    notes: texts(entry['notes']).slice(0, 10),
  };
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
        ...optional('source', text(entry['source'])),
        ...optional('by', text(entry['by'])),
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
        ...optional('started', text(entry['started'])),
        ...optional('failure', text(entry['failure'])),
        ...optional('why', text(entry['why'])),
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
        ...optional('cannotRun', text(entry['cannotRun'])),
      };
}

/** A colour of a log: one of sixteen, or red, green and blue. Anything else is no colour. */
function logColour(value: unknown): LogColour | undefined {
  const byte = (one: unknown): one is number => typeof one === 'number' && Number.isInteger(one) && one >= 0 && one <= 255;
  if (byte(value)) {
    return value < 16 ? value : undefined;
  }
  return Array.isArray(value) && value.length === 3 && byte(value[0]) && byte(value[1]) && byte(value[2]) ? [value[0], value[1], value[2]] : undefined;
}

/** The pieces of a line of `length` that have a look of their own, in order and inside the line. */
function logRuns(value: unknown, length: number): LogRun[] {
  let end = 0;
  return many(value, (run) => {
    const one = record(run);
    const [from, to] = [count(one['from']), count(one['to'])];
    if (from === undefined || to === undefined || from < end || to <= from || to > length) {
      return undefined;
    }
    end = to;
    const flag = (name: 'bold' | 'dim' | 'italic' | 'underline'): object => (one[name] === true ? { [name]: true } : {});
    return { from, to, ...optional('fg', logColour(one['fg'])), ...optional('bg', logColour(one['bg'])), ...flag('bold'), ...flag('dim'), ...flag('italic'), ...flag('underline') };
  }, 200);
}

function logMark(value: unknown, line: string): LogMark {
  const one = record(value);
  const kind = oneOf(['command', 'error', 'warning', ''] as const, one['kind'], '');
  const runs = logRuns(one['runs'], line.length);
  return { ...(kind === '' ? {} : { kind }), ...(runs.length === 0 ? {} : { runs }) };
}

export function jobLog(value: unknown): JobLog {
  const entry = record(value);
  const diagnosis = record(entry['diagnosis']);
  const [said, at] = [text(diagnosis['text']), count(diagnosis['line'])];
  let kept = 0;
  const steps = many(entry['steps'], (step): LogStep | undefined => {
    const one = record(step);
    const [name, first, lines] = [text(one['name']), count(one['firstLine']), count(one['lines'])];
    return name === undefined || first === undefined || first < 1 || lines === undefined || lines < 1 ? undefined : { name, title: text(one['title']) ?? name, firstLine: first, lines, ...optional('seconds', count(one['seconds'])) };
  }, 200);
  return {
    job: whole(entry['job']),
    totalLines: whole(entry['totalLines']),
    complete: entry['complete'] === true,
    sections: many(entry['sections'], (section) => {
      const one = record(section);
      const lines = texts(one['lines']).slice(0, Math.max(0, MAX_LOG_LINES - kept));
      kept += lines.length;
      const marked = Array.isArray(one['marks']) ? one['marks'] : [];
      // A mark belongs to the line at its place: a list of another length says nothing about any.
      const marks = marked.length === texts(one['lines']).length ? lines.map((line, index) => logMark(marked[index], line)) : [];
      return lines.length === 0
        ? undefined
        : {
            title: text(one['title']) ?? '',
            reason: oneOf(['error', 'command', 'end', 'asked', 'found'] as const, one['reason'], 'asked'),
            firstLine: Math.max(1, whole(one['firstLine'])),
            lines,
            ...(marks.some((mark) => mark.kind !== undefined || mark.runs !== undefined) ? { marks } : {}),
          };
    }, 300),
    ...(said === undefined ? {} : { diagnosis: { text: said, line: Math.max(1, whole(at)) } }),
    ...(steps.length === 0 ? {} : { steps }),
    ...optional('found', count(entry['found'])),
  };
}

export const PLANNED_ACTIONS = ['delete', 'replace', 'update', 'create', 'forget', 'none'] as const;

function plannedAttribute(value: unknown): PlannedAttribute | undefined {
  const entry = record(value);
  const name = text(entry['name']);
  return name === undefined ? undefined : { name, forcesReplacement: entry['forcesReplacement'] === true, sensitive: entry['sensitive'] === true, known: entry['known'] !== false };
}

function plannedChange(value: unknown): PlannedChange | undefined {
  const entry = record(value);
  const address = text(entry['address']);
  const type = text(entry['type']) ?? '';
  const group = record(entry['group']);
  return address === undefined
    ? undefined
    : {
        address,
        // What is not known may be the worst there is.
        action: oneOf(PLANNED_ACTIONS, entry['action'], 'delete'),
        type,
        typeName: text(entry['typeName']) ?? type,
        service: text(entry['service']) ?? '',
        provider: text(entry['provider']) ?? '',
        ...optional('module', text(entry['module'])),
        group: { kind: groupKind(group['kind']), name: text(group['name']) ?? '' },
        attributes: many(entry['attributes'], plannedAttribute, 200),
        moreAttributes: whole(entry['moreAttributes']),
        ...optional('reason', text(entry['reason'])),
        ...optional('danger', text(entry['danger'])),
        ...optional('movedFrom', text(entry['movedFrom'])),
        imported: entry['imported'] === true,
      };
}

function pipelinePlan(value: unknown): PipelinePlan | undefined {
  const entry = record(value);
  const job = record(entry['job']);
  const [id, jobId, jobName] = [text(entry['id']), count(job['id']), text(job['name'])];
  if (id === undefined || jobId === undefined || jobName === undefined) {
    return undefined;
  }
  const environmentName = text(record(entry['environment'])['name']);
  const counts = record(entry['counts']);
  const changes = many(entry['changes'], plannedChange);
  const counted = (action: PlannedAction): number => whole(counts[action]);
  return {
    id,
    job: { id: jobId, name: jobName, state: runState(job['state']), url: text(job['url']) ?? '' },
    ...optional('project', text(entry['project'])),
    ...(environmentName === undefined ? {} : { environment: { name: environmentName, production: record(entry['environment'])['production'] === true } }),
    source: oneOf(['json', 'log', 'counts'] as const, entry['source'], 'counts'),
    counts: { create: counted('create'), update: counted('update'), replace: counted('replace'), delete: counted('delete'), forget: counted('forget'), none: counted('none') },
    dangers: Math.max(whole(entry['dangers']), changes.filter((change) => change.danger !== undefined).length),
    changes,
    outputs: texts(entry['outputs']).slice(0, 500),
    // Complete only if the program says so, and nothing was cut or left out here.
    complete: entry['complete'] === true && changes.length === list(entry['changes']).length,
  };
}

export function planAnswer(value: unknown): PlanAnswer {
  const entry = record(value);
  return { ...optional('pipeline', count(entry['pipeline'])), ...optional('commit', text(entry['commit'])), plans: many(entry['plans'], pipelinePlan, 100), notes: texts(entry['notes']).slice(0, 50) };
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
      ...tasks(preview['tasks']),
    },
  };
}

export function outcome(value: unknown): Outcome {
  const entry = record(value);
  return { text: text(entry['text']) ?? 'Done.', ...optional('url', text(entry['url'])), ...optional('next', nextStep(entry['next'])), ...tasks(entry['tasks']) };
}
