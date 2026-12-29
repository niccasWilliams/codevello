// What a Terraform plan says, in words for somebody who never read one, and where its changes
// belong in the files of a repository. Nothing here draws: the page lays out what this says,
// and a test can hold every sentence.

import type { Certainty, PipelinePlan, PlanAnswer, PlannedAction, PlannedChange, TerraformModule } from './workbench';
import { plural } from './workbenchWords';

/** The actions that change something, the most dangerous first. */
export const CHANGING: readonly Exclude<PlannedAction, 'none'>[] = ['delete', 'replace', 'update', 'create', 'forget'];

/** For each action: its sign, the verb in a sentence, and what it means for the resource. */
export const ACTION_WORDS: Readonly<Record<PlannedAction, { readonly sign: string; readonly verb: string; readonly word: string; readonly means: string }>> = {
  create: { sign: '+', verb: 'create', word: 'Created', means: 'It does not exist yet and is made.' },
  update: { sign: '~', verb: 'change', word: 'Changed', means: 'It stays, and some of its settings change.' },
  replace: { sign: '\u00b1', verb: 'replace', word: 'Replaced', means: 'It is deleted and made again, because a setting cannot be changed on what exists.' },
  delete: { sign: '\u2212', verb: 'delete', word: 'Deleted', means: 'It is removed.' },
  forget: { sign: '\u25cb', verb: 'let go of', word: 'Let go', means: 'Terraform no longer looks after it. It stays as it is.' },
  none: { sign: '=', verb: 'leave', word: 'Unchanged', means: 'Nothing about it changes.' },
};

export const SOURCE_WORDS: Readonly<Record<PipelinePlan['source'], { readonly name: string; readonly means: string }>> = {
  json: { name: 'The whole plan', means: 'Read from the plan file the job kept.' },
  log: { name: 'Read from the job log', means: 'The job kept no plan file, so this is what its log says. A log can be cut short.' },
  counts: { name: 'Numbers only', means: 'The job kept a report with numbers and no plan file, so what changes is not known.' },
};

/** How many resources a plan changes. */
export function changed(plan: Pick<PipelinePlan, 'counts'>): number {
  return CHANGING.reduce((sum, action) => sum + plan.counts[action], 0);
}

function listed(parts: readonly string[]): string {
  return parts.length <= 1 ? (parts[0] ?? '') : `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1] ?? ''}`;
}

/**
 * One plain sentence with the numbers. A plan in which nothing was read never says that
 * nothing changes: only a whole plan can say that.
 */
export function planSentence(plan: PipelinePlan): string {
  const total = changed(plan);
  if (total === 0) {
    if (plan.source === 'counts') {
      return 'The report of this job counts no changes.';
    }
    return plan.complete ? 'Nothing changes.' : 'No change was read, but this is not the whole plan.';
  }
  // The order of a sentence: what is new, what changes, then what goes.
  const order: readonly Exclude<PlannedAction, 'none'>[] = ['create', 'update', 'replace', 'delete', 'forget'];
  const parts = order.filter((action) => plan.counts[action] > 0).map((action) => `${ACTION_WORDS[action].verb} ${plan.counts[action]}`);
  return `Would ${listed(parts)} ${total === 1 ? 'resource' : 'resources'}.`;
}

/** What goes with the sentence: what is lost, and what the numbers cannot say. */
export function planCaveats(plan: PipelinePlan): string[] {
  const caveats: string[] = [];
  if (plan.dangers > 0) {
    caveats.push(`${plan.dangers === 1 ? '1 of them holds' : `${plan.dangers} of them hold`} data that would be lost.`);
  }
  if (plan.source !== 'counts' && plan.counts.delete + plan.counts.replace > plan.dangers) {
    // No warning is not a promise: a kind the program does not know to hold data is not marked.
    caveats.push('Only kinds known to hold data are marked. Look at what else is deleted or replaced.');
  }
  if (plan.source === 'counts' && changed(plan) > 0) {
    caveats.push('What is replaced is counted as created and deleted. Which resources these are is not known.');
  } else if (!plan.complete) {
    caveats.push(plan.source === 'log' ? 'The log does not show everything, so there may be more.' : 'Not everything could be read, so there may be more.');
  }
  return caveats;
}

/** How bad a plan is at the worst, for the sign beside it. */
export function planTone(plan: PipelinePlan): 'err' | 'warn' | 'ok' | 'info' {
  if (plan.dangers > 0) {
    return 'err';
  }
  if (plan.counts.delete > 0 || plan.counts.replace > 0) {
    return 'warn';
  }
  return changed(plan) === 0 && plan.complete && plan.source !== 'counts' ? 'ok' : 'info';
}

/** What an answer without a plan means: nothing could be read, which is not "nothing changes". */
export function noPlanWords(answer: PlanAnswer): string {
  return answer.notes.length > 0 ? 'What this pipeline would change could not be read.' : 'No job of this pipeline planned anything with Terraform.';
}

/**
 * Which commit the plans are of, against the one checked out here. A plan of another commit
 * does not show what the files here would do: what was committed since is not in it.
 */
export function commitWords(commit: string | undefined, head: string | undefined): { readonly text: string; readonly other: boolean } | undefined {
  if (commit === undefined || commit === '') {
    return undefined;
  }
  const short = commit.slice(0, 8);
  if (head === undefined || head === '') {
    return { text: `Planned for commit \`${short}\`.`, other: false };
  }
  const same = commit.startsWith(head) || head.startsWith(commit);
  return same ? { text: `Planned for the commit checked out here, \`${short}\`.`, other: false } : { text: `Planned for commit \`${short}\`, not the one checked out here (\`${head.slice(0, 8)}\`). What changed between them is not in it.`, other: true };
}

/** The attributes that are the reason a resource is replaced. */
export function forcing(change: PlannedChange): string[] {
  return change.attributes.filter((attribute) => attribute.forcesReplacement).map((attribute) => attribute.name);
}

/** Why a change is what it is, in a few words: the attributes that force it, or Terraform's reason. */
export function whyWords(change: PlannedChange): string {
  const forced = forcing(change);
  if (change.action === 'replace' && forced.length > 0) {
    return `because ${listed(forced.map((name) => `\`${name}\``))} ${forced.length === 1 ? 'changes' : 'change'}, which cannot be done in place`;
  }
  return change.reason ?? '';
}

/** How many attributes of a change are named or counted. */
export function attributeCount(change: PlannedChange): number {
  return change.attributes.length + change.moreAttributes;
}

/** The changes of a plan by where they are: the group first, then the type. */
export function byGroup(changes: readonly PlannedChange[]): { readonly name: string; readonly kind: PlannedChange['group']['kind']; readonly changes: PlannedChange[] }[] {
  const groups = new Map<string, { name: string; kind: PlannedChange['group']['kind']; changes: PlannedChange[] }>();
  for (const change of changes) {
    const name = change.group.name === '' ? change.service : change.group.name;
    const key = `${change.group.kind}\u0000${name}`;
    const group = groups.get(key) ?? { name, kind: change.group.kind, changes: [] };
    group.changes.push(change);
    groups.set(key, group);
  }
  return [...groups.values()];
}

// ----- where the changes of a plan are in the files -----

/** The key of a resource among all modules of a repository. */
export function resourceKey(module: string, address: string): string {
  return `${module}\u0000${address}`;
}

/** A plan laid over the files of a repository. */
export interface Laid {
  /** The stack the plan fits, if one does. */
  readonly stack?: string;
  /** `read`: addresses of the plan are in its files. `guessed`: only the name of the job fits. */
  readonly certainty: Certainty;
  /** How many changes were found in the files. */
  readonly placed: number;
  /** By `resourceKey` of the module a resource is written in and its address there. */
  readonly byResource: ReadonlyMap<string, readonly PlannedChange[]>;
  /** Changes of resources the files here do not have: on another branch, or gone already. */
  readonly unplaced: readonly PlannedChange[];
}

const MODULE_STEP = /^module\.([A-Za-z0-9_-]+)(?:\[[^\]]*\])?\./;

/** The names of the modules an address is inside of, and what is left of it without an index. */
export function addressParts(address: string): { readonly modules: string[]; readonly local: string } {
  const modules: string[] = [];
  let rest = address;
  for (let step = MODULE_STEP.exec(rest); step !== null; step = MODULE_STEP.exec(rest)) {
    modules.push(step[1] ?? '');
    rest = rest.slice(step[0].length);
  }
  return { modules, local: rest.replace(/\[[^\]]*\]$/, '') };
}

function addressesOf(module: TerraformModule): Set<string> {
  const all = new Set<string>();
  for (const group of module.groups) {
    for (const type of group.types) {
      for (const resource of type.resources) {
        all.add(resource.address);
      }
    }
  }
  return all;
}

/**
 * Finds the stack a plan belongs to, by the addresses both name, and where each change is
 * written. A plan does not say which folder it was made in, so this is a comparison: the
 * stack with the most addresses in common, and by the name of the job where none has any.
 */
export function lay(plan: PipelinePlan, modules: readonly TerraformModule[]): Laid {
  const byId = new Map(modules.map((module) => [module.id, module]));
  const addresses = new Map<string, Set<string>>();
  const known = (module: TerraformModule): Set<string> => {
    const kept = addresses.get(module.id) ?? addressesOf(module);
    addresses.set(module.id, kept);
    return kept;
  };
  /** The module a change is written in, walking the calls from `stack`, and its address there. */
  const home = (stack: TerraformModule, change: PlannedChange): string | undefined => {
    const { modules: path, local } = addressParts(change.address);
    let at: TerraformModule | undefined = stack;
    for (const name of path) {
      const call: TerraformModule['calls'][number] | undefined = at?.calls.find((candidate) => candidate.name === name);
      at = call?.module === undefined ? undefined : byId.get(call.module);
    }
    return at !== undefined && known(at).has(local) ? resourceKey(at.id, local) : undefined;
  };
  let best: { stack: TerraformModule; hits: number } | undefined;
  for (const stack of modules.filter((module) => module.role === 'stack')) {
    const hits = plan.changes.filter((change) => home(stack, change) !== undefined).length;
    if (hits > 0 && (best === undefined || hits > best.hits)) {
      best = { stack, hits };
    }
  }
  if (best === undefined) {
    // No address in common: with numbers only, or a plan of resources that are all new.
    const said = `${plan.job.name} ${plan.environment?.name ?? ''}`.toLowerCase();
    const named = modules.filter((module) => module.role === 'stack' && module.name.length > 2 && new RegExp(`(^|[^a-z0-9])${module.name.toLowerCase().replace(/[^a-z0-9]/g, '.')}($|[^a-z0-9])`).test(said));
    const only = modules.filter((module) => module.role === 'stack');
    const guess = named.length === 1 ? named[0] : only.length === 1 ? only[0] : undefined;
    return { ...(guess === undefined ? {} : { stack: guess.id }), certainty: 'guessed', placed: 0, byResource: new Map(), unplaced: plan.changes };
  }
  const byResource = new Map<string, PlannedChange[]>();
  const unplaced: PlannedChange[] = [];
  for (const change of plan.changes) {
    const key = home(best.stack, change);
    if (key === undefined) {
      unplaced.push(change);
    } else {
      byResource.set(key, [...(byResource.get(key) ?? []), change]);
    }
  }
  return { stack: best.stack.id, certainty: 'read', placed: best.hits, byResource, unplaced };
}

/** The worst of several changes of one resource or type, for the one sign there is room for. */
export function worst(changes: readonly PlannedChange[]): PlannedAction {
  return [...CHANGING, 'none' as const].find((action) => changes.some((change) => change.action === action)) ?? 'none';
}

/** `+3 ~2 −1`: the numbers of a plan as short as a badge on a box allows. */
export function countsShort(counts: Readonly<Record<PlannedAction, number>>): string {
  const order: readonly Exclude<PlannedAction, 'none'>[] = ['create', 'update', 'replace', 'delete', 'forget'];
  return order.filter((action) => counts[action] > 0).map((action) => `${ACTION_WORDS[action].sign}${counts[action]}`).join(' ');
}

/** The numbers of some changes, as the badge above says them. */
export function tally(changes: readonly PlannedChange[]): Record<PlannedAction, number> {
  const counts: Record<PlannedAction, number> = { create: 0, update: 0, replace: 0, delete: 0, forget: 0, none: 0 };
  for (const change of changes) {
    counts[change.action] += 1;
  }
  return counts;
}

/** What a tally says to a screen reader: `3 created, 1 deleted`. */
export function tallyWords(counts: Readonly<Record<PlannedAction, number>>): string {
  const order: readonly Exclude<PlannedAction, 'none'>[] = ['create', 'update', 'replace', 'delete', 'forget'];
  return listed(order.filter((action) => counts[action] > 0).map((action) => `${counts[action]} ${ACTION_WORDS[action].word.toLowerCase()}`));
}

/** How much of a plan was found in the files, for the line that says how far the picture can be trusted. */
export function laidWords(laid: Laid, plan: PipelinePlan): string {
  const total = plan.changes.length;
  if (plan.source === 'counts') {
    return 'Only numbers are known of this plan, so its changes cannot be shown where they are.';
  }
  if (laid.stack === undefined) {
    return 'None of its resources is in the files here, so it cannot be shown where they are.';
  }
  if (laid.placed === 0) {
    return 'By the name of its job. None of its resources is in the files here.';
  }
  return laid.placed === total ? `All ${plural(total, 'change')} found in the files.` : `${laid.placed} of ${plural(total, 'change')} found in the files. The others are not written here: on another branch, or gone already.`;
}
