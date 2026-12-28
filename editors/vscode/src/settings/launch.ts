// What a local MCP server would start, written out for the user to agree to. Starting a
// program is the one thing here the settings page may never do by itself: the question is
// asked by the editor, with every character of the command in sight.

import { isRecord, list, record, text, texts } from '../shared/read';
import { visible } from '../shared/untrusted';

export interface Launch {
  /** The server it is for, as the user named it. */
  readonly server: string;
  /** What the program sent, to be sent back unchanged as the user's yes. */
  readonly launch: unknown;
  readonly command: string;
  readonly args: readonly string[];
  readonly env: readonly (readonly [string, string])[];
  /** The file behind the command; `undefined` where it was not found. */
  readonly program: string | undefined;
}

/** Reads the `confirm` of an answer. `undefined` where there is nothing to agree to. */
export function launchOf(server: string, confirm: unknown): Launch | undefined {
  if (!isRecord(confirm) || !isRecord(confirm['launch'])) {
    return undefined;
  }
  const launch = confirm['launch'];
  const env = Object.entries(record(launch['env'])).map(([name, value]): [string, string] => [name, typeof value === 'string' ? value : JSON.stringify(value)]);
  return {
    server,
    launch,
    command: text(launch['command']) ?? '',
    args: texts(launch['args']),
    env,
    program: text(confirm['program']),
  };
}

/** An argument as a shell would need it, so that blanks in it cannot be read as two. */
function quoted(arg: string): string {
  return /^[\w@%+=:,./${}-]+$/.test(arg) ? arg : `'${arg.replace(/'/g, `'\\''`)}'`;
}

/** The whole of it as lines of text, with nothing hidden in them. */
export function launchText(launch: Launch): string {
  const lines = [
    `Command:  ${visible([launch.command, ...launch.args].map(quoted).join(' '))}`,
    `Program file:  ${launch.program === undefined ? 'not found on this machine' : visible(launch.program)}`,
  ];
  if (launch.env.length > 0) {
    lines.push('Environment:', ...launch.env.map(([name, value]) => `    ${visible(name)}=${visible(value)}`));
  }
  return lines.join('\n');
}

/** What to ask, for one server or for several at once. */
export function launchQuestion(launches: readonly Launch[]): { readonly message: string; readonly detail: string; readonly action: string } {
  const one = launches.length === 1 ? launches[0] : undefined;
  const closing = 'It runs on this machine with your rights whenever a chat uses the server. Start only what you know.';
  if (one !== undefined) {
    return {
      message: `Let the MCP server "${visible(one.server)}" start this program?`,
      detail: `${launchText(one)}\n\n${closing}`,
      action: 'Allow This Program',
    };
  }
  return {
    message: `Let ${launches.length} MCP servers start these programs?`,
    detail: `${launches.map((launch) => `${visible(launch.server)}\n${launchText(launch)}`).join('\n\n')}\n\n${closing.replace('It runs', 'They run').replace('the server', 'them')}`,
    action: 'Allow These Programs',
  };
}

/** `params` without any yes the page may have put in: only the editor's question gives one. */
export function withoutConfirmed(params: Record<string, unknown>): Record<string, unknown> {
  const without = (value: Record<string, unknown>): Record<string, unknown> => Object.fromEntries(Object.entries(value).filter(([key]) => key !== 'confirmed'));
  const rest = without(params);
  if (Array.isArray(rest['servers'])) {
    rest['servers'] = list(rest['servers']).map((server) => (isRecord(server) ? without(server) : server));
  }
  return rest;
}
