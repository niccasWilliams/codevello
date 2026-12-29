// An invented template and a module of it, in the shapes the program answers with.

import type { ActionRequest, Difference, Distance, ModuleAnswer, NamedTemplate, Place, Preview, Task, TemplateAnswer } from '../../src/shared/workbench';

const HOST = 'gitlab.example.com';
const ROOT = '/work/platform/service-template';
const LINT = `component:${HOST}/platform/components/lint`;

const template: NamedTemplate = {
  name: { project: 'platform/service-template', host: HOST },
  label: 'platform/service-template',
  folder: ROOT,
  origin: 'private',
  version: '3.2.0',
  own: false,
  standard: { parts: [], differs: ['image:*'], optional: ['tool:renovate'], notes: 'Services in Python.' },
};

export function templateOf(cwd: string): TemplateAnswer {
  return {
    kind: 'application',
    kindCertainty: 'read',
    template,
    layers: [{ folder: '/work', origin: 'private', templates: { application: template.name } }],
    candidates: [{ name: { project: 'shop/basket-service', host: HOST }, label: 'shop/basket-service', folder: cwd.replace(/[^\\/]+$/, 'basket-service'), version: '1.9.0', why: 'Of the same kind, with 9 of the usual parts.' }],
  };
}

export function distanceOf(place: (line: number) => Place): Distance {
  const there = (line: number): Place => ({ path: `${ROOT}/.gitlab-ci.yml`, line });
  const differences: Difference[] = [
    { id: 'check:security|missing', aspect: 'check', state: 'missing', text: 'No job looks for known weaknesses.', why: 'A dependency with a known hole is found before it is delivered.', use: 'high', optional: false, certainty: 'read', there: { text: 'The job `scan` does.', place: there(31) }, here: { text: 'None of the 7 jobs does.', place: place(1) } },
    { id: `${LINT}|older`, aspect: 'component', state: 'older', text: '`platform/components/lint` is at 1.4.0, the template at 2.0.0.', why: 'Fixes made there reach you.', use: 'medium', optional: false, certainty: 'read', there: { text: '2.0.0', place: there(3) }, here: { text: '1.4.0', place: place(4) }, comment: 'Held back until the old rules are gone.', fix: { kind: 'repo.changeVersion', use: 'component:build', to: '2.0.0', label: 'Change to 2.0.0' } },
    { id: 'tool:ruff|changed', aspect: 'tool', state: 'changed', text: 'Ruff is set up differently: line-length is 88, in the template 120.', why: 'Code looks the same everywhere.', use: 'low', optional: false, certainty: 'read', there: { text: 'line-length = 120', place: { path: `${ROOT}/ruff.toml`, line: 1 } }, here: { text: 'line-length = 88', place: place(1) } },
    { id: 'tool:renovate|missing', aspect: 'tool', state: 'missing', text: 'Renovate is not set up.', why: 'Updates come as merge requests.', use: 'low', optional: true, certainty: 'read', there: { text: 'renovate.json', place: { path: `${ROOT}/renovate.json` } }, here: { text: 'Nothing is written here.' } },
  ];
  return {
    template,
    differences,
    alike: [
      { id: 'check:tests', aspect: 'check', text: 'Runs tests', place: place(12) },
      { id: 'file:CODEOWNERS', aspect: 'file', text: 'CODEOWNERS' },
    ],
    intended: [{ id: 'branches:way|changed', aspect: 'branches', state: 'changed', text: 'Changes travel over dev, test, main, in the template over main.', why: 'Who knows one repository knows them all.', use: 'low', optional: false, certainty: 'stated', there: { text: 'main' }, here: { text: 'dev, test, main' }, origin: 'private', reason: 'Three systems to deliver to.' }],
    unseen: [],
  };
}

export function moduleOf(id: string, place: (line: number) => Place): ModuleAnswer {
  return {
    id,
    kind: 'component',
    name: 'lint',
    project: 'platform/components',
    folder: '/work/platform/components',
    description: 'Checks style and types.',
    files: [],
    version: '2.0.0',
    newest: '2.0.0',
    available: ['2.0.0', '1.4.0'],
    versionCertainty: 'read',
    inputs: [
      { name: 'paths', type: 'string', required: true, description: 'What to look at.', options: [], usual: 'src' },
      { name: 'stage', type: 'string', required: false, default: 'test', options: [] },
    ],
    inputsComplete: true,
    users: [{ project: 'shop/basket-service', folder: '/work/shop/basket-service', version: '2.0.0', inputs: { paths: 'src' }, place: place(4) }],
    reach: { state: 'yes', reasons: [{ state: 'yes', text: 'It is on the same server, and its image comes from an allowed registry.' }] },
    missing: [{ id: 'input', text: 'The input `paths` needs a value.' }],
    direct: false,
    whyNot: 'It needs the input `paths`.',
  };
}

/** The preview and the outcome of the actions on templates and modules. */
export function templateAction(request: ActionRequest, cwd: string): { readonly preview: Preview; readonly text: string; readonly tasks?: readonly Task[] } {
  const base = { care: 'safe' as const, warnings: [], blocked: null, confirm: null };
  if (request.kind === 'repo.saveTemplate') {
    return { preview: { ...base, title: 'Name a template', steps: [{ text: 'Save it in your own settings.', detail: null }], undo: 'Choose another, or none.', button: 'Save' }, text: 'Saved.' };
  }
  if (request.kind === 'repo.keepDifference') {
    return { preview: { ...base, title: 'Leave this difference as it is', steps: [{ text: 'It is not mentioned any more.', detail: null }], undo: 'Take it back in the list of intended differences.', button: 'Leave It' }, text: 'Noted.' };
  }
  if (request.kind === 'repo.addInclude') {
    return { preview: { ...base, title: 'Add lint', steps: [{ text: 'Add one entry to `.gitlab-ci.yml`.', detail: `+   - component: $CI_SERVER_FQDN/platform/components/lint@2.0.0` }], undo: 'Take the change back in Git.', button: 'Add' }, text: 'The entry is there.' };
  }
  const folders = Array.isArray(request['targets']) ? request['targets'].filter((folder): folder is string => typeof folder === 'string') : [cwd];
  const title = request.kind === 'repo.install' ? 'Add platform/components/lint' : request.kind === 'repo.align' ? 'Bring in line with platform/service-template' : 'Start a repository from platform/service-template';
  const tasks = folders.map((folder): Task => ({ title, prompt: `${title}.\n\nLimits\n- Start a new branch from a fresh main. No push, no merge.\n`, cwd: folder }));
  return { preview: { ...base, title, steps: folders.map((folder) => ({ text: `Open a chat in \`${folder}\`.`, detail: null })), undo: 'Close the chat. What the agent did stays on its own branch.', button: 'Start Chat', tasks }, text: 'Ready to start.', tasks };
}
