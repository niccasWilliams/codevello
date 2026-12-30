// A repository as works with a warehouse: building blocks from other repositories come in at
// the top, the pipeline runs through the middle, images stand in the warehouse of their
// registry below, and at the right is what leaves and where it runs.
//
// This is what the picture is made of and what it says, taken from the map as the program
// told it. Nothing is concluded here: which job builds what is in the links of the jobs.

import type { Certainty, JobLink, MapEdge, MapNode, Place, RepoMap, WorksJob } from './workbench';

export type PartKind = 'component' | 'files' | 'package' | 'module' | 'web' | 'job' | 'image' | 'registry' | 'environment' | 'stack' | 'product' | 'started';

/** One thing of the picture: something of the map, a job or an environment. */
export interface Part {
  /** The id of its node, or `job:<name>` or `environment:<name>`. */
  readonly id: string;
  readonly kind: PartKind;
  readonly title: string;
  /** A shorter name for where there is little room, if it still tells it apart from the others. */
  readonly brief?: string;
  readonly sub: string;
  /** For a building block: the version that is taken, as written. It is what its box says first. */
  readonly version?: string;
  /** For a building block: the repository it comes from. */
  readonly foot?: string;
  readonly node?: MapNode;
  readonly job?: WorksJob;
  readonly blocked?: boolean;
  readonly guessed?: boolean;
  /** The version follows a branch or the newest release by itself. */
  readonly moving?: boolean;
  readonly outdated?: boolean;
  readonly newest?: string;
  readonly missing?: boolean;
  /** An image a job of this repository builds or pushes. */
  readonly built?: boolean;
  /** How many others on the map take it. */
  readonly users?: number;
  readonly problems: number;
}

/** A registry with the images that stand in it. */
export interface Store {
  readonly id: string;
  readonly label: string;
  readonly node?: MapNode;
  /** Jobs here cannot reach what is in it. */
  readonly outside: boolean;
  readonly used: readonly Part[];
  readonly built: readonly Part[];
  /** Packages come from here, and no image. */
  readonly index: boolean;
}

/** A way from one part to another. It is drawn from `from` to `to`. */
export interface Way {
  readonly from: string;
  readonly to: string;
  readonly how: JobLink['how'] | 'calls';
  readonly certainty: Certainty;
  readonly blocked: boolean;
  readonly label?: string;
  readonly place?: Place;
}

export interface WorksModel {
  readonly home: MapNode | undefined;
  readonly blocks: readonly Part[];
  readonly stages: readonly { readonly name: string; readonly jobs: readonly Part[] }[];
  readonly stores: readonly Store[];
  /** Made here for others to take. */
  readonly products: readonly Part[];
  readonly runs: readonly Part[];
  /** Terraform modules of this repository. */
  readonly modules: readonly Part[];
  readonly ways: readonly Way[];
  readonly parts: ReadonlyMap<string, Part>;
  readonly hasPipeline: boolean;
  readonly incomplete: boolean;
  readonly cut: boolean;
}

/**
 * Everything a part says, in one line: for a screen reader, and for a pointer that rests on
 * it. `badge` is what a plan laid over the map would do to it, `deep` that one can look inside.
 */
export function partSaid(part: Part, more: { readonly badge?: string; readonly deep?: boolean } = {}): string {
  const note = part.missing === true ? 'this version does not exist' : part.outdated === true ? `outdated${part.newest === undefined ? '' : `, the newest is ${part.newest}`}` : part.moving === true ? 'its version moves by itself' : '';
  return [part.title, part.sub, part.foot ?? '', part.blocked === true ? 'blocked' : '', note, part.guessed === true ? 'a guess' : '', part.problems > 0 ? `${part.problems} findings` : '', more.badge ?? '', more.deep === true ? 'press Enter to look inside' : ''].filter((word) => word !== '').join(', ');
}

export const jobId = (name: string): string => `job:${name}`;
export const environmentId = (name: string): string => `environment:${name}`;

/** The name of an image without the registry in front, which its warehouse says already. */
export function imageName(node: MapNode): string {
  const host = node.detail;
  return host !== undefined && node.label.startsWith(`${host}/`) ? node.label.slice(host.length + 1) : node.label;
}

/** A list of words as a sentence has it: `a, b and c`. */
export function listed(words: readonly string[], most = 4): string {
  const shown = words.length > most ? [...words.slice(0, most - 1), `${words.length - most + 1} more`] : [...words];
  return shown.length <= 1 ? (shown[0] ?? '') : `${shown.slice(0, -1).join(', ')} and ${shown[shown.length - 1] ?? ''}`;
}

function sortedByLabel<T extends { readonly title: string }>(parts: T[]): T[] {
  return parts.sort((a, b) => a.title.localeCompare(b.title));
}

/** What a job says below its name: that it cannot start, or what it is for. */
function jobSub(job: WorksJob, images: ReadonlyMap<string, MapNode>): string {
  if (job.links.some((link) => link.blocked === true)) {
    return 'cannot start';
  }
  const does = job.does[0];
  const image = job.links.find((link) => link.how === 'image');
  const node = image === undefined ? undefined : images.get(image.to);
  const where = node === undefined ? '' : `runs in ${imageName(node).split('/').pop() ?? ''}${image?.label === undefined ? '' : `:${image.label}`}`;
  // A plan says what it is for: that it names an environment is no delivery.
  const what = job.plans !== undefined ? `plans for ${job.plans}` : (does ?? (where === '' ? (job.environment === undefined ? 'a job' : `delivers to ${job.environment}`) : where));
  return job.manual ? `${what}, by a click` : what;
}

/** Puts together what the picture of one repository shows. `home` is the id of that repository. */
export function worksModel(map: RepoMap, home: string | undefined): WorksModel {
  const byId = new Map(map.nodes.map((node) => [node.id, node]));
  const homeNode = home === undefined ? undefined : byId.get(home);
  const out = new Map<string, MapEdge[]>();
  const into = new Map<string, MapEdge[]>();
  for (const edge of map.edges) {
    out.set(edge.from, [...(out.get(edge.from) ?? []), edge]);
    into.set(edge.to, [...(into.get(edge.to) ?? []), edge]);
  }
  const fromHome = home === undefined ? [] : (out.get(home) ?? []);
  const isOwnUnit = (node: MapNode): boolean => (node.kind === 'stack' || node.kind === 'module') && homeNode !== undefined && (node.detail === homeNode.label || (into.get(node.id) ?? []).some((edge) => edge.from === home && (edge.kind === 'stack' || edge.kind === 'publishes')));
  const owner = (id: string): MapNode | undefined => {
    const publisher = (into.get(id) ?? []).find((edge) => edge.kind === 'publishes' && edge.from !== home);
    return publisher === undefined ? undefined : byId.get(publisher.from);
  };
  const problems = (node: MapNode | undefined): number => node?.findings.length ?? 0;
  const parts = new Map<string, Part>();
  const add = (part: Part): Part => {
    const known = parts.get(part.id);
    if (known !== undefined) {
      return known;
    }
    parts.set(part.id, part);
    return part;
  };
  const ways: Way[] = [];
  const way = (from: string, to: string, link: Pick<Way, 'how' | 'certainty'> & Partial<Way>): void => {
    if (!ways.some((known) => known.from === from && known.to === to && known.how === link.how)) {
      ways.push({ from, to, how: link.how, certainty: link.certainty, blocked: link.blocked === true, ...(link.label === undefined ? {} : { label: link.label }), ...(link.place === undefined ? {} : { place: link.place }) });
    }
  };

  // ----- building blocks: what the files of this repository take from others -----
  const blocks: Part[] = [];
  const versioned = (edge: MapEdge): Partial<Part> => ({
    ...(edge.pin === 'moving' || edge.state === 'moving' ? { moving: true } : {}),
    ...(edge.state === 'outdated' ? { outdated: true } : {}),
    ...(edge.state === 'missing' ? { missing: true } : {}),
    ...(edge.newest === undefined ? {} : { newest: edge.newest }),
  });
  for (const edge of fromHome) {
    const node = byId.get(edge.to);
    if (node === undefined) {
      continue;
    }
    const from = owner(node.id);
    const version = (edge.label ?? '').replace(/^[@:]/, '');
    if (edge.kind === 'component' && node.kind === 'component') {
      // The repository it comes from stands above it, so its own name is enough.
      const cut = node.label.lastIndexOf('/');
      blocks.push(add({ id: node.id, kind: 'component', title: node.label.slice(cut + 1), sub: version === '' ? 'component' : `component, ${version}`, ...(version === '' ? {} : { version }), foot: from?.label ?? node.label.slice(0, Math.max(0, cut)), node, problems: problems(node), ...versioned(edge) }));
    } else if (edge.kind === 'includes' && node.kind === 'repository') {
      blocks.push(add({ id: node.id, kind: 'files', title: node.label.split('/').pop() ?? node.label, sub: version === '' ? 'pipeline files' : `pipeline files, ${version}`, ...(version === '' ? {} : { version }), foot: node.label, node, problems: problems(node), ...versioned(edge) }));
    } else if (edge.kind === 'package' && (node.kind === 'package' || node.kind === 'repository')) {
      blocks.push(add({ id: node.id, kind: 'package', title: node.label, sub: version === '' ? 'package' : `package, ${version}`, foot: from?.label ?? (node.kind === 'package' ? (node.detail ?? '') : ''), node, problems: problems(node), ...(edge.certainty === 'guessed' ? { guessed: true } : {}), ...versioned(edge) }));
    } else if (edge.kind === 'reaches' && node.kind === 'internet') {
      const id = `${node.id}#${edge.label ?? ''}`;
      blocks.push(add({ id, kind: 'web', title: edge.label ?? node.label, sub: 'a file from the web', foot: 'fetched by the server, not by a job', node, problems: 0 }));
    }
  }
  // Modules that stacks here call and another repository made.
  for (const node of map.nodes.filter(isOwnUnit)) {
    for (const edge of out.get(node.id) ?? []) {
      const called = byId.get(edge.to);
      if (edge.kind !== 'module' || called === undefined) {
        continue;
      }
      if (!isOwnUnit(called)) {
        if (!parts.has(called.id)) {
          blocks.push(add({ id: called.id, kind: 'module', title: called.label, sub: edge.label === undefined ? 'Terraform module' : `module, ${edge.label.replace(/^\?ref=/, '')}`, ...(edge.label === undefined ? {} : { version: edge.label.replace(/^\?ref=/, '') }), foot: owner(called.id)?.label ?? '', node: called, problems: problems(called), ...versioned(edge) }));
        }
        way(called.id, node.id, { how: 'calls', certainty: edge.certainty, ...(edge.label === undefined ? {} : { label: edge.label }), ...(edge.places[0] === undefined ? {} : { place: edge.places[0] }) });
      }
    }
  }
  const order: readonly PartKind[] = ['component', 'files', 'module', 'package', 'web'];
  blocks.sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind) || (a.foot ?? '').localeCompare(b.foot ?? '') || a.title.localeCompare(b.title));

  // ----- the jobs, and everything they lead to -----
  const works = map.works;
  const images = new Map(map.nodes.filter((node) => node.kind === 'image').map((node) => [node.id, node]));
  const stages = (works?.stages ?? []).map((stage) => ({ name: stage.name, jobs: stage.jobs.map((job) => add({ id: jobId(job.name), kind: 'job', title: job.name, sub: jobSub(job, images), job, problems: 0, ...(job.links.some((link) => link.blocked === true) ? { blocked: true } : {}), ...(job.certainty === 'guessed' && job.does.length > 0 ? { guessed: true } : {}) })) }));
  const environments = new Map<string, string[]>();
  const linkedImages = new Map<string, { built: boolean; blocked: boolean; tags: Set<string> }>();
  const noteImage = (id: string, built: boolean, blocked: boolean, tag?: string): void => {
    const known = linkedImages.get(id) ?? { built: false, blocked: false, tags: new Set<string>() };
    known.built ||= built;
    known.blocked ||= blocked;
    // The same tag is written `:22` on a line of the map and `22` at a job.
    const plain = (tag ?? '').replace(/^[:@]/, '');
    if (plain !== '') {
      known.tags.add(plain);
    }
    linkedImages.set(id, known);
  };
  for (const edge of fromHome) {
    if (edge.kind === 'image' && images.has(edge.to)) {
      noteImage(edge.to, false, edge.blocked === true, edge.label);
    } else if (edge.kind === 'publishes' && images.has(edge.to)) {
      noteImage(edge.to, true, false, edge.label);
    }
  }
  for (const job of (works?.stages ?? []).flatMap((stage) => stage.jobs)) {
    const id = jobId(job.name);
    if (job.environment !== undefined) {
      environments.set(job.environment, [...(environments.get(job.environment) ?? []), job.name]);
      way(id, environmentId(job.environment), { how: 'deploys', certainty: 'read' });
    }
    for (const link of job.links) {
      if (link.how === 'plans') {
        // Nothing is brought there. The way is kept for what is said and lit, and never drawn.
        way(id, link.to, { how: 'plans', certainty: link.certainty });
        continue;
      }
      if (link.how === 'deploys' && job.environment !== undefined) {
        // The job names an environment, and a stack is for one of that name: the environment
        // stands between them, so the job has one way out and not two.
        way(environmentId(job.environment), link.to, { how: 'deploys', certainty: link.certainty });
        continue;
      }
      const built = link.how === 'builds' || link.how === 'pushes';
      if (images.has(link.to)) {
        noteImage(link.to, built, link.blocked === true, link.label);
      }
      const inward = link.how === 'from' || link.how === 'image' || link.how === 'service' || link.how === 'base' || link.how === 'installs';
      way(inward ? link.to : id, inward ? id : link.to, { how: link.how, certainty: link.certainty, blocked: link.blocked === true, ...(link.label === undefined ? {} : { label: link.label }), ...(link.place === undefined ? {} : { place: link.place }) });
    }
  }

  // ----- the warehouses: one for every registry, and a lot outside for what is out of reach -----
  const lots = new Map<string, { label: string; node?: MapNode; outside: boolean; used: Part[]; built: Part[]; index: boolean }>();
  const lot = (registry: MapNode | undefined, outside: boolean): { used: Part[]; built: Part[] } => {
    const id = `${outside ? 'outside' : 'store'}:${registry?.id ?? 'unknown'}`;
    const known = lots.get(id) ?? { label: registry?.label ?? 'A variable names the registry', ...(registry === undefined ? {} : { node: registry }), outside, used: [], built: [], index: false };
    lots.set(id, known);
    return known;
  };
  // An image is known by the end of its name, as `node` of `docker/node`, where no other ends the same.
  const ending = (node: MapNode): string => imageName(node).split('/').pop() ?? '';
  const endings = [...linkedImages.keys()].map((id) => images.get(id)).filter((node): node is MapNode => node !== undefined).map(ending);
  for (const [id, seen] of linkedImages) {
    const node = images.get(id);
    if (node === undefined) {
      continue;
    }
    const brief = ending(node);
    const reaches = (out.get(id) ?? []).find((edge) => edge.kind === 'reaches');
    const registry = reaches === undefined ? undefined : byId.get(reaches.to);
    const tags = [...seen.tags];
    const part = add({ id, kind: 'image', title: imageName(node), ...(brief !== '' && brief !== imageName(node) && endings.filter((other) => other === brief).length === 1 ? { brief } : {}), sub: tags.length === 0 ? (seen.built ? 'built here' : 'no tag: the newest') : listed(tags, 2), node, problems: problems(node), ...(seen.blocked ? { blocked: true } : {}), ...(seen.built ? { built: true } : {}) });
    const place = lot(registry, seen.blocked);
    (seen.built ? place.built : place.used).push(part);
  }
  // Where packages come from: a registry without an image of its own.
  for (const edge of fromHome) {
    const node = byId.get(edge.to);
    if (edge.kind === 'reaches' && node?.kind === 'registry') {
      const id = `${edge.blocked === true ? 'outside' : 'store'}:${node.id}`;
      if (!lots.has(id)) {
        lots.set(id, { label: node.label, node, outside: edge.blocked === true, used: [], built: [], index: true });
      }
    }
  }
  const stores: Store[] = [...lots.entries()]
    .map(([id, entry]) => ({ id, label: entry.label, ...(entry.node === undefined ? {} : { node: entry.node }), outside: entry.outside, used: sortedByLabel(entry.used), built: sortedByLabel(entry.built), index: entry.index && entry.used.length + entry.built.length === 0 }))
    .sort((a, b) => Number(b.outside) - Number(a.outside) || Number(a.index) - Number(b.index) || a.label.localeCompare(b.label));
  for (const store of stores) {
    if (store.node !== undefined) {
      const count = store.used.length + store.built.length;
      add({ id: store.node.id, kind: 'registry', title: store.label, sub: store.outside ? 'out of reach for jobs' : store.index ? 'packages come from here' : `${count} ${count === 1 ? 'image' : 'images'}`, node: store.node, problems: problems(store.node), ...(store.outside ? { blocked: true } : {}) });
    }
  }

  // ----- what leaves, and where it runs -----
  const usersOf = (id: string): number => new Set((into.get(id) ?? []).filter((edge) => edge.from !== home && edge.kind !== 'publishes' && edge.kind !== 'reaches').map((edge) => edge.from)).size;
  const products: Part[] = [];
  for (const edge of fromHome) {
    const node = byId.get(edge.to);
    if (edge.kind === 'publishes' && node !== undefined && (node.kind === 'component' || node.kind === 'package') && !parts.has(node.id)) {
      const users = usersOf(node.id);
      products.push(add({ id: node.id, kind: 'product', title: node.label, sub: `${node.kind}, ${users === 0 ? 'nobody here uses it' : `used by ${users}`}`, node, users, problems: problems(node), ...(edge.certainty === 'guessed' ? { guessed: true } : {}) }));
    }
  }
  sortedByLabel(products);
  const runs: Part[] = [];
  for (const [name, jobs] of environments) {
    runs.push(add({ id: environmentId(name), kind: 'environment', title: name, sub: jobs.length === 1 ? `from ${jobs[0] ?? ''}` : `from ${jobs.length} jobs`, problems: 0 }));
  }
  const modules: Part[] = [];
  for (const node of map.nodes.filter(isOwnUnit)) {
    const environmentsOf = node.environments ?? [];
    const facts = [environmentsOf.join(', '), node.resources === undefined ? '' : `${node.resources} ${node.resources === 1 ? 'resource' : 'resources'}`].filter((fact) => fact !== '').join(' \u00b7 ');
    if (node.kind === 'stack') {
      runs.push(add({ id: node.id, kind: 'stack', title: node.label, sub: facts === '' ? 'Terraform stack' : facts, node, problems: problems(node), ...(node.certainty === 'guessed' ? { guessed: true } : {}) }));
    } else {
      const users = usersOf(node.id);
      modules.push(add({ id: node.id, kind: 'module', title: node.label, sub: users === 0 ? 'Terraform module' : `module, called by ${users}`, node, users, problems: problems(node), ...(node.certainty === 'guessed' ? { guessed: true } : {}) }));
    }
  }
  for (const node of map.nodes.filter(isOwnUnit)) {
    for (const edge of out.get(node.id) ?? []) {
      if (edge.kind === 'module' && parts.get(edge.to)?.kind === 'module' && modules.some((part) => part.id === edge.to)) {
        way(edge.to, node.id, { how: 'calls', certainty: edge.certainty });
      }
    }
  }
  for (const one of ways.filter((known) => known.how === 'starts')) {
    const node = byId.get(one.to);
    if (node !== undefined && !parts.has(node.id)) {
      runs.push(add({ id: node.id, kind: 'started', title: node.label, sub: 'a pipeline starts there', node, problems: problems(node) }));
    }
  }
  // A way to something that is not part of the picture cannot be drawn.
  const drawn = ways.filter((one) => parts.has(one.from) && parts.has(one.to));
  return { home: homeNode, blocks, stages, stores, products, runs, modules, ways: drawn, parts, hasPipeline: works?.entry !== undefined, incomplete: works?.incomplete === true, cut: works?.cut === true };
}

/**
 * What belongs to the way of one part: itself, what it takes and what takes it. Of an image
 * that is built here, how it is made: the jobs that build it, what they start from and the
 * component that brings them.
 */
export function worksPath(model: WorksModel, id: string): Set<string> {
  const path = new Set<string>([id]);
  const part = model.parts.get(id);
  if (part === undefined) {
    return path;
  }
  const near = (of: string): string[] => model.ways.filter((way) => way.from === of || way.to === of).map((way) => (way.from === of ? way.to : way.from));
  if (part.kind === 'registry') {
    const store = model.stores.find((one) => one.node?.id === id);
    for (const image of [...(store?.used ?? []), ...(store?.built ?? [])]) {
      path.add(image.id);
      near(image.id).forEach((other) => path.add(other));
    }
    return path;
  }
  near(id).forEach((other) => path.add(other));
  if (part.kind === 'image' && part.built === true) {
    const makers = model.ways.filter((way) => way.to === id && (way.how === 'builds' || way.how === 'pushes')).map((way) => way.from);
    for (const job of makers) {
      model.ways.filter((way) => way.to === job && (way.how === 'base' || way.how === 'from')).forEach((way) => path.add(way.from));
    }
  }
  if (part.kind === 'stack') {
    // The jobs that deliver to an environment the stack is for.
    for (const environment of [...path].filter((other) => model.parts.get(other)?.kind === 'environment')) {
      model.ways.filter((way) => way.to === environment && way.how === 'deploys').forEach((way) => path.add(way.from));
    }
  }
  return path;
}

/** A question the picture can answer, and the part that answers it. */
export interface Ask {
  readonly id: string;
  readonly text: string;
}

/** The questions the data can answer: none is offered for something the map does not have. */
export function worksAsks(model: WorksModel): Ask[] {
  const asks: Ask[] = [];
  const built = model.stores.flatMap((store) => store.built).find((image) => model.ways.some((way) => way.to === image.id && way.how === 'builds'));
  if (built !== undefined) {
    asks.push({ id: built.id, text: model.stores.flatMap((store) => store.built).length === 1 ? 'How is our image made?' : `How is ${built.title.split('/').pop() ?? built.title} made?` });
  }
  const component = model.blocks.find((block) => block.kind === 'component' && model.ways.some((way) => way.from === block.id && way.how === 'from'));
  if (component !== undefined) {
    asks.push({ id: component.id, text: `What does the component ${component.title} do?` });
  }
  const blocked = [...model.parts.values()].find((part) => part.kind === 'image' && part.blocked === true);
  if (blocked !== undefined) {
    asks.push({ id: blocked.id, text: 'What is blocked?' });
  }
  const behind = model.blocks.find((block) => block.outdated === true);
  if (behind !== undefined) {
    asks.push({ id: behind.id, text: 'What is outdated?' });
  }
  const run = model.runs.find((part) => part.kind === 'environment');
  if (run !== undefined && asks.length < 4) {
    asks.push({ id: run.id, text: 'Where does it run?' });
  }
  return asks;
}

const jobName = (id: string): string => id.slice('job:'.length);
const jobs = (ids: readonly string[]): string => (ids.length === 1 ? `The job ${jobName(ids[0] ?? '')}` : `The jobs ${listed(ids.map(jobName))}`);
const guess = (ways: readonly Way[]): string => (ways.some((way) => way.certainty === 'guessed') ? ' That is concluded from the commands, not written in so many words.' : '');

/** What one part is and does, in a sentence or two. The first answer is its name. */
export function worksWords(model: WorksModel, id: string): { title: string; text: string } | undefined {
  const part = model.parts.get(id);
  if (part === undefined) {
    return undefined;
  }
  const to = model.ways.filter((way) => way.to === id);
  const from = model.ways.filter((way) => way.from === id);
  const by = (ways: readonly Way[], ...how: Way['how'][]): Way[] => ways.filter((way) => how.includes(way.how));
  const name = (other: string): string => model.parts.get(other)?.title ?? other;
  switch (part.kind) {
    case 'component':
    case 'files': {
      const fed = by(from, 'from').map((way) => way.to);
      const what = part.kind === 'component' ? `The component ${part.title}` : `Pipeline files of ${part.foot ?? part.title}`;
      const does = fed.length === 0 ? `${what} is included here. Which jobs it brings could not be read: its repository is not on this machine in that version.` : `${what} is plugged into the pipeline: ${fed.length === 1 ? `the job ${jobName(fed[0] ?? '')} is` : `the jobs ${listed(fed.map(jobName))} are`} written there, not here.`;
      const version = part.missing === true ? ' The version named here does not exist there.' : part.outdated === true ? ` ${part.newest === undefined ? 'A newer version is there.' : `${part.newest} is the newest.`}` : part.moving === true ? ' Its version moves by itself: a new one is taken without a change here.' : '';
      return { title: `${part.title}${part.sub.includes(', ') ? `, ${part.sub.split(', ').slice(1).join(', ')}` : ''}`, text: `${does}${version}` };
    }
    case 'package': {
      const fetched = by(from, 'installs').map((way) => way.to);
      const where = fetched.length === 0 ? 'No job was seen to install it.' : `${jobs(fetched)} ${fetched.length === 1 ? 'installs' : 'install'} packages of its kind, so it is fetched there: a guess.`;
      return { title: part.title, text: `A package the code of this repository uses${part.foot === undefined || part.foot === '' ? '' : `, made in ${part.foot}`}. ${where} Unlike a component it is part of the code, not of the pipeline.` };
    }
    case 'module': {
      const callers = [...by(from, 'calls').map((way) => way.to)];
      return { title: part.title, text: callers.length === 0 ? 'A building block of Terraform in this repository. Nothing here calls it.' : `A building block of Terraform. ${callers.length === 1 ? `The stack ${name(callers[0] ?? '')} calls it` : `${callers.length} stacks call it`}, and every call builds its resources once more.` };
    }
    case 'web':
      return { title: part.title, text: 'The pipeline includes a file from this address. The server fetches it, so the rules for jobs say nothing about it.' };
    case 'job': {
      const job = part.job;
      const origin = by(to, 'from').map((way) => name(way.from));
      const image = by(to, 'image')[0];
      const base = by(to, 'base')[0];
      const built = by(from, 'builds', 'pushes');
      const builds = [...new Set(built.map((way) => name(way.to)))];
      const sentences = [
        origin.length > 0 ? `Comes from ${listed(origin)}, not from a file here.` : '',
        image?.blocked === true ? `It wants the image ${name(image.from)}, which jobs here cannot reach, so it cannot start.` : image === undefined ? '' : `Runs in the image ${name(image.from)}${image.label === undefined ? '' : `:${image.label}`}.`,
        builds.length > 0 ? `${by(built, 'builds').length > 0 ? 'Builds' : 'Pushes'} the image ${listed(builds)}${base === undefined ? '' : `, starting from ${name(base.from)}`}${by(built, 'builds').length > 0 && by(built, 'pushes').length > 0 ? ', and pushes it to the registry' : ''}.` : '',
        job?.environment === undefined ? '' : `Delivers to ${job.environment}${job.manual ? ', once somebody starts it' : ''}.`,
        job?.plans === undefined ? '' : `Shows what would change in ${job.plans}${by(from, 'plans').length === 0 ? '' : `, in ${listed(by(from, 'plans').map((way) => name(way.to)))}`}, and changes nothing there: it delivers nothing.`,
        by(from, 'starts').length > 0 ? `Starts a pipeline in ${listed(by(from, 'starts').map((way) => name(way.to)))}.` : '',
        (job?.artifacts.length ?? 0) > 0 ? `Hands on ${listed([...(job?.artifacts ?? [])], 3)}.` : '',
      ].filter((sentence) => sentence !== '');
      const does = job === undefined || job.does.length === 0 ? '' : `${part.title} ${listed([...job.does])}${job.certainty === 'guessed' ? ', by its name' : ''}. `;
      return { title: `Job ${part.title}`, text: `${does}${sentences.join(' ')}${guess([...built, ...(base === undefined ? [] : [base])])}`.trim() || 'A job of the pipeline. It takes nothing that is on this map.' };
    }
    case 'image': {
      const runIn = by(from, 'image', 'service').map((way) => way.to);
      const bases = by(from, 'base').map((way) => way.to);
      const makers = by(to, 'builds').map((way) => way.from);
      const pushers = by(to, 'pushes').map((way) => way.from);
      const store = model.stores.find((one) => [...one.used, ...one.built].some((image) => image.id === id));
      const title = `${part.title}${part.sub === '' || part.sub.startsWith('built') || part.sub.startsWith('no tag') ? '' : `, ${part.sub}`}`;
      if (part.blocked === true) {
        return { title, text: `${runIn.length === 0 ? 'A file here names this image' : `${jobs(runIn)} ${runIn.length === 1 ? 'wants' : 'want'} this image`} from ${store?.label ?? 'a registry'}. Jobs here cannot reach it, so ${runIn.length <= 1 ? 'the job' : 'they'} cannot start.` };
      }
      if (part.built === true) {
        const base = model.ways.filter((way) => makers.includes(way.to) && way.how === 'base').map((way) => name(way.from));
        const same = makers.length > 0 && makers.length === pushers.length && makers.every((job) => pushers.includes(job));
        const into = `${makers.length === 1 ? 'puts' : 'put'} it into ${store?.label ?? 'the registry'}`;
        const made = makers.length === 0 ? '' : `${jobs(makers)} ${makers.length === 1 ? 'builds' : 'build'} this image${base.length === 0 ? '' : ` on ${listed([...new Set(base)])}`}${same ? ` and ${into}` : ''}.`;
        const pushed = pushers.length === 0 || same ? '' : ` ${jobs(pushers)} ${pushers.length === 1 ? 'puts' : 'put'} it into ${store?.label ?? 'the registry'}.`;
        const used = runIn.length === 0 ? '' : ` ${jobs(runIn)} ${runIn.length === 1 ? 'runs' : 'run'} in it.`;
        return { title, text: `${made}${pushed}${used}${guess([...by(to, 'builds', 'pushes'), ...model.ways.filter((way) => makers.includes(way.to) && way.how === 'base')])}`.trim() || 'This repository builds the image. Which job does it could not be read.' };
      }
      const used = [runIn.length === 0 ? '' : `${jobs(runIn)} ${runIn.length === 1 ? 'runs' : 'run'} in it`, bases.length === 0 ? '' : `${runIn.length === 0 ? jobs(bases) : jobs(bases).replace(/^The/, 'the')} ${bases.length === 1 ? 'builds' : 'build'} on it`].filter((text) => text !== '');
      return { title, text: `A finished image from ${store?.label ?? 'a registry'}, not built here. ${used.length === 0 ? 'A file here names it, and no job was seen to use it.' : `${used.join(', and ')}.`}` };
    }
    case 'registry': {
      const store = model.stores.find((one) => one.node?.id === id);
      const [used, built] = [store?.used.length ?? 0, store?.built.length ?? 0];
      if (store?.outside === true) {
        return { title: part.title, text: `Jobs here cannot reach this registry. ${used + built === 0 ? 'Packages are asked for there.' : `${used + built === 1 ? 'One image is' : `${used + built} images are`} asked for there, and the jobs that want ${used + built === 1 ? 'it' : 'them'} cannot start.`}` };
      }
      return { title: part.title, text: store?.index === true ? 'Packages are fetched from this address. No image of this repository stands there.' : `A registry: the place where images are kept. ${used === 0 ? '' : `${used === 1 ? 'One image is' : `${used} images are`} taken from here. `}${built === 0 ? '' : `${built === 1 ? 'One is' : `${built} are`} built by this repository and put here.`}`.trim() };
    }
    case 'environment': {
      const deploying = by(to, 'deploys').map((way) => way.from);
      const manual = deploying.some((job) => model.parts.get(job)?.job?.manual === true);
      const stacks = by(from, 'deploys').map((way) => name(way.to));
      return { title: `Environment ${part.title}`, text: `${jobs(deploying)} ${deploying.length === 1 ? 'delivers' : 'deliver'} to it${manual ? ', once somebody starts it' : ''}.${stacks.length === 0 ? '' : ` The stack ${listed(stacks)} is for an environment of this name, so that is probably what changes: a guess.`} Which version runs there is not in the files: the server knows.` };
    }
    case 'stack': {
      const environments = by(to, 'deploys').map((way) => name(way.from));
      const called = by(to, 'calls').map((way) => name(way.from));
      const planners = by(to, 'plans').map((way) => way.from);
      return { title: part.title, text: `A folder Terraform is run in${part.sub === 'Terraform stack' ? '' : `: ${part.sub}`}.${called.length === 0 ? '' : ` It calls ${listed(called)}.`}${environments.length === 0 ? '' : ` Jobs deliver to ${listed(environments)}, which it is for by its name: a guess.`}${planners.length === 0 ? '' : ` ${jobs(planners)} only ${planners.length === 1 ? 'plans' : 'plan'} for it and ${planners.length === 1 ? 'changes' : 'change'} nothing.`}` };
    }
    case 'product':
      return { title: part.title, text: `Made in this repository for others to take. ${part.users === undefined || part.users === 0 ? 'No repository on this machine uses it.' : `${part.users === 1 ? 'One repository' : `${part.users} repositories`} on this machine ${part.users === 1 ? 'uses' : 'use'} it.`}` };
    case 'started': {
      const starting = by(to, 'starts').map((way) => way.from);
      return { title: part.title, text: `${jobs(starting)} ${starting.length === 1 ? 'starts' : 'start'} a pipeline in this repository.` };
    }
  }
}
