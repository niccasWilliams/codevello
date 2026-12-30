// Scenes for the chat outside the editor: an invented conversation in each of the states
// the view has to draw. Nothing here is a real project, model or person.

import { inlineDiff } from '../../src/shared/inlineDiff';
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
  agent: 'Codevello 0.5.0',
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

/** What a file held before and after the change of a step, by the step. */
const TEXTS = new Map<string, { readonly before: string | undefined; readonly after: string }>();

/** A step that changed a file, with both texts kept for whoever asks to see its lines. */
function changes(title: string, before: string | undefined, after: string, more: Partial<Tool> = {}): Tool {
  const rows = inlineDiff(before, after, Number.MAX_SAFE_INTEGER).hunks.flatMap((hunk) => hunk.rows);
  const count = (kind: string): number => rows.filter((row) => row.kind === kind).length;
  const label = title.replace(/^\S+ /, '');
  const made = step('edit', title, { diff: { label, additions: count('added'), deletions: count('removed'), canOpen: true }, ...more });
  TEXTS.set(made.id, { before, after });
  return made;
}

const CHARGE = `import { provider } from './provider';
import type { Order } from '../order/order';
import { report } from './report';

/** Charges what an order costs, in cents. */
export async function charge(order: Order): Promise<Receipt> {
  const amount = total(order);
  if (amount === 0) {
    return { paid: true, attempts: 0 };
  }
  const answer = await provider.charge(order.customer, amount);
  if (!answer.ok) {
    report(order, answer.error);
  }
  return { paid: answer.ok, attempts: 1 };
}

function total(order: Order): number {
  return order.lines.reduce((sum, line) => sum + line.cents * line.count, 0);
}

export interface Receipt {
  readonly paid: boolean;
  readonly attempts: number;
}
`;

const CHARGE_RETRIED = CHARGE.replace("import { report } from './report';\n", "import { report } from './report';\nimport { wait } from '../time';\n\n/** How often a payment is tried before the order is cancelled. */\nconst ATTEMPTS = 3;\n")
  .replace('/** Charges what an order costs, in cents. */', '/** Charges what an order costs, in cents. A payment that fails is tried again. */')
  .replace(
    `  const answer = await provider.charge(order.customer, amount);
  if (!answer.ok) {
    report(order, answer.error);
  }
  return { paid: answer.ok, attempts: 1 };`,
    `  for (let attempt = 1; attempt <= ATTEMPTS + 1; attempt += 1) {
    const answer = await provider.charge(order.customer, amount);
    if (answer.ok) {
      return { paid: true, attempts: attempt };
    }
    report(order, answer.error);
    await wait(attempt * 500);
  }
  return { paid: false, attempts: ATTEMPTS };`,
  );

const CHARGE_FIXED = CHARGE_RETRIED.replace('attempt <= ATTEMPTS + 1', 'attempt <= ATTEMPTS');

const TIME = `/** Waits, for a retry that should not come at once. */
export function wait(ms: number): Promise<void> {
  return new Promise((done) => setTimeout(done, ms));
}
`;

/** A file long enough for two places far apart, one of them with a line wider than any side bar. */
const REPORT = [
  "import { log } from '../log';",
  "import type { Order } from '../order/order';",
  '',
  "const ENDPOINT = 'https://alerts.example.com/v2/events';",
  '',
  ...Array.from({ length: 24 }, (_, index) => `export const CODE_${index + 1} = 'provider_error_${index + 1}';`),
  '',
  '/** Tells the team that a payment failed, with what the provider said. */',
  'export function report(order: Order, error: string): void {',
  "  log.warn('payment failed', { order: order.id, error });",
  '}',
  '',
].join('\n');

const REPORT_AFTER = REPORT.replace("const ENDPOINT = 'https://alerts.example.com/v2/events';", "const ENDPOINT = 'https://alerts.example.com/v3/events';\nconst TIMEOUT_MS = 2_000;").replace(
  "  log.warn('payment failed', { order: order.id, error });",
  "  log.warn('payment failed', { order: order.id, customer: order.customer, amount: order.lines.reduce((sum, line) => sum + line.cents * line.count, 0), currency: order.currency, error, endpoint: ENDPOINT, timeout: TIMEOUT_MS });",
);

/** A guide that is written anew from top to bottom: more than a chat shows of one change. */
const GUIDE = Array.from({ length: 420 }, (_, index) => (index % 12 === 0 ? `## Section ${index / 12 + 1}` : `Line ${index + 1} of the guide to payments.`)).join('\n');
const GUIDE_AFTER = GUIDE.split('\n')
  .map((line, index) => (index % 3 === 1 ? line.replace('guide to payments', 'handbook for payments') : line))
  .join('\n');

/** Lines wider than any side bar: one a view can wrap, and a table in one line, each with a small change far in. */
const table = (tries: number): string => JSON.stringify(Array.from({ length: 24 }, (_, index) => ({ path: `/service-${index + 1}`, target: `service-${index + 1}.internal.example`, retries: index === 17 ? tries : 1 })));
const routes = (tries: number): string =>
  ['/** Where requests go, and how often each is tried. */', `export const HEALTH = { path: '/health', target: 'https://health.internal.example/v1/status', timeoutMs: 2_000, retries: ${tries}, expect: 200 };`, '', `export const TABLE = JSON.parse('${table(tries)}');`, ''].join('\n');

const TEST_OUTPUT = ['> checkout-service@2.4.0 test', '> node --test', '', '\u2714 a payment is retried twice (12 ms)', '\u2714 the third failure is reported (3 ms)', '\u2139 tests 2', '\u2139 pass 2'].join('\n');

function finished(): Item[] {
  const retried = changes('Edit src/payment/charge.ts', CHARGE, CHARGE_RETRIED);
  const fixed = changes('Edit src/payment/charge.ts', CHARGE_RETRIED, CHARGE_FIXED);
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
    retried,
    step('execute', '$ npm test -- payment', { status: 'failed', note: 'exit code 1', detail: '\u2716 the third failure is reported (4 ms)\n  expected 3 attempts, got 4', durationMs: 8100 }),
    says('One test counts the attempts and expects three. The loop ran once too often; I will fix the bound.'),
    fixed,
    runs('npm test -- payment', { detail: TEST_OUTPUT, durationMs: 9100 }),
    reads('CHANGELOG.md'),
    says('A failed payment is now tried **three times** in all before the order is cancelled. The tests pass.\n\n- `src/payment/charge.ts` retries in a loop\n- nothing else changed'),
    {
      id: id(),
      kind: 'changes',
      files: [{ label: 'src/payment/charge.ts', itemId: fixed.id, additions: (retried.diff?.additions ?? 0) + (fixed.diff?.additions ?? 0), deletions: (retried.diff?.deletions ?? 0) + (fixed.diff?.deletions ?? 0), canOpen: true, canUndo: true }],
    },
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

const DEPLOY = 'kubectl --context staging -n checkout rollout restart deployment/checkout-service && kubectl --context staging -n checkout rollout status deployment/checkout-service --timeout=180s';

type Approval = NonNullable<Tool['approval']>;
const ONCE = { id: 'allow-once', label: 'Allow once', role: 'once' } as const;
const DENY = { id: 'deny', label: 'Deny', role: 'deny' } as const;
const asks = (toolKind: string, title: string, approval: Omit<Approval, 'requestId' | 'title'>, more: Partial<Tool> = {}): Tool =>
  step(toolKind, title, { status: 'waiting', ...more, approval: { requestId: `r${nextId}`, title: approval.kind === 'command' ? 'Run a shell command' : title, ...approval } });

/** A change that waits for its answer. */
function asksChange(title: string, before: string | undefined, after: string): Tool {
  const made = changes(title, before, after, { status: 'waiting' });
  return { ...made, approval: { requestId: `r${made.id}`, kind: 'edit', title, body: '', reason: 'The ask mode asks before every change of a file.', choices: [ONCE, DENY] } };
}

/** Changes of every size, each to be opened where it stands: a word, a new file, two places, a guide written anew. */
function changed(): Item[] {
  return [
    user('Count the attempts right, move the waiting into a helper and bring the guide up to date.'),
    says('The bound of the loop is one too high. I will fix it, add the helper and go through the guide.'),
    changes('Edit src/payment/charge.ts', CHARGE_RETRIED, CHARGE_FIXED),
    changes('Write src/time.ts', undefined, TIME),
    changes('Edit src/payment/report.ts', REPORT, REPORT_AFTER),
    changes('Edit docs/payments.md', GUIDE, GUIDE_AFTER),
    changes('Write src/payment/legacy.ts', 'export const LEGACY = true;\n', ''),
    step('edit', 'Edit src/payment/keys.ts', { diff: { label: 'src/payment/keys.ts', additions: 2, deletions: 2, canOpen: false } }),
    changes('Edit config/routes.ts', routes(2), routes(5)),
    says('The loop now stops after three attempts, the waiting has a file of its own, and the guide says handbook throughout.'),
  ];
}

function approvals(): Item[] {
  return [
    user('Run the tests and restart the service on staging.'),
    says('I will run the tests first.'),
    asks('execute', '$ npm test -- payment', {
      kind: 'command',
      body: 'npm test -- payment',
      reason: 'The ask mode asks before every command.',
      choices: [ONCE, { id: 'allow-session', label: 'Allow this exact command for the session', role: 'session' }, { id: 'allow-alike', label: 'Allow `npm test \u2026` for the session', role: 'session' }, DENY],
    }),
    asksChange('Edit src/payment/charge.ts', CHARGE, CHARGE_RETRIED),
    asks('other', 'Call create_issue on MCP server tracker', {
      kind: 'mcp',
      body: '{\n  "title": "Retry a failed payment twice",\n  "labels": ["payments"],\n  "body": "The charge is tried three times in all."\n}',
      reason: 'This tool changes something outside the project.',
      choices: [ONCE, { id: 'allow-session', label: 'Allow this tool for the session', role: 'session' }, DENY],
    }),
    asks('read', 'Read in the repository sdk, which is at /home/me/work/sdk', {
      kind: 'other',
      body: '',
      reason: 'This is outside the project. Files there are read and never changed.',
      choices: [ONCE, { id: 'allow-session', label: 'Allow reading there for this chat', role: 'session' }, { id: 'allow-always', label: 'Always allow reading there, saved in your settings', role: 'session' }, DENY],
    }),
  ];
}

function risky(): Item[] {
  return [
    user('Restart the service on staging.'),
    reads('deploy/staging.yaml'),
    says('The service runs as `checkout-service` in the namespace `checkout`.'),
    asks('execute', `$ ${DEPLOY}`, {
      kind: 'command',
      body: DEPLOY,
      where: 'deploy',
      auto: true,
      reason: 'The auto mode asks here: the command changes something outside the project, on a cluster.',
      choices: [ONCE, DENY],
    }),
  ];
}

const question = (text: string, options: Extract<Item, { kind: 'question' }>['options'], more: Partial<Extract<Item, { kind: 'question' }>> = {}): Item => ({
  id: id(),
  kind: 'question',
  requestId: `q${nextId}`,
  question: text,
  options,
  freeText: true,
  ...more,
});

function questions(): Item[] {
  return [
    user('Add the retry.'),
    reads('src/payment/charge.ts'),
    question('Which branch should the retry build on?', [{ label: 'main' }, { label: 'release/2.4' }], { answer: 'main' }),
    question('How should a payment that fails three times end?', [
      { label: 'Cancel the order', description: 'As today. The customer gets the usual mail.', recommended: true },
      {
        label: 'Park it for support',
        description:
          'The order stays open and a ticket is written for the support team, who can then try another way of paying together with the customer. This needs a new state for the order, a change of the database and a view for the team, so it is the larger piece of work.',
      },
      { label: 'Ask the customer', description: 'A mail with a link to pay again within two days.' },
    ]),
  ];
}

function plainQuestion(): Item[] {
  return [user('Clean up the branches.'), question('Delete the 4 merged branches on the remote too?', [{ label: 'Yes' }, { label: 'Only here' }, { label: 'No' }], { freeText: false })];
}

/** A drawing for a picture of a scene: stripes of two greys, as a bitmap of a few bytes. */
function bitmap(width: number, height: number): string {
  const row = Math.ceil((width * 3) / 4) * 4;
  const bytes = new Uint8Array(54 + row * height);
  const view = new DataView(bytes.buffer);
  bytes.set([0x42, 0x4d]);
  view.setUint32(2, bytes.length, true);
  view.setUint32(10, 54, true);
  view.setUint32(14, 40, true);
  view.setInt32(18, width, true);
  view.setInt32(22, height, true);
  view.setUint16(26, 1, true);
  view.setUint16(28, 24, true);
  view.setUint32(34, row * height, true);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const shade = y < height / 6 ? 70 : (x + y) % 24 < 3 ? 120 : x < width / 4 ? 95 : 150;
      bytes.set([shade + 20, shade, shade - 10], 54 + y * row + x * 3);
    }
  }
  let binary = '';
  bytes.forEach((byte) => (binary += String.fromCharCode(byte)));
  return btoa(binary);
}

const ATTACH: NonNullable<Frame['attach']> = {
  images: { mimeTypes: ['image/png', 'image/jpeg', 'image/webp', 'image/gif'], maxCount: 10, maxBytes: 3_750_000, maxTotalBytes: 5_500_000, suggestedSide: 2048 },
  files: { maxBytes: 8_388_608 },
};
const SHOT = { id: 'shot-1', kind: 'image', name: 'Screenshot 2031-04-02 at 10.14.22.png', bytes: 412_300, width: 1728, height: 1080 } as const;
const PHOTO = { id: 'shot-2', kind: 'image', name: 'whiteboard.jpg', bytes: 1_240_000, width: 1536, height: 2048 } as const;
const LOG = { id: 'f1', kind: 'file', name: 'build.log', bytes: 84_200, where: '/home/me/Downloads/build.log' } as const;
const SHAPES: Readonly<Record<string, readonly [number, number]>> = { 'shot-1': [64, 40], 'shot-2': [30, 40], 'old-1': [64, 36] };

function pictured(): Item[] {
  return [
    {
      id: id(),
      kind: 'user',
      text: 'The total is cut off on the phone, see the first picture. The second is from before the change.',
      attached: ['/home/me/Downloads/build.log'],
      pictures: [
        { id: 'shot-1', name: SHOT.name, width: 1728, height: 1080, bytes: 412_300 },
        { id: 'old-1', name: 'before.png', width: 1280, height: 720, bytes: 98_000 },
        { id: 'gone-1', name: 'Screenshot of the old checkout.png', missing: true },
      ],
    },
    says('In the first picture the total wraps below the button, because the row does not shrink.'),
    reads('src/checkout/Summary.tsx'),
  ];
}

const COMMANDS: NonNullable<Frame['background']> = [
  { id: 'c1', command: 'npm run dev -- --port 5173', state: 'running', startedAt: NOW - 754_000, lastLine: 'ready on port 5173' },
  { id: 'c2', command: 'docker compose up database --wait && npm run migrate -- --env=local --verbose', state: 'running', startedAt: NOW - 42_000 },
  { id: 'c3', command: 'npm test -- --watch=false', state: 'exited', exitCode: 1, startedAt: NOW - 96_000, endedAt: NOW - 30_000, lastLine: '2 failed, 40 passed' },
  { id: 'c4', command: 'npm run lint', state: 'exited', exitCode: 0, startedAt: NOW - 20_000, endedAt: NOW - 5000, lastLine: 'no problems' },
];

const BLIND: Frame['model'] = {
  current: 'team::coder-32b',
  groups: [{ name: 'Team profile', options: [{ value: 'team::coder-32b', name: 'coder-32b', images: 'no' }, { value: 'team::vision-m', name: 'vision-m', images: 'yes' }] }],
};

const scene = (items: Item[], frame: Partial<Frame> = {}, then: Scene['then'] = []): Scene => ({ frame: { ...FRAME, ...frame }, items, then });

/** An empty chat, which is also what an address without a scene shows. */
export const WELCOME = scene([], { title: '', usage: { used: 0, size: 128_000, estimated: true } });

export const SCENES: Readonly<Record<string, Scene>> = {
  welcome: WELCOME,
  steps: scene(finished()),
  working: scene(working(), { running: true, runningSince: NOW - 48_000 }),
  'long-names': scene(longNames(), { running: true, runningSince: NOW - 80_000, context: { file: LONG_PATH } }),
  long: scene(long(150)),
  approvals: scene(approvals(), { running: true, runningSince: NOW - 20_000 }),
  // The lines of a change, in the step that made it and where one waits for its answer.
  changes: scene(changed()),
  'approval-change': scene([user('The loop runs once too often.'), says('The bound is one too high. I will fix it.'), asksChange('Edit src/payment/charge.ts', CHARGE_RETRIED, CHARGE_FIXED)], { running: true, runningSince: NOW - 6000 }),
  'approval-long': scene([user('Try the health check and the reports more often.'), says('Both are tried twice today. I will raise them to five.'), asksChange('Edit config/routes.ts', routes(2), routes(5))], { running: true, runningSince: NOW - 6000 }),
  'approval-large': scene([user('Retry a failed payment.'), says('I will wrap the charge in a loop.'), asksChange('Edit src/payment/charge.ts', CHARGE, CHARGE_RETRIED)], { running: true, runningSince: NOW - 6000 }),
  risky: scene(risky(), { running: true, runningSince: NOW - 9000, ...(FRAME.mode === undefined ? {} : { mode: { ...FRAME.mode, current: 'auto' } }) }),
  question: scene(questions(), { running: true, runningSince: NOW - 30_000 }),
  'question-plain': scene(plainQuestion(), { running: true, runningSince: NOW - 5000 }),
  // Three steps at once, which end in another order than they began.
  parallel: scene(
    [
      user('Check the three services.'),
      says('I am running the checks of all three at once.'),
      step('execute', '$ npm test --workspace=cart', { status: 'running', startedAt: NOW - 21_000 }),
      step('execute', '$ npm test --workspace=checkout', { status: 'running', startedAt: NOW - 20_000 }),
      step('execute', '$ npm test --workspace=stock', { status: 'running', startedAt: NOW - 19_000 }),
    ],
    { running: true, runningSince: NOW - 25_000 },
    [
      { after: 1200, message: { type: 'changes', changes: [{ type: 'patch', id: `i${nextId - 2}`, patch: { status: 'done', detail: 'ok', durationMs: 20_100 } }] } },
      { after: 1300, message: { type: 'changes', changes: [{ type: 'patch', id: `i${nextId - 3}`, patch: { detail: 'cart: 12 of 40' } }] } },
      { after: 2200, message: { type: 'changes', changes: [{ type: 'patch', id: `i${nextId - 1}`, patch: { status: 'failed', note: 'exit code 1', detail: 'stock: 1 failed' } }] } },
      { after: 3200, message: { type: 'changes', changes: [{ type: 'patch', id: `i${nextId - 3}`, patch: { status: 'done', detail: 'ok', durationMs: 24_000 } }] } },
    ],
  ),
  proposal: scene([
    user('How do we usually merge here?'),
    step('read', 'Look at repository branches', { detail: 'dev, main, 6 feature branches' }),
    step('other', 'Propose a strategy', {
      detail: 'Offered to the user. Nothing holds yet.',
      proposal: { title: 'Remember how this repository works', why: 'Most merges went from dev to main, and every release was tagged on main. With that written down I can tell you when a branch starts in the wrong place.', label: 'Save' },
    }),
    says('Work is merged into `dev` and released from `main`. I have suggested to remember that; look at it before it holds.'),
  ]),
  // A turn that runs, with two messages the program has not read yet and one it has.
  between: scene(
    [
      user('Why does the build fail on the branch for the new checkout?'),
      says('I will read the pipeline file and run the build here.'),
      reads('.gitlab-ci.yml'),
      { id: id(), kind: 'user', text: 'It started failing on Tuesday, if that helps.', attached: [], between: true },
      says('Then the change of the lockfile on Tuesday is the first thing to look at.'),
      step('execute', '$ git log --since=tuesday --oneline -- package-lock.json', { status: 'running', startedAt: NOW - 4000 }),
    ],
    {
      running: true,
      runningSince: NOW - 31_000,
      canAdd: true,
      attach: ATTACH,
      waiting: [
        { id: 'm2', text: 'Only look at the storefront package, the others are fine.', attached: 0 },
        { id: 'm3', text: 'This is what the pipeline printed', attached: 2 },
      ],
    },
  ),
  background: scene(finished().slice(0, 4), { canAdd: true, background: COMMANDS }),
  'background-running': scene(working(), { running: true, runningSince: NOW - 48_000, canAdd: true, background: COMMANDS.slice(0, 2) }),
  'context-near': scene(finished(), { usage: { used: 85_800, size: 128_000, estimated: false }, canSetWindow: true }),
  'context-later': scene(finished(), { usage: { used: 85_800, size: 128_000, estimated: false }, compactLater: true, canSetWindow: true }),
  'context-full': scene(finished(), { usage: { used: 121_000, size: 128_000, estimated: false }, compactLater: true, canSetWindow: true }),
  'context-unknown': scene(finished().slice(0, 3), { usage: { used: 41_200, size: 0, estimated: true }, canSetWindow: true }),
  'context-managed': scene(finished().slice(0, 3), { canSetWindow: true }),
  attach: scene(finished().slice(0, 3), { attach: ATTACH, attachments: [SHOT, PHOTO, LOG] }),
  'attach-refused': scene([], { title: '', attach: ATTACH, attachments: [SHOT], attachNote: 'The images of a message can have 5.5 MB together. Send this one with the next message.' }),
  'attach-blind': scene(finished().slice(0, 3), { attach: ATTACH, attachments: [SHOT, LOG], ...(BLIND === undefined ? {} : { model: BLIND }) }),
  pictures: scene(pictured(), { attach: ATTACH }),
  'pictures-failed': scene(
    [
      ...pictured().slice(0, 1),
      { id: id(), kind: 'notice', severity: 'error', title: 'The request failed', text: 'The model coder-32b does not see images. Choose another model, or send the message without them.', retry: true, withoutImages: true },
    ],
    { attach: ATTACH, ...(BLIND === undefined ? {} : { model: BLIND }) },
  ),
};

/** What the host would say to something the page asked, as far as a scene can know. */
export function answerTo(_scene: Scene, message: FromView): ToView[] {
  switch (message.type) {
    case 'getPicture': {
      const shape = SHAPES[message.id];
      return [shape === undefined ? { type: 'picture', id: message.id } : { type: 'picture', id: message.id, mimeType: 'image/bmp', data: bitmap(shape[0], shape[1]) }];
    }
    case 'getDiff': {
      const texts = TEXTS.get(message.id);
      return [{ type: 'diff', seq: message.seq, id: message.id, ...(texts === undefined ? {} : { diff: inlineDiff(texts.before, texts.after) }) }];
    }
    case 'searchFiles':
      return [{ type: 'files', seq: message.seq, paths: ['src/payment/retry.ts', 'src/payment/charge.ts', 'docs/payments.md'].filter((path) => path.includes(message.query)) }];
    case 'commandOutput':
      return [{ type: 'commandOutput', id: message.id, output: ['> checkout-service@2.4.0 test', '> node --test', '', '\u2714 a payment is retried twice (12 ms)', '\u2716 the third failure is reported (4 ms)', '  expected 3 attempts, got 4', '\u2716 a refund keeps its currency (2 ms)', '2 failed, 40 passed'].join('\n') }];
    case 'stopCommand':
      return [{ type: 'commandKept', id: message.id, error: 'This command is no longer known.' }];
    case 'setWindow':
      return [_scene === SCENES['context-managed'] ? { type: 'windowSet', seq: message.seq, error: 'The connection `team` is provided by your organisation. Its window cannot be changed here.' } : { type: 'windowSet', seq: message.seq }];
    case 'getContext':
      return [
        {
          type: 'context',
          seq: message.seq,
          answer: {
            report: {
              connection: 'team',
              model: 'coder-32b',
              ...(_scene.frame.usage?.size === 0 ? { window: undefined, windowSource: 'unknown' } : { window: 128_000, windowSource: 'server' }),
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
