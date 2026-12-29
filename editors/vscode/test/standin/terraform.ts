// The Terraform of the invented landscape, and what its pipelines planned with it, in the
// shapes the program answers with. The checkout service has one stack. Beside it lie the
// infrastructure of the shop with several, and the modules of a platform team; a landing
// zone is only known by name.

import type {
  Certainty,
  Finding,
  GroupKind,
  MapEdge,
  MapNode,
  PipelinePlan,
  Place,
  PlanAnswer,
  PlannedAction,
  PlannedAttribute,
  PlannedChange,
  Terraform,
  TerraformCall,
  TerraformEnvironment,
  TerraformGroup,
  TerraformModule,
  TerraformType,
  VersionUse,
} from '../../src/shared/workbench';

const HOST = 'gitlab.example.com';
const HOME = 'shop/checkout-service';
const INFRASTRUCTURE = 'shop/infrastructure';
const MODULES = 'platform/terraform-modules';
const LANDING_ZONE = 'platform/landing-zone';

const idOf = (kind: 'stack' | 'module', project: string, folder: string): string => `${kind}:${HOST}/${project}//${folder}`;

/** The one stack of the repository the stand-in is asked about, and the module it has for itself. */
export const HOME_STACK = idOf('stack', HOME, 'infra');
export const QUEUE_MODULE = idOf('module', HOME, 'infra/modules/queue');
export const INFRASTRUCTURE_STACKS = {
  network: idOf('stack', INFRASTRUCTURE, 'network'),
  platform: idOf('stack', INFRASTRUCTURE, 'platform'),
  data: idOf('stack', INFRASTRUCTURE, 'data'),
  monitoring: idOf('stack', INFRASTRUCTURE, 'monitoring'),
  dev: idOf('stack', INFRASTRUCTURE, 'envs/dev'),
  prod: idOf('stack', INFRASTRUCTURE, 'envs/prod'),
} as const;
export const SHARED_MODULES = {
  postgres: idOf('module', MODULES, 'postgres'),
  storage: idOf('module', MODULES, 'storage'),
  namespace: idOf('module', MODULES, 'kubernetes-namespace'),
} as const;
/** From the registry of the server, and in no repository on this machine. */
export const ALERTS_MODULE = `module:${HOST}/platform/alerts/azurerm`;
export const LANDING_ZONE_STACK = idOf('stack', LANDING_ZONE, 'core');
export const TERRAFORM_REPOSITORIES = { infrastructure: 'repo:infrastructure', modules: 'repo:terraform-modules', landingZone: 'repo:landing-zone' } as const;
export const TERRAFORM_USES = { postgres: 'module:postgres', alerts: 'module:alerts', azurerm: 'provider:azurerm', random: 'provider:random', azapi: 'provider:azapi' } as const;
/** What `gitlab/plan` answers for each pipeline: changes with dangers, a plan that changes nothing, expired files, no plan job. */
export const PLAN_PIPELINES = { changes: 8124, nothing: 8102, expired: 8067, none: 8011 } as const;
export const PLAN_MERGE_REQUEST = 231;
/** The jobs of pipeline 8124, and the one of the pipeline it started in `shop/infrastructure`. */
export const PLAN_JOBS = { dev: 9108, test: 9109, prod: 9110, apply: 9111, data: 77031 } as const;
export const DOWNSTREAM_PIPELINE = 5530;
/**
 * The commits the pipelines ran for. The one with changes ran before the last commit here, so
 * its plans are not about what is checked out; the one without ran for exactly that.
 */
export const PLAN_COMMITS = {
  changes: '3f9d2c81b6e04a57c1d8f2a96b3e7d50c4a1f8e2',
  nothing: 'a41c9e7d05b3f816c2e94a7b0d6f3c518e2a9b47',
  expired: '5d0f3aa9c7e1b24068f5d3a1c9b7e60f42d8a315',
  none: '19e7c44b8a2d6f0531c9e7a4b2d80f6c35a1e9d7',
} as const;

/** What was changed since the stand-in was made, and how large the landscape is. */
export interface TerraformState {
  /** Versions that `repo.changeVersion` wrote, by the id of the use. */
  readonly versions: Readonly<Record<string, string>>;
  /** About this many resources in `shop/infrastructure`. */
  readonly resources?: number;
}

/** A path below `folder`, with the separator `folder` has. */
export function inside(folder: string, ...parts: readonly string[]): string {
  const separator = folder.includes('\\') ? '\\' : '/';
  return [folder, ...parts.flatMap((part) => part.split('/')).filter((part) => part !== '')].join(separator);
}

/** The folder of the repository `name` beside the one at `cwd`. */
export function beside(cwd: string, name: string): string {
  return inside(cwd.replace(/[\\/][^\\/]+$/, ''), name);
}

// The names follow the rules of `crates/codevello-terraform/src/types.rs`, so that a type made
// up here reads as the program would call it. Only what this landscape uses is listed.
const NAMES: Readonly<Record<string, string>> = {
  azurerm_application_insights: 'Application Insights',
  azurerm_cosmosdb_account: 'Cosmos DB account',
  azurerm_cosmosdb_sql_container: 'Cosmos DB container',
  azurerm_cosmosdb_sql_database: 'Cosmos DB database',
  azurerm_key_vault: 'Key vault',
  azurerm_kubernetes_cluster: 'Kubernetes cluster (AKS)',
  azurerm_kubernetes_cluster_node_pool: 'Node pool (AKS)',
  azurerm_linux_function_app: 'Function app (Linux)',
  azurerm_linux_web_app: 'Web app (Linux)',
  azurerm_log_analytics_workspace: 'Log Analytics workspace',
  azurerm_monitor_diagnostic_setting: 'Diagnostic setting',
  azurerm_mssql_database: 'SQL database',
  azurerm_mssql_firewall_rule: 'SQL firewall rule',
  azurerm_mssql_server: 'SQL server',
  azurerm_postgresql_flexible_server: 'PostgreSQL server',
  azurerm_postgresql_flexible_server_database: 'PostgreSQL database',
  azurerm_redis_cache: 'Redis cache',
  azurerm_service_plan: 'App Service plan',
  azurerm_servicebus_namespace: 'Service Bus namespace',
  azurerm_servicebus_queue: 'Service Bus queue',
  azurerm_servicebus_topic: 'Service Bus topic',
  azurerm_storage_container: 'Blob container',
  azurerm_storage_share: 'File share',
  azurerm_user_assigned_identity: 'Managed identity',
};
const WORDS: Readonly<Record<string, string>> = { api: 'API', db: 'DB', dns: 'DNS', ip: 'IP', mssql: 'SQL', nat: 'NAT', postgresql: 'PostgreSQL', sql: 'SQL', vm: 'VM' };
/** The first that fits counts. */
const SERVICES: readonly (readonly [string, readonly string[]])[] = [
  ['Containers', ['_kubernetes_', '_helm_']],
  ['Secrets and keys', ['key_vault', 'secret', 'certificate']],
  ['Databases', ['sql', 'cosmosdb', 'redis', 'database']],
  ['Storage', ['storage', '_disk', 'recovery_services', 'backup']],
  ['Messaging', ['servicebus', 'eventhub']],
  ['Monitoring', ['monitor', 'log_analytics', 'application_insights', 'dashboard', 'diagnostic', 'alert', 'grafana']],
  ['Containers', ['container']],
  ['Web and functions', ['_web_app_', 'function_app', 'service_plan']],
  ['Network', ['network', 'subnet', '_dns_', '_ip_', '_route', 'gateway', 'firewall', 'private_endpoint', 'bastion', 'peering', 'security_group']],
  ['Identity and access', ['_role_', '_policy_', '_identity_']],
  ['Management', ['resource_group', 'management', '_lock_', '_random_']],
];
/** What is gone with a resource of these types. */
const LOSES: readonly (readonly [string, readonly string[]])[] = [
  ['all databases on it', ['azurerm_cosmosdb_account', 'azurerm_mssql_server', 'azurerm_postgresql_flexible_server']],
  ['its data', ['azurerm_cosmosdb_sql_container', 'azurerm_cosmosdb_sql_database', 'azurerm_mssql_database', 'azurerm_postgresql_flexible_server_database', 'azurerm_redis_cache']],
  ['the files in it', ['azurerm_storage_account', 'azurerm_storage_container', 'azurerm_storage_share']],
  ['what is on it', ['kubernetes_persistent_volume_claim']],
  ['the secrets and keys in it', ['azurerm_key_vault']],
  ['its value, and access to whatever was encrypted with it', ['azurerm_key_vault_secret', 'kubernetes_secret']],
  ['the images and packages in it', ['azurerm_container_registry']],
  ['messages that were not read yet', ['azurerm_servicebus_namespace', 'azurerm_servicebus_queue', 'azurerm_servicebus_subscription', 'azurerm_servicebus_topic']],
  ['the logs in it', ['azurerm_application_insights', 'azurerm_log_analytics_workspace']],
  ['everything in it', ['azurerm_kubernetes_cluster', 'azurerm_resource_group', 'kubernetes_namespace']],
];

interface About {
  readonly name: string;
  readonly service: string;
  readonly provider: string;
  readonly loses?: string;
}

function snake(text: string): string {
  return text.replace(/([a-z0-9])([A-Z])/g, '$1_$2').replace(/[^A-Za-z0-9]/g, '_').toLowerCase();
}

/** What a type is. `azure` is the type behind an `azapi_resource`. */
function about(type: string, azure?: string): About {
  const provider = type.split('_')[0] ?? type;
  const key = azure?.toLowerCase() ?? type;
  const spelled = `_${snake(azure ?? type)}_`;
  const own = azure === undefined ? type.slice(provider.length) : snake(azure.split('/').pop() ?? '');
  const said = own.split('_').filter((word) => word !== '').map((word) => WORDS[word] ?? word).join(' ');
  const loses = LOSES.find(([, types]) => types.includes(key))?.[0];
  return {
    name: NAMES[key] ?? said.charAt(0).toUpperCase() + said.slice(1),
    service: SERVICES.find(([, parts]) => parts.some((part) => spelled.includes(part)))?.[0] ?? 'Other',
    provider,
    ...(loses === undefined ? {} : { loses }),
  };
}

interface Group {
  readonly kind: GroupKind;
  readonly name: string;
}
const resourceGroup = (name: string): Group => ({ kind: 'resourceGroup', name });
const namespace = (name: string): Group => ({ kind: 'namespace', name });

interface Resource {
  readonly address: string;
  /** Absent for what names no group and hangs on nothing that does: it goes by its service. */
  readonly group?: Group;
  /** It names no group itself and hangs on something that does. */
  readonly hangs: boolean;
  readonly many: boolean;
  readonly uses: readonly string[];
  readonly azure?: string;
}

/**
 * Resources as one line each: `~address* > used, used`. `~` hangs on something that names the
 * group, `*` is written with `count` or `for_each`, and `@` names the type behind an `azapi_resource`.
 */
function resources(group: Group | undefined, lines: readonly string[]): Resource[] {
  return lines.map((line) => {
    const [left = '', right = ''] = line.split(' > ');
    const [address = '', azure] = left.replace(/^~|\*$/g, '').split('@');
    return { address, ...(group === undefined ? {} : { group }), hangs: left.startsWith('~'), many: left.endsWith('*'), uses: right === '' ? [] : right.split(', '), ...(azure === undefined ? {} : { azure }) };
  });
}

const typeIn = (address: string): string => address.split('.')[0] ?? '';

/** The file a resource is written in: one for each service, as people tend to split them. */
const FILES: Readonly<Record<string, string>> = {
  Databases: 'database.tf',
  Storage: 'storage.tf',
  Network: 'network.tf',
  Monitoring: 'monitoring.tf',
  Messaging: 'messaging.tf',
  Containers: 'kubernetes.tf',
  'Identity and access': 'identity.tf',
  'Secrets and keys': 'secrets.tf',
  'Web and functions': 'app.tf',
};

/** Groups as the program makes them: resource groups and the like by size, then the services. */
function groupsOf(all: readonly Resource[], at: (file: string, line: number) => Place): TerraformGroup[] {
  const lines = new Map<string, number>();
  const groups = new Map<string, { group: Group; read: boolean; types: Map<string, TerraformType> }>();
  for (const one of all) {
    const what = about(typeIn(one.address), one.azure);
    const group = one.group ?? { kind: 'service', name: what.service };
    const key = `${group.kind}:${group.name}`;
    const known = groups.get(key) ?? { group, read: false, types: new Map<string, TerraformType>() };
    groups.set(key, known);
    known.read ||= !one.hangs;
    const type = one.azure ?? typeIn(one.address);
    const file = FILES[what.service] ?? 'main.tf';
    const line = lines.get(file) ?? 1;
    lines.set(file, line + 5 + (one.address.length % 7));
    const listed = known.types.get(type) ?? { type, name: what.name, provider: what.provider, service: what.service, holdsData: what.loses !== undefined, resources: [] };
    known.types.set(type, { ...listed, resources: [...listed.resources, { address: one.address, many: one.many, uses: one.uses, place: at(file, line) }] });
  }
  return [...groups.entries()]
    .map(([id, { group, read, types }]): TerraformGroup => {
      const sorted = [...types.values()].sort((a, b) => a.type.localeCompare(b.type));
      return { id, kind: group.kind, name: group.name, certainty: read ? 'read' : 'guessed', count: sorted.reduce((sum, type) => sum + type.resources.length, 0), types: sorted };
    })
    .sort((a, b) => Number(a.kind === 'service') - Number(b.kind === 'service') || b.count - a.count || a.name.localeCompare(b.name));
}

interface Repository {
  readonly project: string;
  readonly folder: string;
}

type Call = Omit<TerraformCall, 'place'>;

/** A folder with Terraform, as short as it can be said. Paths are inside the repository. */
interface Written {
  readonly folder: string;
  readonly role: TerraformModule['role'];
  readonly certainty?: Certainty;
  readonly resources: readonly Resource[];
  readonly data?: number;
  readonly environments?: readonly (readonly [name: string, by: TerraformEnvironment['by'], certainty: Certainty, path: string, line?: number])[];
  readonly usesWorkspaces?: boolean;
  /** The name of its state in the backend. Without one it has no backend. */
  readonly state?: string;
  readonly providers?: readonly (readonly [name: string, source: string, written?: string, locked?: string])[];
  readonly calls?: readonly Call[];
  /** `hidden`: the name sounds like a credential, so its default is not shown. */
  readonly variables?: readonly (readonly [name: string, type: string, description: string, fallback?: string | undefined, flag?: 'sensitive' | 'hidden'])[];
  readonly outputs?: readonly (readonly [name: string, description: string, sensitive?: boolean])[];
  readonly reads?: readonly (readonly [name: string, state: string, stack: string, certainty: Certainty])[];
  readonly incomplete?: boolean;
}

function unit(repository: Repository, written: Written): TerraformModule {
  const at = (file: string, line?: number): Place => ({ path: inside(repository.folder, written.folder, file), ...(line === undefined ? {} : { line }) });
  const groups = groupsOf(written.resources, at);
  const variables = written.variables ?? [];
  const outputs = written.outputs ?? [];
  return {
    id: idOf(written.role === 'stack' ? 'stack' : 'module', repository.project, written.folder),
    role: written.role,
    roleCertainty: written.certainty ?? 'read',
    name: written.folder,
    folder: written.folder,
    place: at('main.tf', 1),
    environments: (written.environments ?? []).map(([name, by, certainty, path, line]) => ({ name, by, certainty, place: { path: inside(repository.folder, path), ...(line === undefined ? {} : { line }) } })),
    usesWorkspaces: written.usesWorkspaces === true,
    ...(written.role === 'example' ? {} : { requires: '>= 1.6.0' }),
    ...(written.state === undefined ? {} : { backend: { kind: 'azurerm', state: written.state, place: at('backend.tf', 2) } }),
    providers: (written.providers ?? []).map(([name, source, range, locked], index) => ({ name, source, ...(range === undefined ? {} : { written: range }), ...(locked === undefined ? {} : { locked }), place: at('versions.tf', 5 + index * 4) })),
    calls: (written.calls ?? []).map((call, index) => ({ ...call, place: at('modules.tf', 1 + index * 9) })),
    groups,
    counts: { resources: written.resources.length, data: written.data ?? 0, variables: variables.length, outputs: outputs.length },
    variables: variables.map(([name, type, description, fallback, flag], index) => ({
      name,
      type,
      description,
      required: fallback === undefined && flag !== 'hidden',
      ...(fallback === undefined || flag !== undefined ? {} : { default: fallback }),
      sensitive: flag === 'sensitive',
      place: at('variables.tf', 1 + index * 6),
    })),
    outputs: outputs.map(([name, description, sensitive], index) => ({ name, description, sensitive: sensitive === true, place: at('outputs.tf', 1 + index * 5) })),
    reads: (written.reads ?? []).map(([name, state, stack, certainty], index) => ({ name, backend: 'azurerm', state, stack, certainty, place: at('data.tf', 1 + index * 13) })),
    incomplete: written.incomplete === true,
  };
}

/** Stacks first, then modules, then examples; each by folder. */
function ordered(units: readonly TerraformModule[]): TerraformModule[] {
  const rank = { stack: 0, module: 1, example: 2 };
  return [...units].sort((a, b) => rank[a.role] - rank[b.role] || a.folder.localeCompare(b.folder));
}

const NEWEST = { postgres: 'v2.5.0', alerts: '1.4.2', azurerm: '4.12.0', random: '3.7.2', azapi: '1.15.0' } as const;
const LOCKED = { azurerm: '3.117.0', azapi: '1.15.0' } as const;

/** `~> 4.12` for `4.12.0`: a new version is written as exactly as the old one. */
function range(version: string): string {
  return version.startsWith('~>') ? version : `~> ${version.split('.').slice(0, 2).join('.')}`;
}

/** Whether a lock file that holds `locked` satisfies `~> major.minor`. Otherwise `init` stops. */
function admits(written: string, locked: string): boolean {
  const [major = 0, minor = 0] = written.replace(/^[~>=\s]+/, '').split('.').map(Number);
  const [lockedMajor = 0, lockedMinor = 0] = locked.split('.').map(Number);
  return major === lockedMajor && lockedMinor >= minor;
}

/** The versions as the files of the checkout service have them now. */
export function writtenIn(state: TerraformState): { readonly postgres: string; readonly alerts?: string; readonly azurerm: string; readonly random: string; readonly azapi: string } {
  const changed = state.versions;
  const alerts = changed[TERRAFORM_USES.alerts];
  return {
    postgres: changed[TERRAFORM_USES.postgres] ?? 'v2.3.0',
    ...(alerts === undefined ? {} : { alerts }),
    azurerm: range(changed[TERRAFORM_USES.azurerm] ?? '3.90'),
    random: range(changed[TERRAFORM_USES.random] ?? '3.6'),
    azapi: range(changed[TERRAFORM_USES.azapi] ?? '1.15'),
  };
}

const CHECKOUT = resourceGroup('rg-checkout-${var.environment}');
// Its server is one that another stack makes and this one only looks up, so nothing here names the group.
const SHARED_SQL = resourceGroup('rg-shop-shared-sql');

function homeUnits(repository: Repository, state: TerraformState): TerraformModule[] {
  const written = writtenIn(state);
  const stack = unit(repository, {
    folder: 'infra',
    role: 'stack',
    resources: [
      ...resources(CHECKOUT, [
        'azurerm_resource_group.main',
        'azurerm_mssql_server.main > azurerm_resource_group.main, random_password.sql_admin',
        '~azurerm_mssql_database.orders > azurerm_mssql_server.main',
        '~azurerm_mssql_database.payments > azurerm_mssql_server.main',
        '~azurerm_mssql_firewall_rule.runners* > azurerm_mssql_server.main',
        'azurerm_storage_account.receipts > azurerm_resource_group.main, random_id.storage',
        '~azurerm_storage_container.receipts > azurerm_storage_account.receipts',
        '~azurerm_storage_container.exports* > azurerm_storage_account.receipts',
        'azurerm_redis_cache.sessions > azurerm_resource_group.main',
        'azurerm_key_vault.main > azurerm_resource_group.main',
        '~azurerm_key_vault_secret.sql_admin > azurerm_key_vault.main, random_password.sql_admin',
        '~azurerm_key_vault_secret.payment_provider > azurerm_key_vault.main',
        'azurerm_service_plan.main > azurerm_resource_group.main',
        'azurerm_linux_web_app.checkout > azurerm_service_plan.main, azurerm_user_assigned_identity.checkout, azurerm_subnet.app',
        '~azurerm_linux_web_app_slot.staging > azurerm_linux_web_app.checkout',
        'azurerm_linux_function_app.retries > azurerm_service_plan.main, azurerm_storage_account.receipts',
        'azurerm_virtual_network.main > azurerm_resource_group.main',
        'azurerm_subnet.app > azurerm_virtual_network.main',
        'azurerm_subnet.data > azurerm_virtual_network.main',
        'azurerm_network_security_group.app > azurerm_resource_group.main',
        '~azurerm_subnet_network_security_group_association.app > azurerm_subnet.app, azurerm_network_security_group.app',
        'azurerm_private_endpoint.sql > azurerm_subnet.data, azurerm_mssql_server.main',
        'azurerm_private_endpoint.storage > azurerm_subnet.data, azurerm_storage_account.receipts',
        'azurerm_private_dns_zone.sql > azurerm_resource_group.main',
        'azurerm_private_dns_zone_virtual_network_link.sql > azurerm_private_dns_zone.sql, azurerm_virtual_network.main',
        'azurerm_user_assigned_identity.checkout > azurerm_resource_group.main',
        'azurerm_log_analytics_workspace.main > azurerm_resource_group.main',
        'azurerm_application_insights.checkout > azurerm_log_analytics_workspace.main',
        'azurerm_servicebus_namespace.main > azurerm_resource_group.main',
      ]),
      ...resources(SHARED_SQL, [
        '~azurerm_mssql_database.reporting',
        '~azurerm_mssql_firewall_rule.office',
        '~azurerm_mssql_database_extended_auditing_policy.reporting > azurerm_mssql_database.reporting, azurerm_storage_account.receipts',
      ]),
      ...resources(undefined, [
        'azurerm_role_assignment.web_to_vault > azurerm_key_vault.main, azurerm_user_assigned_identity.checkout',
        'azurerm_role_assignment.web_to_storage > azurerm_storage_account.receipts, azurerm_user_assigned_identity.checkout',
        'azurerm_role_assignment.functions_to_bus > azurerm_servicebus_namespace.main, azurerm_linux_function_app.retries',
        'azurerm_role_assignment.runner* > azurerm_resource_group.main',
        'azurerm_monitor_diagnostic_setting.sql > azurerm_mssql_database.orders, azurerm_log_analytics_workspace.main',
        'azurerm_monitor_diagnostic_setting.web > azurerm_linux_web_app.checkout, azurerm_log_analytics_workspace.main',
        'azurerm_monitor_diagnostic_setting.vault > azurerm_key_vault.main, azurerm_log_analytics_workspace.main',
        'azurerm_monitor_diagnostic_setting.storage > azurerm_storage_account.receipts, azurerm_log_analytics_workspace.main',
        'random_password.sql_admin',
        'random_string.suffix',
        'random_id.storage',
        'azapi_resource.sql_failover@Microsoft.Sql/servers/failoverGroups > azurerm_mssql_server.main',
        'azapi_resource.sql_retention@Microsoft.Sql/servers/databases/backupLongTermRetentionPolicies > azurerm_mssql_database.orders',
      ]),
    ],
    data: 4,
    environments: [
      ['dev', 'variables', 'read', 'infra/env/dev.tfvars'],
      ['test', 'variables', 'read', 'infra/env/test.tfvars'],
      ['prod', 'variables', 'read', 'infra/env/prod.tfvars'],
      ['staging', 'variables', 'guessed', 'infra/env/staging.tfvars'],
    ],
    state: 'checkout.tfstate',
    providers: [
      ['azurerm', 'hashicorp/azurerm', written.azurerm, LOCKED.azurerm],
      ['random', 'hashicorp/random', written.random],
      ['azapi', 'azure/azapi', written.azapi, LOCKED.azapi],
    ],
    calls: [
      { name: 'queue', source: './modules/queue', from: 'local', module: QUEUE_MODULE },
      { name: 'postgres', source: `git::https://${HOST}/${MODULES}.git//postgres?ref=${written.postgres}`, from: 'git', version: written.postgres, module: SHARED_MODULES.postgres, use: TERRAFORM_USES.postgres },
      { name: 'alerts', source: `${HOST}/platform/alerts/azurerm`, from: 'registry', ...(written.alerts === undefined ? {} : { version: written.alerts }), module: ALERTS_MODULE, use: TERRAFORM_USES.alerts },
    ],
    variables: [
      ['environment', 'string', 'The environment this stack is for: dev, test or prod.'],
      ['location', 'string', 'The region everything is made in.', '"westeurope"'],
      ['sku_database', 'string', 'The size of the SQL databases.', '"S1"'],
      ['app_instances', 'number', 'How many instances of the web app run.', '2'],
      ['allowed_ips', 'list(string)', 'Addresses that reach the SQL server from outside.', '[]'],
      ['runner_subnets', 'map(string)', 'The subnets of the runners, by name.'],
      ['tags', 'map(string)', 'Tags for every resource.', '{}'],
      ['sql_admin_login', 'string', 'The name of the administrator of the SQL server.', '"checkout_admin"'],
      ['sql_admin_password', 'string', 'Set by the pipeline from a protected variable.', undefined, 'sensitive'],
      ['payment_api_key', 'string', 'The key for the payment provider.', undefined, 'hidden'],
      ['retention_days', 'number', 'How long logs are kept.', '30'],
      ['enable_private_endpoints', 'bool', 'Whether the databases are only reachable from inside the network.', 'true'],
    ],
    outputs: [
      ['app_url', 'Where the checkout answers.'],
      ['sql_server_fqdn', 'The name of the SQL server.'],
      ['storage_account_name', 'The account receipts are kept in.'],
      ['key_vault_uri', 'Where the secrets of the service are.'],
      ['queue_names', 'The queues, by what they are for.'],
      ['sql_connection_string', 'For the service itself.', true],
    ],
    reads: [
      ['network', 'network.tfstate', INFRASTRUCTURE_STACKS.network, 'read'],
      ['landing_zone', 'landing-zone-${var.environment}.tfstate', LANDING_ZONE_STACK, 'guessed'],
    ],
  });
  const queue = unit(repository, {
    folder: 'infra/modules/queue',
    role: 'module',
    resources: [
      ...resources(resourceGroup('var.resource_group_name'), ['azurerm_monitor_metric_alert.backlog* > azurerm_servicebus_queue.this']),
      ...resources(undefined, [
        'azurerm_servicebus_queue.this*',
        'azurerm_servicebus_queue_authorization_rule.send* > azurerm_servicebus_queue.this',
        'azurerm_servicebus_queue_authorization_rule.listen* > azurerm_servicebus_queue.this',
        'azurerm_servicebus_topic.events',
        'azurerm_servicebus_subscription.audit > azurerm_servicebus_topic.events',
      ]),
    ],
    providers: [['azurerm', 'hashicorp/azurerm', '>= 3.90']],
    variables: [
      ['namespace_id', 'string', 'The Service Bus namespace the queues are made in.'],
      ['resource_group_name', 'string', 'Where the alerts are made.'],
      ['queues', 'map(object({ max_delivery_count = number }))', 'The queues, by name.'],
      ['lock_duration', 'string', 'How long a message is held for one reader.', '"PT1M"'],
    ],
    outputs: [
      ['queue_ids', 'The queues, by name.'],
      ['send_rule_ids', 'The rules that allow sending, by queue.'],
    ],
  });
  const example = unit(repository, {
    folder: 'infra/modules/queue/examples/basic',
    role: 'example',
    resources: resources(resourceGroup('rg-queue-example'), ['azurerm_resource_group.example', 'azurerm_servicebus_namespace.example > azurerm_resource_group.example']),
    providers: [['azurerm', 'hashicorp/azurerm', '~> 3.90']],
    calls: [{ name: 'queue', source: '../..', from: 'local', module: QUEUE_MODULE }],
  });
  return [stack, queue, example];
}

const DOMAINS = ['orders', 'payments', 'catalog', 'customers', 'inventory', 'shipping', 'returns', 'pricing', 'search', 'reviews', 'coupons', 'invoices'];
const REGIONS = ['eu', 'us', 'asia'];

/** `orders_eu`, `payments_eu` and so on; once all are used, `orders_eu_2`. */
function generatedName(index: number): string {
  const round = Math.floor(index / (DOMAINS.length * REGIONS.length));
  return `${DOMAINS[index % DOMAINS.length] ?? ''}_${REGIONS[Math.floor(index / DOMAINS.length) % REGIONS.length] ?? ''}${round === 0 ? '' : `_${round + 1}`}`;
}

/** What a generated resource of a type refers to. `*` is anything that was made before it. */
const PARENTS: Readonly<Record<string, string>> = {
  azurerm_mssql_database: 'azurerm_mssql_server',
  azurerm_mssql_firewall_rule: 'azurerm_mssql_server',
  azurerm_mssql_elasticpool: 'azurerm_mssql_server',
  azurerm_storage_container: 'azurerm_storage_account',
  azurerm_storage_share: 'azurerm_storage_account',
  azurerm_storage_management_policy: 'azurerm_storage_account',
  azurerm_cosmosdb_sql_database: 'azurerm_cosmosdb_account',
  azurerm_cosmosdb_sql_container: 'azurerm_cosmosdb_sql_database',
  azurerm_redis_firewall_rule: 'azurerm_redis_cache',
  azurerm_kubernetes_cluster_node_pool: 'azurerm_kubernetes_cluster',
  azurerm_key_vault_secret: 'azurerm_key_vault',
  kubernetes_service: 'kubernetes_deployment',
  kubernetes_ingress_v1: 'kubernetes_service',
  kubernetes_horizontal_pod_autoscaler_v2: 'kubernetes_deployment',
  kubernetes_cluster_role_binding: 'kubernetes_cluster_role',
  azurerm_role_assignment: '*',
  azurerm_monitor_diagnostic_setting: '*',
};
const WRITTEN_MANY: ReadonlySet<string> = new Set(['azurerm_mssql_firewall_rule', 'azurerm_kubernetes_cluster_node_pool', 'azurerm_role_assignment', 'azurerm_storage_container', 'kubernetes_network_policy']);

/** Adds `budget` resources of the types in `pattern`, in turn, with names no other of the stack has. */
function fill(into: Resource[], seen: Map<string, number>, group: Group | undefined, pattern: readonly string[], budget: number): void {
  const before = into.length;
  const made: { type: string; nth: number; address: string }[] = [];
  for (let index = 0; index < budget; index += 1) {
    const type = pattern[index % pattern.length] ?? '';
    const nth = seen.get(type) ?? 0;
    seen.set(type, nth + 1);
    made.push({ type, nth, address: `${type}.${generatedName(nth)}` });
  }
  const byType = new Map<string, string[]>();
  for (const one of made) {
    byType.set(one.type, [...(byType.get(one.type) ?? []), one.address]);
  }
  made.forEach(({ type, nth, address }, index) => {
    const parent = PARENTS[type];
    const candidates = parent === '*' ? into.slice(0, before).map((one) => one.address) : parent === undefined ? [] : (byType.get(parent) ?? []);
    const used = candidates[(parent === '*' ? index * 7 : nth) % Math.max(1, candidates.length)];
    // Of Azure, what refers to another resource mostly names no group itself.
    const hangs = used !== undefined && parent !== '*' && type.startsWith('azurerm_');
    into.push({ address, ...(group === undefined ? {} : { group }), hangs, many: WRITTEN_MANY.has(type) && nth % 3 === 0, uses: used === undefined ? [] : [used] });
  });
}

/** `total` split by `shares`; what rounding leaves over goes to the last. */
function split(total: number, shares: readonly number[]): number[] {
  const parts = shares.slice(0, -1).map((share) => Math.floor(total * share));
  return [...parts, total - parts.reduce((sum, part) => sum + part, 0)];
}

/** What the stacks of fixed size have together: network, monitoring, the two environments and their module. */
const FIXED_RESOURCES = 56;

function infrastructureUnits(repository: Repository, state: TerraformState): TerraformModule[] {
  // The data and the platform grow with what is asked for; the rest of the landscape stays as it is.
  const rest = Math.max(30, Math.min(state.resources ?? 130, 5_000) - FIXED_RESOURCES);
  const [dataBudget = 0, platformBudget = 0] = split(rest, [0.62, 0.38]);
  const azurerm = ['azurerm', 'hashicorp/azurerm', '~> 4.10', NEWEST.azurerm] as const;

  const network = unit(repository, {
    folder: 'network',
    role: 'stack',
    resources: [
      ...resources(resourceGroup('rg-shop-network'), [
        'azurerm_resource_group.network',
        'azurerm_virtual_network.hub > azurerm_resource_group.network',
        'azurerm_virtual_network.spoke* > azurerm_resource_group.network',
        'azurerm_virtual_network_peering.hub_to_spoke* > azurerm_virtual_network.hub, azurerm_virtual_network.spoke',
        'azurerm_virtual_network_peering.spoke_to_hub* > azurerm_virtual_network.spoke, azurerm_virtual_network.hub',
        'azurerm_subnet.firewall > azurerm_virtual_network.hub',
        'azurerm_subnet.bastion > azurerm_virtual_network.hub',
        'azurerm_subnet.workload* > azurerm_virtual_network.spoke',
        'azurerm_network_security_group.workload* > azurerm_resource_group.network',
        '~azurerm_subnet_network_security_group_association.workload* > azurerm_subnet.workload, azurerm_network_security_group.workload',
        'azurerm_public_ip.firewall > azurerm_resource_group.network',
        'azurerm_public_ip.nat > azurerm_resource_group.network',
        'azurerm_public_ip.bastion > azurerm_resource_group.network',
        'azurerm_firewall_policy.hub > azurerm_resource_group.network',
        'azurerm_firewall.hub > azurerm_subnet.firewall, azurerm_public_ip.firewall, azurerm_firewall_policy.hub',
        'azurerm_nat_gateway.egress > azurerm_resource_group.network',
        '~azurerm_nat_gateway_public_ip_association.egress > azurerm_nat_gateway.egress, azurerm_public_ip.nat',
        'azurerm_bastion_host.hub > azurerm_subnet.bastion, azurerm_public_ip.bastion',
        'azurerm_route_table.workload > azurerm_firewall.hub',
        'azurerm_private_dns_zone.internal* > azurerm_resource_group.network',
      ]),
      ...resources(undefined, ['azurerm_management_lock.network > azurerm_resource_group.network', 'azurerm_monitor_diagnostic_setting.firewall > azurerm_firewall.hub']),
    ],
    data: 2,
    environments: [
      ['dev', 'workspace', 'read', '.gitlab-ci.yml', 14],
      ['prod', 'workspace', 'read', '.gitlab-ci.yml', 22],
    ],
    usesWorkspaces: true,
    state: 'network.tfstate',
    providers: [azurerm],
    variables: [
      ['location', 'string', 'The region of the hub.', '"westeurope"'],
      ['address_space', 'list(string)', 'The addresses of the hub.'],
      ['spokes', 'map(object({ address_space = list(string) }))', 'The networks of the teams, by name.'],
      ['tags', 'map(string)', 'Tags for every resource.', '{}'],
    ],
    outputs: [
      ['vnet_id', 'The hub.'],
      ['subnet_ids', 'The subnets for workloads, by name.'],
      ['private_dns_zone_ids', 'The zones names inside the network are kept in.'],
      ['firewall_private_ip', 'Where traffic to the outside goes.'],
    ],
    reads: [['landing_zone', 'landing-zone-${terraform.workspace}.tfstate', LANDING_ZONE_STACK, 'guessed']],
  });

  const inPlatform: Resource[] = [];
  const platformSeen = new Map<string, number>();
  const [cluster = 0, shop = 0, ingress = 0, observed = 0, certificates = 0, batch = 0, clusterWide = 0] = split(platformBudget, [0.3, 0.28, 0.12, 0.1, 0.05, 0.05, 0.1]);
  fill(inPlatform, platformSeen, resourceGroup('rg-shop-platform'), [
    'azurerm_kubernetes_cluster', 'azurerm_kubernetes_cluster_node_pool', 'azurerm_container_registry', 'azurerm_key_vault', 'azurerm_kubernetes_cluster_node_pool', 'azurerm_user_assigned_identity', 'azurerm_key_vault_secret', 'azurerm_log_analytics_workspace',
    'azurerm_kubernetes_cluster_node_pool', 'azurerm_key_vault_secret', 'azurerm_user_assigned_identity', 'azurerm_public_ip', 'azurerm_kubernetes_cluster_node_pool', 'azurerm_key_vault_secret', 'azurerm_user_assigned_identity', 'azurerm_key_vault_secret',
  ], cluster);
  const workloads = ['kubernetes_deployment', 'kubernetes_service', 'kubernetes_config_map', 'kubernetes_secret', 'kubernetes_service_account', 'kubernetes_deployment', 'kubernetes_service', 'kubernetes_ingress_v1', 'kubernetes_horizontal_pod_autoscaler_v2', 'kubernetes_network_policy', 'kubernetes_persistent_volume_claim', 'helm_release'];
  fill(inPlatform, platformSeen, namespace('shop'), workloads, shop);
  fill(inPlatform, platformSeen, namespace('ingress'), ['helm_release', 'kubernetes_config_map', 'kubernetes_secret', 'kubernetes_service'], ingress);
  fill(inPlatform, platformSeen, namespace('monitoring'), ['helm_release', 'kubernetes_config_map', 'kubernetes_persistent_volume_claim', 'kubernetes_secret'], observed);
  fill(inPlatform, platformSeen, namespace('cert-manager'), ['helm_release', 'kubernetes_secret'], certificates);
  fill(inPlatform, platformSeen, namespace('batch'), ['kubernetes_cron_job_v1', 'kubernetes_config_map', 'kubernetes_service_account'], batch);
  fill(inPlatform, platformSeen, undefined, ['kubernetes_namespace', 'kubernetes_cluster_role', 'kubernetes_cluster_role_binding', 'kubernetes_namespace', 'kubernetes_storage_class', 'kubernetes_priority_class'], clusterWide);
  const platform = unit(repository, {
    folder: 'platform',
    role: 'stack',
    resources: inPlatform,
    data: 3,
    environments: [
      ['dev', 'variables', 'read', 'platform/env/dev.tfvars'],
      ['prod', 'variables', 'read', 'platform/env/prod.tfvars'],
    ],
    state: 'platform.tfstate',
    providers: [azurerm, ['kubernetes', 'hashicorp/kubernetes', '~> 2.31', '2.33.0'], ['helm', 'hashicorp/helm', '~> 2.14', '2.16.1']],
    calls: [{ name: 'team_namespaces', source: `git::https://${HOST}/${MODULES}.git//kubernetes-namespace?ref=main`, from: 'git', version: 'main', module: SHARED_MODULES.namespace, use: 'module:kubernetes-namespace' }],
    variables: [
      ['environment', 'string', 'The environment this stack is for.'],
      ['location', 'string', 'The region of the cluster.', '"westeurope"'],
      ['kubernetes_version', 'string', 'The version of the cluster.', '"1.31"'],
      ['node_pools', 'map(object({ vm_size = string, max_count = number }))', 'The node pools, by name.'],
      ['admin_group_ids', 'list(string)', 'The groups that administer the cluster.'],
      ['grafana_admin_password', 'string', 'Set by the pipeline.', undefined, 'sensitive'],
    ],
    outputs: [
      ['cluster_id', 'The cluster.'],
      ['kube_config', 'How to reach the cluster.', true],
      ['registry_login_server', 'Where images are pushed.'],
      ['key_vault_id', 'The vault of the platform.'],
    ],
    reads: [['network', 'network.tfstate', network.id, 'read']],
  });

  const inData: Resource[] = [];
  const dataSeen = new Map<string, number>();
  const [main = 0, archive = 0, documents = 0, cache = 0, access = 0, watched = 0] = split(Math.max(0, dataBudget - 6), [0.58, 0.12, 0.09, 0.07, 0.08, 0.06]);
  fill(inData, dataSeen, resourceGroup('rg-shop-data-${var.environment}'), [
    'azurerm_mssql_server', 'azurerm_mssql_database', 'azurerm_storage_account', 'azurerm_mssql_database', 'azurerm_storage_container', 'azurerm_redis_cache', 'azurerm_mssql_database', 'azurerm_mssql_firewall_rule',
    'azurerm_cosmosdb_account', 'azurerm_mssql_database', 'azurerm_storage_container', 'azurerm_cosmosdb_sql_database', 'azurerm_mssql_elasticpool', 'azurerm_mssql_database', 'azurerm_private_endpoint', 'azurerm_mssql_database',
  ], main);
  fill(inData, dataSeen, resourceGroup('rg-shop-archive'), ['azurerm_storage_account', 'azurerm_storage_container', 'azurerm_storage_share', 'azurerm_storage_container', 'azurerm_storage_management_policy'], archive);
  fill(inData, dataSeen, resourceGroup('rg-shop-documents'), ['azurerm_cosmosdb_account', 'azurerm_cosmosdb_sql_database', 'azurerm_cosmosdb_sql_container', 'azurerm_cosmosdb_sql_container'], documents);
  fill(inData, dataSeen, resourceGroup('rg-shop-cache'), ['azurerm_redis_cache', 'azurerm_redis_firewall_rule'], cache);
  fill(inData, dataSeen, undefined, ['azurerm_role_assignment'], access);
  fill(inData, dataSeen, undefined, ['azurerm_monitor_diagnostic_setting'], watched);
  // The zone is one of the network stack, which this one only looks up.
  inData.push(...resources(resourceGroup('rg-shop-network'), ['~azurerm_private_dns_a_record.sql', '~azurerm_private_dns_a_record.storage', '~azurerm_private_dns_a_record.redis']));
  inData.push(...resources(undefined, ['random_password.sql_admin', 'random_id.storage_suffix', 'azurerm_management_lock.data']));
  const data = unit(repository, {
    folder: 'data',
    role: 'stack',
    resources: inData,
    data: 5,
    environments: [
      ['dev', 'backend', 'read', 'data/env/dev.tfbackend'],
      ['prod', 'backend', 'read', 'data/env/prod.tfbackend'],
    ],
    state: 'data-${var.environment}.tfstate',
    providers: [azurerm, ['random', 'hashicorp/random', '~> 3.6', NEWEST.random]],
    calls: [
      { name: 'analytics', source: `git::https://${HOST}/${MODULES}.git//postgres?ref=${NEWEST.postgres}`, from: 'git', version: NEWEST.postgres, module: SHARED_MODULES.postgres, use: 'module:postgres' },
      { name: 'exports', source: `git::https://${HOST}/${MODULES}.git//storage?ref=v1.8.0`, from: 'git', version: 'v1.8.0', module: SHARED_MODULES.storage, use: 'module:storage' },
    ],
    variables: [
      ['environment', 'string', 'The environment this stack is for.'],
      ['location', 'string', 'The region of the data.', '"westeurope"'],
      ['databases', 'map(object({ sku_name = string, max_size_gb = number }))', 'The SQL databases, by name.'],
      ['sql_admin_password', 'string', 'Set by the pipeline.', undefined, 'sensitive'],
      ['retention_days', 'number', 'How long backups are kept.', '35'],
      ['allowed_subnets', 'list(string)', 'The subnets that reach the data.', '[]'],
    ],
    outputs: [
      ['sql_server_ids', 'The SQL servers, by name.'],
      ['storage_account_ids', 'The storage accounts, by name.'],
      ['redis_hostnames', 'The caches, by name.'],
      ['cosmos_endpoint', 'Where the documents are.'],
      ['connection_strings', 'For the services that read the data.', true],
    ],
    reads: [['network', 'network.tfstate', network.id, 'read']],
  });

  const monitoring = unit(repository, {
    folder: 'monitoring',
    role: 'stack',
    // It has neither a backend nor a lock file: that it is run on its own is only likely.
    certainty: 'guessed',
    resources: [
      ...resources(resourceGroup('rg-shop-monitoring'), [
        'azurerm_resource_group.monitoring',
        'azurerm_log_analytics_workspace.central > azurerm_resource_group.monitoring',
        'azurerm_application_insights.shop > azurerm_log_analytics_workspace.central',
        'azurerm_monitor_action_group.oncall > azurerm_resource_group.monitoring',
        'azurerm_monitor_action_group.team > azurerm_resource_group.monitoring',
        'azurerm_monitor_metric_alert.cpu* > azurerm_monitor_action_group.oncall',
        'azurerm_monitor_metric_alert.errors > azurerm_application_insights.shop, azurerm_monitor_action_group.oncall',
        'azurerm_monitor_scheduled_query_rules_alert_v2.failed_orders > azurerm_log_analytics_workspace.central, azurerm_monitor_action_group.team',
        'azurerm_portal_dashboard.overview > azurerm_resource_group.monitoring',
        'azurerm_monitor_workspace.metrics > azurerm_resource_group.monitoring',
        'azurerm_dashboard_grafana.main > azurerm_monitor_workspace.metrics',
      ]),
      ...resources(undefined, [
        'azurerm_role_assignment.grafana_reader > azurerm_dashboard_grafana.main',
        'azurerm_monitor_diagnostic_setting.subscription > azurerm_log_analytics_workspace.central',
        'azurerm_monitor_diagnostic_setting.activity > azurerm_log_analytics_workspace.central',
      ]),
    ],
    data: 2,
    providers: [['azurerm', 'hashicorp/azurerm', '~> 4.10']],
    variables: [
      ['location', 'string', 'The region of the workspace.', '"westeurope"'],
      ['oncall_address', 'string', 'Where alerts are sent.'],
      ['alert_thresholds', 'map(number)', 'When an alert fires, by name.', '{}'],
    ],
    outputs: [
      ['workspace_id', 'Where logs are sent.'],
      ['action_group_ids', 'Who is told, by name.'],
    ],
    reads: [['platform', 'platform.tfstate', platform.id, 'read']],
  });

  const appEnvironment = unit(repository, {
    folder: 'modules/app-environment',
    role: 'module',
    resources: [
      ...resources(resourceGroup('var.resource_group_name'), [
        'azurerm_service_plan.this',
        'azurerm_linux_web_app.this* > azurerm_service_plan.this',
        '~azurerm_linux_web_app_slot.preview* > azurerm_linux_web_app.this',
        'azurerm_application_insights.this',
        'azurerm_key_vault.this',
        '~azurerm_key_vault_secret.settings* > azurerm_key_vault.this',
      ]),
      ...resources(undefined, ['azurerm_role_assignment.app_to_vault* > azurerm_key_vault.this, azurerm_linux_web_app.this', 'azurerm_monitor_diagnostic_setting.app* > azurerm_linux_web_app.this']),
    ],
    providers: [['azurerm', 'hashicorp/azurerm', '>= 4.0']],
    variables: [
      ['resource_group_name', 'string', 'Where everything is made.'],
      ['apps', 'map(object({ sku_name = string }))', 'The web apps, by name.'],
      ['workspace_id', 'string', 'Where logs are sent.'],
    ],
    outputs: [['app_urls', 'Where the apps answer, by name.']],
  });
  const environment = (name: 'dev' | 'prod'): TerraformModule =>
    unit(repository, {
      folder: `envs/${name}`,
      role: 'stack',
      resources: [
        ...resources(resourceGroup(`rg-shop-${name}`), ['azurerm_resource_group.env', 'azurerm_dns_zone.env > azurerm_resource_group.env', 'azurerm_dns_cname_record.shop* > azurerm_dns_zone.env', 'azurerm_user_assigned_identity.deployer > azurerm_resource_group.env']),
        ...resources(undefined, ['azurerm_role_assignment.deployer* > azurerm_user_assigned_identity.deployer', 'azurerm_management_lock.env > azurerm_resource_group.env']),
      ],
      data: 1,
      environments: [[name, 'folder', 'read', `envs/${name}/main.tf`]],
      state: `env-${name}.tfstate`,
      providers: [azurerm],
      calls: [{ name: 'apps', source: '../../modules/app-environment', from: 'local', module: appEnvironment.id }],
      variables: [
        ['location', 'string', 'The region of the environment.', '"westeurope"'],
        ['dns_zone', 'string', 'The zone the apps answer in.'],
        ['tags', 'map(string)', 'Tags for every resource.', '{}'],
      ],
      outputs: [['app_urls', 'Where the apps answer, by name.']],
      reads: [
        ['platform', 'platform.tfstate', platform.id, 'read'],
        // The name of the state has a variable in it on the side that writes.
        ['data', `data-${name}.tfstate`, data.id, 'guessed'],
      ],
      // A file of it is being written right now.
      incomplete: name === 'dev',
    });
  return [network, platform, data, monitoring, environment('dev'), environment('prod'), appEnvironment];
}

function sharedUnits(repository: Repository): TerraformModule[] {
  const given = resourceGroup('var.resource_group_name');
  const azurerm = ['azurerm', 'hashicorp/azurerm', '>= 3.90'] as const;
  const postgres = unit(repository, {
    folder: 'postgres',
    role: 'module',
    resources: [
      ...resources(given, [
        'azurerm_postgresql_flexible_server.this > random_password.admin',
        '~azurerm_postgresql_flexible_server_database.this* > azurerm_postgresql_flexible_server.this',
        '~azurerm_postgresql_flexible_server_configuration.this* > azurerm_postgresql_flexible_server.this',
        '~azurerm_postgresql_flexible_server_firewall_rule.this* > azurerm_postgresql_flexible_server.this',
        'azurerm_private_endpoint.this* > azurerm_postgresql_flexible_server.this',
      ]),
      ...resources(undefined, ['azurerm_monitor_diagnostic_setting.this > azurerm_postgresql_flexible_server.this', 'random_password.admin', 'azurerm_key_vault_secret.admin > random_password.admin']),
    ],
    providers: [azurerm, ['random', 'hashicorp/random', '>= 3.5']],
    variables: [
      ['name', 'string', 'The name of the server.'],
      ['resource_group_name', 'string', 'Where the server is made.'],
      ['location', 'string', 'The region of the server.'],
      ['sku_name', 'string', 'The size of the server.', '"GP_Standard_D2s_v3"'],
      ['storage_mb', 'number', 'How much the server can hold.', '32768'],
      ['databases', 'list(string)', 'The databases on the server.', '[]'],
      ['key_vault_id', 'string', 'Where the password of the administrator is put.'],
      ['administrator_password', 'string', 'The password of the administrator. Without one the module makes it.', 'null', 'sensitive'],
      ['zone_redundant', 'bool', 'Whether a second zone takes over.', 'false'],
    ],
    outputs: [
      ['server_id', 'The server.'],
      ['fqdn', 'The name of the server.'],
      ['database_ids', 'The databases, by name.'],
      ['connection_string', 'For the administrator.', true],
    ],
  });
  const storage = unit(repository, {
    folder: 'storage',
    role: 'module',
    // Nothing in the repository calls it: it is a module by where it lies.
    certainty: 'guessed',
    resources: [
      ...resources(given, ['azurerm_storage_account.this', '~azurerm_storage_container.this* > azurerm_storage_account.this', '~azurerm_storage_management_policy.this > azurerm_storage_account.this', 'azurerm_private_endpoint.blob* > azurerm_storage_account.this']),
      ...resources(undefined, ['azurerm_role_assignment.readers* > azurerm_storage_account.this']),
    ],
    providers: [azurerm],
    variables: [
      ['name', 'string', 'The name of the account.'],
      ['resource_group_name', 'string', 'Where the account is made.'],
      ['containers', 'list(string)', 'The containers in the account.', '[]'],
      ['delete_after_days', 'number', 'When old files are removed.', '365'],
      ['reader_ids', 'list(string)', 'Who may read.', '[]'],
    ],
    outputs: [
      ['account_id', 'The account.'],
      ['container_ids', 'The containers, by name.'],
    ],
  });
  const team = unit(repository, {
    folder: 'kubernetes-namespace',
    role: 'module',
    certainty: 'guessed',
    resources: resources(namespace('var.name'), [
      'kubernetes_namespace.this',
      'kubernetes_resource_quota.this > kubernetes_namespace.this',
      'kubernetes_limit_range.this > kubernetes_namespace.this',
      'kubernetes_network_policy.default_deny > kubernetes_namespace.this',
      'kubernetes_role_binding.developers* > kubernetes_namespace.this',
      'kubernetes_service_account.deployer > kubernetes_namespace.this',
    ]),
    providers: [['kubernetes', 'hashicorp/kubernetes', '>= 2.30']],
    variables: [
      ['name', 'string', 'The name of the namespace.'],
      ['developer_group_ids', 'list(string)', 'The groups that may deploy.', '[]'],
      ['cpu_limit', 'string', 'What all pods together may use.', '"8"'],
    ],
    outputs: [['name', 'The namespace.']],
  });
  const example = unit(repository, {
    folder: 'examples/postgres',
    role: 'example',
    resources: resources(resourceGroup('rg-postgres-example'), ['azurerm_resource_group.example', 'azurerm_key_vault.example > azurerm_resource_group.example']),
    providers: [['azurerm', 'hashicorp/azurerm', '~> 4.0']],
    calls: [{ name: 'postgres', source: '../../postgres', from: 'local', module: postgres.id }],
  });
  return [postgres, storage, team, example];
}

/** A module of `platform/terraform-modules` as its files say it, for what it takes to call it. */
export function sharedModule(cwd: string, id: string): TerraformModule | undefined {
  return sharedUnits({ project: MODULES, folder: beside(cwd, 'terraform-modules') }).find((one) => one.id === id && one.role === 'module');
}

/** Repositories beside the checkout service that have no Terraform. */
const WITHOUT: ReadonlySet<string> = new Set(['storefront', 'orders-sdk', 'payments', 'search', 'ci-modules', 'ci-templates', 'base-images', 'runner-fleet', 'deploy-config', 'basket-service', 'service-template', 'landing-zone']);

export const NO_TERRAFORM: Terraform = { modules: [], findings: [], unread: [], truncated: false };

/**
 * `repo/terraform` for the repository at `cwd`. The folders `infrastructure` and
 * `terraform-modules` are the two beside the checkout service; every other folder that is
 * not one of its neighbours is the checkout service itself.
 */
export function terraformOf(cwd: string, state: TerraformState): Terraform {
  const name = cwd.split(/[\\/]/).filter((part) => part !== '').pop() ?? '';
  if (WITHOUT.has(name)) {
    return NO_TERRAFORM;
  }
  if (name === 'infrastructure') {
    const modules = ordered(infrastructureUnits({ project: INFRASTRUCTURE, folder: cwd }, state));
    const unlocked = modules.find((one) => one.id === INFRASTRUCTURE_STACKS.monitoring)?.providers[0]?.place;
    const finding: Finding = { id: 'no-lock-file', severity: 'note', text: '`monitoring` has no lock file, so every `terraform init` may take other versions of its providers. Commit `.terraform.lock.hcl`.', ...(unlocked === undefined ? {} : { place: unlocked }) };
    return { modules, findings: [finding], unread: [], truncated: false };
  }
  if (name === 'terraform-modules') {
    return { modules: ordered(sharedUnits({ project: MODULES, folder: cwd })), findings: [], unread: [], truncated: false };
  }
  const modules = ordered(homeUnits({ project: HOME, folder: cwd }, state));
  const hidden = modules[0]?.variables.find((variable) => variable.name === 'payment_api_key')?.place;
  return {
    modules,
    findings: [
      {
        id: 'secret-in-default',
        severity: 'warning',
        text: 'The variable `payment_api_key` has a default that seems to be a secret, readable for everybody who can see the repository. If it is one, take it out and replace it with a new one.',
        ...(hidden === undefined ? {} : { place: hidden }),
      },
    ],
    unread: [{ what: 'Terragrunt', place: { path: inside(cwd, 'infra/terragrunt.hcl') } }],
    truncated: false,
  };
}

/** The uses of versions in the stack of the checkout service: two modules and three providers. */
export function terraformUses(cwd: string, state: TerraformState): VersionUse[] {
  const written = writtenIn(state);
  const stack = homeUnits({ project: HOME, folder: cwd }, state)[0];
  const fallback: Place = { path: inside(cwd, 'infra/main.tf') };
  const call = (name: string): Place => stack?.calls.find((one) => one.name === name)?.place ?? fallback;
  const provider = (name: string): Place => stack?.providers.find((one) => one.name === name)?.place ?? fallback;
  return [
    { id: TERRAFORM_USES.postgres, kind: 'module', name: `${MODULES}//postgres`, written: written.postgres, pin: 'tag', newest: NEWEST.postgres, state: written.postgres === NEWEST.postgres ? 'current' : 'outdated', available: [NEWEST.postgres, 'v2.4.1', 'v2.4.0', 'v2.3.0', 'v2.2.1'], place: call('postgres') },
    // Without a version it takes the newest at every `init`: the lock file does not cover modules.
    {
      id: TERRAFORM_USES.alerts,
      kind: 'module',
      name: 'platform/alerts/azurerm',
      ...(written.alerts === undefined ? {} : { written: written.alerts }),
      pin: written.alerts === undefined ? 'none' : 'tag',
      newest: NEWEST.alerts,
      state: written.alerts === undefined ? 'moving' : written.alerts === NEWEST.alerts ? 'current' : 'outdated',
      available: [NEWEST.alerts, '1.4.0', '1.3.5'],
      place: call('alerts'),
    },
    // The newest is what `shop/infrastructure` locks. No registry is asked.
    { id: TERRAFORM_USES.azurerm, kind: 'provider', name: 'hashicorp/azurerm', written: written.azurerm, pin: 'range', locked: LOCKED.azurerm, newest: NEWEST.azurerm, state: admits(written.azurerm, LOCKED.azurerm) ? 'outdated' : 'missing', available: [NEWEST.azurerm, LOCKED.azurerm], place: provider('azurerm') },
    // The lock file has none: `init` stops.
    { id: TERRAFORM_USES.random, kind: 'provider', name: 'hashicorp/random', written: written.random, pin: 'range', newest: NEWEST.random, state: 'missing', available: [NEWEST.random], place: provider('random') },
    { id: TERRAFORM_USES.azapi, kind: 'provider', name: 'azure/azapi', written: written.azapi, pin: 'range', locked: LOCKED.azapi, newest: NEWEST.azapi, state: admits(written.azapi, LOCKED.azapi) ? 'current' : 'missing', available: [NEWEST.azapi], place: provider('azapi') },
  ];
}

/** What changing the version of a module or a provider writes, and what is left to do by hand. */
export function versionChange(use: VersionUse, to: string): { readonly writes: string; readonly detail: string; readonly warnings: readonly string[] } {
  if (use.kind === 'provider') {
    const writes = range(to);
    return {
      writes,
      detail: `-       version = "${use.written ?? ''}"\n+       version = "${writes}"`,
      warnings: use.locked === undefined ? ['The lock file has no entry for it. Run `terraform init` in that folder afterwards, and commit the lock file.'] : [`The lock file still holds \`${use.locked}\`. Run \`terraform init -upgrade\` in that folder afterwards, and commit the lock file.`],
    };
  }
  return {
    writes: to,
    detail: use.written === undefined ? `+   version = "${to}"` : `-   source = "…?ref=${use.written}"\n+   source = "…?ref=${to}"`,
    warnings: use.written === undefined ? [] : ['The module is fetched again at the next `terraform init`.'],
  };
}

function nodeOf(repository: Repository, one: TerraformModule, all: readonly TerraformModule[]): MapNode {
  // What a stack makes counts the modules beside it too.
  const reached = one.calls.flatMap((call) => all.filter((other) => other.id === call.module && call.from === 'local'));
  const stack = one.role === 'stack';
  return {
    id: one.id,
    kind: stack ? 'stack' : 'module',
    label: one.name,
    detail: repository.project,
    place: one.place,
    ...(stack ? { environments: one.environments.map((environment) => environment.name), resources: reached.reduce((sum, other) => sum + other.counts.resources, one.counts.resources) } : {}),
    certainty: one.roleCertainty,
    findings: [],
  };
}

/** What a stack or module takes from others. `own` adds the modules of its own repository. */
function edgesOf(one: TerraformModule, own: boolean): MapEdge[] {
  const calls = one.calls
    .filter((call) => call.module !== undefined && (own || call.from !== 'local'))
    .map((call): MapEdge => {
      const label = call.version === undefined ? undefined : call.from === 'git' ? `?ref=${call.version}` : call.version;
      const pin = call.from === 'local' ? undefined : call.version === undefined || /^(main|master|dev)$/.test(call.version) ? 'moving' : 'pinned';
      return { from: one.id, to: call.module ?? '', kind: 'module', ...(label === undefined ? {} : { label }), ...(pin === undefined ? {} : { pin }), places: [call.place], certainty: 'read' };
    });
  const reads = one.reads.filter((read) => read.stack !== undefined).map((read): MapEdge => ({ from: one.id, to: read.stack ?? '', kind: 'state', ...(read.state === undefined ? {} : { label: read.state }), places: [read.place], certainty: read.certainty }));
  return [...calls, ...reads];
}

/**
 * The stacks and modules for `repo/map`. The map of the repository has what it takes from
 * elsewhere; the map of the folder has every stack, and no module that only its own repository calls.
 */
export function terraformMap(cwd: string, folder: boolean, repository: string, state: TerraformState): { readonly nodes: MapNode[]; readonly edges: MapEdge[] } {
  const repositories = {
    home: { project: HOME, folder: cwd },
    infrastructure: { project: INFRASTRUCTURE, folder: beside(cwd, 'infrastructure') },
    modules: { project: MODULES, folder: beside(cwd, 'terraform-modules') },
  };
  const own = homeUnits(repositories.home, state);
  const infrastructure = infrastructureUnits(repositories.infrastructure, state);
  const shared = sharedUnits(repositories.modules);
  const [stack, queue] = own;
  if (stack === undefined || queue === undefined) {
    return { nodes: [], edges: [] };
  }
  const ids = TERRAFORM_REPOSITORIES;
  const nodes: MapNode[] = [
    { id: ids.infrastructure, kind: 'repository', label: INFRASTRUCTURE, detail: 'What the shop runs on, as Terraform.', folder: repositories.infrastructure.folder, repositoryKind: 'infrastructure', certainty: 'read', findings: [] },
    { id: ids.modules, kind: 'repository', label: MODULES, detail: 'Modules of Terraform that every team calls.', folder: repositories.modules.folder, repositoryKind: 'library', certainty: 'read', findings: [] },
    { id: ids.landingZone, kind: 'repository', label: LANDING_ZONE, detail: 'Named by a state that is read. It is not on this machine.', repositoryKind: 'infrastructure', certainty: 'guessed', findings: [] },
    nodeOf(repositories.home, stack, own),
    { id: ALERTS_MODULE, kind: 'module', label: 'platform/alerts/azurerm', detail: `From the registry of ${HOST}.`, certainty: 'read', findings: [] },
    { id: LANDING_ZONE_STACK, kind: 'stack', label: 'core', detail: LANDING_ZONE, certainty: 'guessed', findings: [] },
  ];
  const edges: MapEdge[] = [{ from: repository, to: stack.id, kind: 'stack', places: [], certainty: 'read' }, ...edgesOf(stack, !folder), { from: ids.landingZone, to: LANDING_ZONE_STACK, kind: 'stack', places: [], certainty: 'guessed' }];
  const stacks = infrastructure.filter((one) => one.role === 'stack' && (folder || one.id === INFRASTRUCTURE_STACKS.network));
  const modules = shared.filter((one) => one.role === 'module' && (folder || one.id === SHARED_MODULES.postgres));
  if (!folder) {
    nodes.push(nodeOf(repositories.home, queue, own));
  }
  for (const one of stacks) {
    nodes.push(nodeOf(repositories.infrastructure, one, infrastructure));
    edges.push({ from: ids.infrastructure, to: one.id, kind: 'stack', places: [], certainty: one.roleCertainty });
    if (folder) {
      edges.push(...edgesOf(one, false));
    }
  }
  for (const one of modules) {
    nodes.push(nodeOf(repositories.modules, one, shared));
    edges.push({ from: ids.modules, to: one.id, kind: 'publishes', places: [], certainty: 'read' });
  }
  return { nodes, edges };
}

const ACTION_ORDER: readonly PlannedAction[] = ['delete', 'replace', 'update', 'create', 'forget', 'none'];

/** One change of a plan. Attributes are names with marks: `!` forces a replacement, `#` is sensitive, `?` is not known yet. */
interface Planned {
  readonly address: string;
  readonly action: PlannedAction;
  readonly attributes?: readonly string[];
  readonly more?: number;
  readonly reason?: string;
  readonly movedFrom?: string;
  readonly imported?: boolean;
}

function attribute(marked: string): PlannedAttribute {
  const name = marked.replace(/^[!#?]+/, '');
  const marks = marked.slice(0, marked.length - name.length);
  return { name, forcesReplacement: marks.includes('!'), sensitive: marks.includes('#'), known: !marks.includes('?') };
}

/** The address as the files have it: without the modules it is in, and without its key or number. */
export function writtenAddress(address: string): string {
  return address.replace(/^(module\.[^.[]+(\[[^\]]*\])?\.)+/, '').replace(/\[[^\]]*\]$/, '');
}

/** A change as the program says it: what the type is and which group it is in come from the files of `stack`. */
function change(stack: TerraformModule, all: readonly TerraformModule[], planned: Planned): PlannedChange {
  const written = writtenAddress(planned.address);
  const module = /^(?:module\.[^.[]+(?:\[[^\]]*\])?\.)+/.exec(planned.address)?.[0].slice(0, -1);
  const called = module?.split('.')[1]?.replace(/\[.*$/, '');
  const where = module === undefined ? stack : all.find((one) => one.id === stack.calls.find((call) => call.name === called && call.from === 'local')?.module);
  const found = where?.groups.flatMap((group) => group.types.map((type) => ({ group, type }))).find(({ type }) => type.resources.some((resource) => resource.address === written));
  const what = about(typeIn(written), typeIn(written).startsWith('azapi') ? found?.type.type : undefined);
  const lost = planned.action === 'delete' || planned.action === 'replace';
  const attributes = (planned.attributes ?? []).map(attribute).sort((a, b) => Number(b.forcesReplacement) - Number(a.forcesReplacement) || a.name.localeCompare(b.name));
  return {
    address: planned.address,
    action: planned.action,
    type: found?.type.type ?? typeIn(written),
    typeName: what.name,
    service: what.service,
    provider: what.provider,
    ...(module === undefined ? {} : { module }),
    group: found === undefined ? { kind: 'service', name: what.service } : { kind: found.group.kind, name: found.group.name },
    attributes,
    moreAttributes: planned.more ?? 0,
    ...(planned.reason === undefined ? {} : { reason: planned.reason }),
    ...(lost && what.loses !== undefined ? { danger: `This ${what.name} ${planned.action === 'delete' ? 'is deleted' : 'is deleted and made anew'}. Lost with it: ${what.loses}.` } : {}),
    ...(planned.movedFrom === undefined ? {} : { movedFrom: planned.movedFrom }),
    imported: planned.imported === true,
  };
}

interface PlanJob {
  readonly id: number;
  readonly name: string;
  readonly project: string;
}

function plan(job: PlanJob, source: PipelinePlan['source'], changes: readonly PlannedChange[], more: { readonly environment?: string; readonly downstream?: boolean; readonly outputs?: readonly string[]; readonly complete: boolean; readonly unchanged?: number; readonly counts?: Partial<Record<PlannedAction, number>> }): PipelinePlan {
  const counted = (action: PlannedAction): number => more.counts?.[action] ?? changes.filter((one) => one.action === action).length;
  // The most dangerous first, as the program sorts them.
  const sorted = [...changes].sort((a, b) => Number(a.danger === undefined) - Number(b.danger === undefined) || ACTION_ORDER.indexOf(a.action) - ACTION_ORDER.indexOf(b.action));
  return {
    id: `${job.id}:1`,
    job: { id: job.id, name: job.name, state: 'success', url: `https://${HOST}/${job.project}/-/jobs/${job.id}` },
    ...(more.downstream === true ? { project: job.project } : {}),
    ...(more.environment === undefined ? {} : { environment: { name: more.environment, production: more.environment === 'prod' } }),
    source,
    counts: { create: counted('create'), update: counted('update'), replace: counted('replace'), delete: counted('delete'), forget: counted('forget'), none: more.unchanged ?? 0 },
    dangers: changes.filter((one) => one.danger !== undefined).length,
    changes: sorted,
    outputs: more.outputs ?? [],
    complete: more.complete,
  };
}

/** What the pipelines of the checkout service planned: every plan there is, by the pipeline it belongs to. */
function plans(cwd: string, state: TerraformState): Readonly<Record<number, PlanAnswer>> {
  const own = homeUnits({ project: HOME, folder: cwd }, state);
  const infrastructure = infrastructureUnits({ project: INFRASTRUCTURE, folder: beside(cwd, 'infrastructure') }, state);
  const [stack] = own;
  const data = infrastructure.find((one) => one.id === INFRASTRUCTURE_STACKS.data);
  if (stack === undefined || data === undefined) {
    return {};
  }
  const here = (planned: Planned): PlannedChange => change(stack, own, planned);
  const unchanged = stack.counts.resources + (own[1]?.counts.resources ?? 0);
  const prod = plan(
    { id: PLAN_JOBS.prod, name: 'plan:prod', project: HOME },
    'json',
    [
      here({ address: 'azurerm_storage_container.exports[1]', action: 'delete', reason: '`count` is smaller than before.' }),
      here({ address: 'azurerm_mssql_database.orders', action: 'replace', attributes: ['!collation', 'max_size_gb', 'sku_name'] }),
      here({ address: 'azurerm_key_vault_secret.payment_provider', action: 'replace', attributes: ['!name', '#value', 'expiration_date', '?version'] }),
      here({ address: 'azurerm_mssql_firewall_rule.runners["build-2"]', action: 'delete', reason: 'Its key is no longer in `for_each`.' }),
      here({ address: 'azurerm_subnet_network_security_group_association.app', action: 'replace', attributes: ['!?network_security_group_id'] }),
      here({ address: 'azurerm_private_endpoint.sql', action: 'replace', attributes: ['!?private_service_connection.private_connection_resource_id', 'subnet_id', '?custom_dns_configs'], reason: 'Something it is told to be replaced with changes.' }),
      here({ address: 'azurerm_mssql_server.main', action: 'update', attributes: ['#administrator_login_password', 'minimum_tls_version', 'tags'] }),
      here({ address: 'azurerm_linux_web_app.checkout', action: 'update', attributes: ['#app_settings', 'https_only', 'site_config.always_on', 'site_config.application_stack.node_version', 'site_config.health_check_path', 'tags'], more: 9 }),
      here({ address: 'azurerm_redis_cache.sessions', action: 'update', attributes: ['capacity', 'redis_configuration.maxmemory_policy'] }),
      here({ address: 'module.queue.azurerm_servicebus_queue.this["orders"]', action: 'update', attributes: ['lock_duration', 'max_delivery_count'] }),
      here({ address: 'azurerm_application_insights.checkout', action: 'update', attributes: ['retention_in_days'], movedFrom: 'azurerm_application_insights.main' }),
      here({ address: 'azurerm_private_dns_zone.sql', action: 'update', attributes: ['tags'], imported: true }),
      here({ address: 'module.queue.azurerm_servicebus_queue.this["refunds"]', action: 'create', attributes: ['name', '?namespace_id', 'max_delivery_count', '?id'] }),
      here({ address: 'azurerm_monitor_diagnostic_setting.storage', action: 'create', attributes: ['name', '?target_resource_id', '?log_analytics_workspace_id', 'enabled_log.category_group'] }),
      // Made by the module from Git, so no file of this repository has it.
      here({ address: 'module.postgres.azurerm_postgresql_flexible_server_configuration.this["max_connections"]', action: 'create', attributes: ['name', '?server_id', 'value'] }),
      // A `removed` block: the files no longer have it, and it stays in the cloud.
      here({ address: 'azurerm_storage_account.legacy_exports', action: 'forget' }),
    ],
    { environment: 'prod', outputs: ['queue_names', 'sql_server_fqdn'], complete: true, unchanged: unchanged - 12 },
  );
  const test = plan(
    { id: PLAN_JOBS.test, name: 'plan:test', project: HOME },
    'log',
    [
      here({ address: 'azurerm_mssql_firewall_rule.runners["build-2"]', action: 'delete' }),
      here({ address: 'azurerm_subnet_network_security_group_association.app', action: 'replace', attributes: ['!?network_security_group_id'] }),
      here({ address: 'azurerm_linux_web_app.checkout', action: 'update', attributes: ['#app_settings', 'site_config.always_on'] }),
      here({ address: 'azurerm_redis_cache.sessions', action: 'update', attributes: ['capacity'] }),
      here({ address: 'azurerm_monitor_diagnostic_setting.storage', action: 'create', attributes: ['name', '?target_resource_id'] }),
    ],
    // The log was cut off by the server before the line that sums up.
    { environment: 'test', complete: false },
  );
  const dev = plan({ id: PLAN_JOBS.dev, name: 'plan:dev', project: HOME }, 'counts', [], { environment: 'dev', complete: false, counts: { create: 4, update: 1, delete: 1 } });
  const inData = (planned: Planned): PlannedChange => change(data, infrastructure, planned);
  const downstream = plan(
    { id: PLAN_JOBS.data, name: 'plan:data', project: INFRASTRUCTURE },
    'json',
    [
      inData({ address: 'azurerm_mssql_database.payments_eu', action: 'replace', attributes: ['!?server_id', 'sku_name'] }),
      inData({ address: 'azurerm_mssql_server.orders_eu', action: 'update', attributes: ['#administrator_login_password', 'public_network_access_enabled'] }),
      inData({ address: 'azurerm_storage_account.orders_eu', action: 'update', attributes: ['min_tls_version', 'network_rules.default_action'] }),
      inData({ address: 'azurerm_redis_cache.orders_eu', action: 'update', attributes: ['capacity'] }),
      inData({ address: 'azurerm_storage_container.orders_eu', action: 'create', attributes: ['name', 'container_access_type', '?id'] }),
    ],
    { downstream: true, outputs: ['connection_strings'], complete: true, unchanged: data.counts.resources - 5 },
  );
  // By dangers, then by what is deleted or replaced, as the program does.
  const lost = (one: PipelinePlan): number => one.counts.delete + one.counts.replace;
  const sorted = [prod, test, dev, downstream].sort((a, b) => b.dangers - a.dangers || lost(b) - lost(a));
  const nothing = plan({ id: PLAN_JOBS.dev + PLAN_PIPELINES.nothing, name: 'plan:dev', project: HOME }, 'json', [], { environment: 'dev', complete: true, unchanged });
  return {
    [PLAN_PIPELINES.changes]: {
      pipeline: PLAN_PIPELINES.changes,
      commit: PLAN_COMMITS.changes,
      plans: sorted,
      notes: ['`plan:dev` kept only the numbers of its plan: it made a Terraform report, and GitLab only hands the file out if the job lists it under `artifacts:paths` as well.'],
    },
    [PLAN_PIPELINES.nothing]: { pipeline: PLAN_PIPELINES.nothing, commit: PLAN_COMMITS.nothing, plans: [nothing], notes: [] },
    [PLAN_PIPELINES.expired]: { pipeline: PLAN_PIPELINES.expired, commit: PLAN_COMMITS.expired, plans: [], notes: ['The files that `plan:prod` kept have expired, and its log is no longer there. Run the job again to see what it plans.'] },
    [PLAN_PIPELINES.none]: { pipeline: PLAN_PIPELINES.none, commit: PLAN_COMMITS.none, plans: [], notes: [] },
  };
}

/** `gitlab/plan` for a pipeline, a merge request or a job. A sentence if there is no such thing. */
export function planOf(cwd: string, asked: Readonly<Record<string, unknown>>, state: TerraformState): PlanAnswer | string {
  const all = plans(cwd, state);
  if (typeof asked['job'] === 'number') {
    const job = asked['job'];
    if (job === PLAN_JOBS.apply) {
      return { pipeline: PLAN_PIPELINES.changes, commit: PLAN_COMMITS.changes, plans: [], notes: ['`apply:prod` has not run: it is manual.'] };
    }
    for (const answer of Object.values(all)) {
      const found = answer.plans.find((one) => one.job.id === job);
      if (found !== undefined) {
        // A job of another project belongs to the pipeline that was started there.
        return { pipeline: found.project === undefined ? (answer.pipeline ?? 0) : DOWNSTREAM_PIPELINE, ...(found.project === undefined && answer.commit !== undefined ? { commit: answer.commit } : {}), plans: [found], notes: answer.notes.filter((note) => note.includes(`\`${found.job.name}\``)) };
      }
    }
    return `There is no job ${job} in this project.`;
  }
  // The newest pipeline of a merge request is the one that counts.
  const ofMergeRequest: Readonly<Record<number, number>> = { [PLAN_MERGE_REQUEST]: PLAN_PIPELINES.changes, 228: PLAN_PIPELINES.none };
  if (typeof asked['mergeRequest'] === 'number') {
    const pipeline = ofMergeRequest[asked['mergeRequest']];
    return (pipeline === undefined ? undefined : all[pipeline]) ?? `There is no merge request ${asked['mergeRequest']} in this project.`;
  }
  const pipeline = typeof asked['pipeline'] === 'number' ? asked['pipeline'] : Number.NaN;
  return all[pipeline] ?? `There is no pipeline ${Number.isNaN(pipeline) ? '' : `${pipeline} `}in this project.`;
}
