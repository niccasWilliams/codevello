// Scenes for the chat outside the editor: an invented conversation in each of the states
// the view has to draw. Nothing here is a real project, model or person.

import type { FromView, ToView } from '../../src/shared/messages';
import type { Frame, Item } from '../../src/shared/model';

export interface Scene {
  readonly frame: Frame;
  readonly items: readonly Item[];
  /** What the host says later on, each after so many milliseconds. */
  readonly then?: readonly { readonly after: number; readonly message: ToView }[];
}

type Tool = Extract<Item, { kind: 'tool' }>;

const NOW = Date.now();

const FRAME: Frame = {
  agent: 'Codevello 0.3.0',
  folder: 'checkout-service',
  folders: 1,
  running: false,
  title: 'Retry a failed payment twice',
  mode: {
    current: 'ask',
    groups: [
      {
        name: '',
        options: [
          { value: 'read-only', name: 'Read-only', description: 'Reads and searches. Changes nothing.' },
          { value: 'ask', name: 'Ask', description: 'Asks before every change and command.' },
          { value: 'auto', name: 'Auto', description: 'Runs through, stops for risky steps.', warning: 'File changes and commands now run without asking.' },
        ],
      },
    ],
  },
  model: {
    current: 'team::coder-32b',
    groups: [
      {
        name: 'Team profile \u00b7 Company network',
        options: [
          { value: 'team::coder-32b', name: 'coder-32b', contextWindow: 128_000 },
          { value: 'team::vision-m', name: 'vision-m', contextWindow: 64_000 },
        ],
      },
    ],
  },
  thought: { current: 'default', groups: [{ name: '', options: [{ value: 'default', name: 'Default' }, { value: 'high', name: 'High' }] }] },
  usage: { used: 41_200, size: 128_000, estimated: false },
  context: { file: 'src/payment/retry.ts' },
  autoContext: 'fileAndSelection',
  canSetUp: true,
  canSearchFiles: true,
  canRefreshModels: true,
  canShowContext: true,
  canCompact: true,
  canOpenChats: true,
  recent: [],
  demo: false,
};

let nextId = 1;
const id = (): string => `i${nextId++}`;

const user = (text: string, attached: readonly string[] = []): Item => ({ id: id(), kind: 'user', text, attached });
const says = (text: string): Item => ({ id: id(), kind: 'assistant', text });
const thinks = (text: string): Item => ({ id: id(), kind: 'thought', text });
const step = (toolKind: string, title: string, more: Partial<Tool> = {}): Tool => ({ id: id(), kind: 'tool', toolKind, title, status: 'done', detail: '', ...more });
const reads = (path: string, more: Partial<Tool> = {}): Tool => step('read', `Read ${path}`, { detail: '42 lines', ...more });
const runs = (command: string, more: Partial<Tool> = {}): Tool => step('execute', `$ ${command}`, { detail: 'ok', ...more });

const TEST_OUTPUT = ['> checkout-service@2.4.0 test', '> node --test', '', '\u2714 a payment is retried twice (12 ms)', '\u2714 the third failure is reported (3 ms)', '\u2139 tests 2', '\u2139 pass 2'].join('\n');

function finished(): Item[] {
  return [
    user('A failed payment should be retried twice before the order is cancelled.', ['src/payment/retry.ts']),
    says('I will look at how a payment is charged today and where the retry belongs.'),
    reads('src/payment/retry.ts'),
    reads('src/payment/charge.ts'),
    step('search', "Search 'retry'", { detail: '7 matches in 3 files' }),
    reads('src/payment/charge.test.ts'),
    reads('src/order/cancel.ts'),
    reads('docs/payments.md'),
    reads('package.json'),
    runs('npm test -- payment', { detail: TEST_OUTPUT, durationMs: 9400 }),
    runs('git log --oneline -5 -- src/payment', { detail: 'a1b2c3d Charge in cents\n9f8e7d6 Report the provider error' }),
    says('The charge is made once in `charge.ts`. I will wrap it in a loop that tries three times and leave the cancelling as it is.'),
    step('edit', 'Edit src/payment/charge.ts', { diff: { label: 'src/payment/charge.ts', additions: 14, deletions: 3, canOpen: true } }),
    step('execute', '$ npm test -- payment', { status: 'failed', note: 'exit code 1', detail: '\u2716 the third failure is reported (4 ms)\n  expected 3 attempts, got 4', durationMs: 8100 }),
    says('One test counts the attempts and expects three. The loop ran once too often; I will fix the bound.'),
    step('edit', 'Edit src/payment/charge.ts', { diff: { label: 'src/payment/charge.ts', additions: 1, deletions: 1, canOpen: true } }),
    runs('npm test -- payment', { detail: TEST_OUTPUT, durationMs: 9100 }),
    reads('CHANGELOG.md'),
    says('A failed payment is now tried **three times** in all before the order is cancelled. The tests pass.\n\n- `src/payment/charge.ts` retries in a loop\n- nothing else changed'),
    { id: id(), kind: 'changes', files: [{ label: 'src/payment/charge.ts', itemId: 'i14', additions: 15, deletions: 4, canOpen: true, canUndo: true }] },
  ];
}

function working(): Item[] {
  return [
    user('Why does the build fail on the branch for the new checkout?'),
    says('I will read the pipeline file and run the build here.'),
    thinks('The failure is probably in the bundling step.'),
    reads('.gitlab-ci.yml'),
    thinks('It installs with a frozen lockfile.'),
    reads('package.json'),
    step('search', 'List src/checkout', { detail: '14 files' }),
    says('The pipeline builds with `npm run build`. I am running the same command now.'),
    step('execute', '$ npm run build', { status: 'running', detail: '> checkout-service@2.4.0 build\n> tsc -p tsconfig.build.json', startedAt: NOW - 14_000 }),
  ];
}

const LONG_PATH = 'packages/storefront/src/features/checkout/components/payment-methods/credit-card/CreditCardExpiryAndSecurityCodeInputGroupWithValidation.test.tsx';

function longNames(): Item[] {
  return [
    user(`Look at ${LONG_PATH} and tell me why it is slow.`, [LONG_PATH]),
    says('I will read the test and the component it covers.'),
    reads(LONG_PATH),
    reads(LONG_PATH.replace('.test.tsx', '.tsx')),
    runs(`node --test --test-name-pattern="${'a very long name of a test '.repeat(4)}" ${LONG_PATH}`),
    step('execute', `$ npx vitest run ${LONG_PATH} --reporter=verbose --coverage --coverage.reporter=text-summary`, { status: 'running', startedAt: NOW - 75_000 }),
  ];
}

/** A conversation of many turns, to see that a long one stays light. */
function long(turns: number): Item[] {
  const items: Item[] = [];
  for (let turn = 1; turn <= turns; turn += 1) {
    items.push(
      user(`Question ${turn}: what does module ${turn} export?`),
      says(`I will read module ${turn}.`),
      reads(`src/modules/module-${turn}.ts`),
      reads(`src/modules/module-${turn}.test.ts`),
      runs(`npm test -- module-${turn}`),
      says(`Module ${turn} exports one function, \`run${turn}\`, and its test covers the plain case.\n\n\`\`\`ts\nexport function run${turn}(): number {\n  return ${turn};\n}\n\`\`\``),
    );
  }
  return items;
}

const scene = (items: Item[], frame: Partial<Frame> = {}, then: Scene['then'] = []): Scene => ({ frame: { ...FRAME, ...frame }, items, then });

/** An empty chat, which is also what an address without a scene shows. */
export const WELCOME = scene([], { title: '', usage: { used: 0, size: 128_000, estimated: true } });

export const SCENES: Readonly<Record<string, Scene>> = {
  welcome: WELCOME,
  steps: scene(finished()),
  working: scene(working(), { running: true, runningSince: NOW - 48_000 }),
  'long-names': scene(longNames(), { running: true, runningSince: NOW - 80_000, context: { file: LONG_PATH } }),
  long: scene(long(150)),
};

/** What the host would say to something the page asked, as far as a scene can know. */
export function answerTo(_scene: Scene, message: FromView): ToView[] {
  switch (message.type) {
    case 'searchFiles':
      return [{ type: 'files', seq: message.seq, paths: ['src/payment/retry.ts', 'src/payment/charge.ts', 'docs/payments.md'].filter((path) => path.includes(message.query)) }];
    case 'getContext':
      return [
        {
          type: 'context',
          seq: message.seq,
          answer: {
            report: {
              model: 'coder-32b',
              window: 128_000,
              windowSource: 'server',
              maxOutput: 8192,
              reported: 41_200,
              estimated: 40_100,
              parts: [
                { kind: 'systemPrompt', group: 'fixed', label: 'System prompt', count: 1, tokens: 2100 },
                { kind: 'builtinTools', group: 'fixed', label: 'Built-in tools', count: 9, tokens: 1900 },
                { kind: 'projectRules', group: 'fixed', label: 'Project rules (AGENTS.md)', count: 1, tokens: 600 },
                { kind: 'toolResults', group: 'conversation', label: 'Tool results', count: 14, tokens: 27_300 },
                { kind: 'answers', group: 'conversation', label: 'Answers', count: 6, tokens: 6200 },
                { kind: 'userMessages', group: 'conversation', label: 'Your messages', count: 3, tokens: 2000 },
              ],
            },
          },
        },
      ];
    default:
      return [];
  }
}
