// What the parts Template and Environment say first, and which group a thing belongs to: one
// sentence about the state, in words somebody new to pipelines understands. Kept apart from
// the page, so that the same facts read the same wherever they are said.

import type { Around, AroundPlace, AroundVariable, Difference, Distance, Environment, EnvironmentRules, Overview, TemplateAnswer } from './workbench';
import { plural } from './workbenchWords';

export type SaidTone = 'ok' | 'warn' | 'err' | 'info';

/** The state in one sentence, and at most one more that says what follows. Names stand between backticks. */
export interface Said {
  readonly tone: SaidTone;
  readonly text: string;
  readonly more?: string;
}

export const KIND_PLURAL: Readonly<Record<Overview['kind'], string>> = {
  application: 'applications',
  library: 'libraries',
  component: 'component repositories',
  infrastructure: 'infrastructure repositories',
  unknown: 'repositories of an unknown kind',
};

/** A name as it stands in a sentence: between backticks, and with none of its own. */
const named = (name: string): string => `\`${name.replace(/`/g, "'")}\``;

// ----- the template -----

/**
 * How a part of the template stands to this repository. `new`: the template has it, and here it
 * is missing or older. `differs`: both have it, each in its own way. `purpose`: somebody declared
 * the difference as meant. `same`: as in the template.
 */
export type Lane = 'new' | 'differs' | 'purpose' | 'same';

export const LANES: readonly Lane[] = ['new', 'differs', 'purpose', 'same'];

export interface Lanes {
  readonly new: readonly Difference[];
  readonly differs: readonly Difference[];
  readonly purpose: Distance['intended'];
  readonly same: Distance['alike'];
}

/** Everything the comparison found, by lane. Within a lane the order of the program holds: the most useful first. */
export function lanes(distance: Distance): Lanes {
  return {
    new: distance.differences.filter((difference) => difference.state !== 'changed'),
    differs: distance.differences.filter((difference) => difference.state === 'changed'),
    purpose: distance.intended,
    same: distance.alike,
  };
}

export const LANE_WORDS: Readonly<Record<Lane, { readonly title: string; readonly short: string; readonly about: string }>> = {
  new: { title: 'Not here yet', short: 'not here yet', about: 'The template has these. Here they are missing or older.' },
  differs: { title: 'Done differently', short: 'done differently', about: 'Both have these, each in its own way. Take the way of the template, or keep yours.' },
  purpose: { title: 'Different on purpose', short: 'different on purpose', about: 'Somebody said these are meant to differ. They are not counted.' },
  same: { title: 'The same', short: 'the same', about: 'As in the template. Nothing to do.' },
};

/** The lanes that ask for something, the one with the most useful difference first. */
export function openLanes(all: Lanes): readonly ('new' | 'differs')[] {
  const rank = (differences: readonly Difference[]): number => Math.min(3, ...differences.map((difference) => ['high', 'medium', 'low'].indexOf(difference.use)));
  const order: ('new' | 'differs')[] = rank(all.differs) < rank(all.new) ? ['differs', 'new'] : ['new', 'differs'];
  return order.filter((lane) => all[lane].length > 0);
}

/**
 * The first sentence of the template part. `trial` is the name of a repository that is only
 * compared with and not named as the template.
 */
export function templateSaid(answer: TemplateAnswer, distance: Distance | undefined, trial?: string): Said {
  const kinds = KIND_PLURAL[answer.kind];
  const template = distance?.template ?? answer.template;
  if (template === undefined) {
    return {
      tone: 'info',
      text: `No template is named for ${kinds} yet.`,
      more: answer.candidates.length > 0 ? 'Pick one below. Until then there is nothing to compare this repository with.' : 'None was found on this machine. Check one out next to this repository and it appears here.',
    };
  }
  if (trial === undefined && template.own) {
    return { tone: 'ok', text: `This repository is the template for ${kinds}.`, more: 'Others of its kind are compared with it. There is nothing to compare it with.' };
  }
  if (trial === undefined && (template.folder === undefined || answer.problem !== undefined)) {
    return { tone: 'warn', text: `The template ${named(template.label)} is not on this machine.`, more: answer.problem ?? 'So there is nothing to compare with. Check it out on this machine, or name another one.' };
  }
  if (distance === undefined) {
    return { tone: 'info', text: `The template is ${named(template.label)}.` };
  }
  const count = distance.differences.length;
  const whom = trial === undefined ? `its template ${named(template.label)}` : named(trial);
  if (count === 0) {
    return { tone: 'ok', text: trial === undefined ? `This repository matches ${whom}.` : `Nothing differs from ${whom}.`, ...(trial === undefined ? {} : { more: 'It is not named as the template: you are only comparing.' }) };
  }
  const high = distance.differences.filter((difference) => difference.use === 'high').length;
  const urgent = high === 0 ? '' : `Settling ${high === count ? (count === 1 ? 'it' : 'them') : `${high} of them`} helps a lot.`;
  const compared = trial === undefined ? '' : 'It is not named as the template: you are only comparing.';
  const more = [urgent, compared].filter((part) => part !== '').join(' ');
  return { tone: high > 0 ? 'warn' : 'info', text: `${plural(count, 'thing')} ${count === 1 ? 'differs' : 'differ'} from ${whom}.`, ...(more === '' ? {} : { more }) };
}

// ----- the environment -----

export const INTERNET_WORDS: Readonly<Record<NonNullable<EnvironmentRules['internet']>, { readonly short: string; readonly border: string }>> = {
  yes: { short: 'with internet', border: 'No border: jobs reach the internet' },
  proxy: { short: 'with internet through a proxy', border: 'Border: only what the proxy lets through' },
  no: { short: 'without internet', border: 'Border: jobs do not reach the internet' },
};

/** The places the files name, by whether jobs get there. */
export interface Sides {
  readonly inside: readonly AroundPlace[];
  readonly outside: readonly AroundPlace[];
  readonly unknown: readonly AroundPlace[];
}

export function sides(around: Around | undefined): Sides {
  const places = around?.places ?? [];
  return {
    inside: places.filter((place) => place.reach === 'yes'),
    outside: places.filter((place) => place.reach === 'no'),
    unknown: places.filter((place) => place.reach === 'unknown'),
  };
}

/** Whether nobody said anything yet about what jobs reach. A name or a note says nothing about that. */
export function unsaid(rules: EnvironmentRules): boolean {
  return rules.internet === undefined && rules.registries === undefined && rules.reachable === undefined;
}

/** What holds, in one sentence: what the place is called, the internet, where images come from. */
export function rulesSaid(rules: EnvironmentRules): string {
  if (unsaid(rules)) {
    return '';
  }
  const where = rules.name === undefined ? 'Jobs run' : `Jobs run in ${named(rules.name)},`;
  const internet = rules.internet === undefined ? 'and nobody said whether they reach the internet' : INTERNET_WORDS[rules.internet].short;
  const registries = rules.registries ?? [];
  const images = registries.length === 0 ? '' : ` Images may come from ${registries.slice(0, 3).map(named).join(', ')}${registries.length > 3 ? ` and ${registries.length - 3} more` : ''}.`;
  return `${where} ${internet}.${images}`;
}

/** The variables jobs use, by whether a file gives them a value. */
export function variablesBy(around: Around | undefined): { readonly nowhere: readonly AroundVariable[]; readonly given: readonly AroundVariable[] } {
  const all = around?.variables ?? [];
  return { nowhere: all.filter((variable) => variable.given === 'nowhere'), given: all.filter((variable) => variable.given !== 'nowhere') };
}

/** The first sentence of the environment part. */
export function environmentSaid(environment: Environment): Said {
  const { rules, around } = environment;
  const held = rulesSaid(rules);
  const more = held === '' ? {} : { more: held };
  const failing = around?.findings.length ?? 0;
  if (failing > 0) {
    return { tone: 'err', text: failing === 1 ? '1 job cannot get its image here.' : `${failing} jobs cannot get their images here.`, ...more };
  }
  const { outside, unknown } = sides(around);
  if (outside.length > 0) {
    return { tone: 'warn', text: `${plural(outside.length, 'place')} the files name ${outside.length === 1 ? 'is' : 'are'} out of reach for jobs.`, ...more };
  }
  if (unsaid(rules)) {
    const hinted = environment.suggested.internet !== undefined || environment.suggested.registries !== undefined || environment.suggested.reachable !== undefined;
    return {
      tone: 'info',
      text: 'Nobody said yet what the jobs of this repository can reach.',
      more: hinted ? 'The files give a hint. Confirm it, and the map and the checks know what will work here.' : 'Answer the questions below, and the map and the checks know what will work here.',
    };
  }
  if (around === undefined) {
    return { tone: 'info', text: held };
  }
  if (around.jobs === 0) {
    return { tone: 'info', text: 'This repository has no pipeline, so no jobs run for it.', ...more };
  }
  if (unknown.length > 0) {
    return { tone: 'ok', text: 'Nothing the files name is out of reach for jobs.', more: `For ${plural(unknown.length, 'place')} nobody said whether jobs get there. ${held}` };
  }
  return { tone: 'ok', text: 'Jobs reach everything the files name.', ...more };
}

/** A few names in a row, and how many more there are. */
export function listed(names: readonly string[], more = 0, most = 3): string {
  const shown = names.slice(0, most);
  const left = names.length - shown.length + more;
  return `${shown.join(', ')}${left > 0 ? ` and ${left} more` : ''}`;
}
