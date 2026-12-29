// The conversation as a list of items, built from what the program reports. Pure: every
// method returns the changes it made, which the caller forwards to the view.

import { fileURLToPath } from 'node:url';
import {
  count,
  type FileDiff,
  meta,
  permissionOptions,
  type QuestionForm,
  record,
  text,
  toolContent,
} from '../agent/protocol';
import type {
  Approval,
  ApprovalChoice,
  ApprovalKind,
  ApprovalOutcome,
  Change,
  ChangedFile,
  DiffSummary,
  Item,
  ItemPatch,
  Proposal,
  SameFile,
  ToolStatus,
} from '../shared/model';
import { type Picture, Pictures } from '../shared/attachments';
import { PROBLEMS_LABEL, withoutProblems } from '../shared/problems';
import type { ActionRequest } from '../shared/workbench';
import { actionRequest } from '../shared/workbenchRead';

type Tool = Extract<Item, { kind: 'tool' }>;

/** Turns an absolute path into the label the user knows the file by. */
export type Labeller = (path: string) => string;

/** What a tool wrote is shown up to this length; the program has the rest. */
export const MAX_DETAIL_CHARS = 20_000;
/** Of output that is longer, this much of the end is shown once the tool is done. */
const KEPT_END_CHARS = 14_000;
const MAX_NOTE_CHARS = 80;
/** The tool by which the model asks the user, and how the program begins the title of its call. */
const ASK_TOOL = 'ask_user';
const ASK_TITLE = 'Ask: ';

/**
 * Output as text to read. A line end of Windows and the codes that only colour a terminal
 * draw nothing here and are left out; any other control character stays, for the view to
 * spell out.
 */
function plain(output: string): string {
  return output.replace(/\r\n/g, '\n').replace(/\u001b\[[0-9;]*m/g, '');
}

/**
 * Cuts long output. While a tool runs, the start is shown and never changes, so that
 * reading or selecting it is not disturbed by what follows. Once it is done, the end is
 * shown as well, which is where a failure says why.
 */
function shortened(output: string, done: boolean): string {
  const chars = Array.from(output);
  const rest = chars.length - MAX_DETAIL_CHARS;
  if (rest <= 0) {
    return output;
  }
  const left = (count: number): string => `${count.toLocaleString('en-US')} characters`;
  if (!done) {
    return `${chars.slice(0, MAX_DETAIL_CHARS).join('')}\n\u2026 ${left(rest)} more so far, not shown.`;
  }
  const start = chars.slice(0, MAX_DETAIL_CHARS - KEPT_END_CHARS).join('');
  return `${start}\n\u2026 ${left(rest)} are not shown \u2026\n${chars.slice(-KEPT_END_CHARS).join('')}`;
}

const STATUS: Readonly<Record<string, ToolStatus>> = {
  pending: 'waiting',
  in_progress: 'running',
  completed: 'done',
  failed: 'failed',
};

function role(kind: string): ApprovalChoice['role'] {
  if (kind === 'allow_once') {
    return 'once';
  }
  return kind === 'allow_always' ? 'session' : 'deny';
}

/** The steps that changed one file in one answer, in order. */
interface FileSteps {
  readonly label: string;
  readonly items: string[];
}

/** Both texts of a file an answer changed: before its first change and after its last. */
export interface ChangeTexts {
  readonly label: string;
  readonly path: string;
  readonly before: string | undefined;
  readonly after: string;
}

/** Which kind of step an approval is asked for, read from what the program sent of it. */
function approvalKind(call: Record<string, unknown>, isChange: boolean): ApprovalKind {
  const input = record(call['rawInput']);
  if (isChange || text(input['path']) !== undefined) {
    return 'edit';
  }
  if (text(input['command']) !== undefined) {
    return 'command';
  }
  return text(input['server']) !== undefined ? 'mcp' : 'other';
}

export class Transcript {
  private items: Item[] = [];
  /** What each `changes` item lists, by its id. */
  private readonly changeSets = new Map<string, readonly FileSteps[]>();
  private nextId = 1;
  /** Item ids by the program's tool call ids. */
  private readonly tools = new Map<string, string>();
  /** The questions shown, by the tool calls that asked them. Nothing yet while a call has not asked. */
  private readonly questions = new Map<string, string | undefined>();
  /** Both texts of the changes shown, by item id, for the editor's diff view. */
  private readonly diffs = new Map<string, FileDiff>();
  /** Item ids by the program's ids of the prompts it tells again. */
  private readonly prompts = new Map<string, string>();
  /** What each suggestion of the model would do, by the item that shows it. */
  private readonly proposals = new Map<string, ActionRequest>();
  /** The content of the images shown, for as long as this chat is on screen. */
  readonly pictures = new Pictures();
  private nextPicture = 1;

  constructor(
    private readonly label: Labeller,
    /** The clock steps are stamped by, so the view can say how long one has been running. */
    private readonly now: () => number = Date.now,
  ) {}

  snapshot(): readonly Item[] {
    return this.items;
  }

  diff(itemId: string): FileDiff | undefined {
    return this.diffs.get(itemId);
  }

  private id(): string {
    return `i${this.nextId++}`;
  }

  private append(item: Item): Change {
    this.items.push(item);
    return { type: 'append', item };
  }

  private patch(id: string, patch: ItemPatch): Change[] {
    const index = this.items.findIndex((item) => item.id === id);
    const item = this.items[index];
    if (item === undefined) {
      return [];
    }
    this.items[index] = { ...item, ...patch };
    return [{ type: 'patch', id, patch }];
  }

  private step(itemId: string): Tool | undefined {
    const item = this.items.find((candidate) => candidate.id === itemId);
    return item?.kind === 'tool' ? item : undefined;
  }

  /**
   * The changes behind an item whose texts are still with the program, with its name for
   * each: of a step its own, of a list of changes all of those that can be compared.
   */
  missing(itemId: string): { item: string; change: string }[] {
    const steps = this.changeSets.get(itemId)?.flatMap((file) => file.items) ?? [itemId];
    return steps.flatMap((item) => {
      const change = this.step(item)?.diff?.changeId;
      return change === undefined || this.diffs.has(item) ? [] : [{ item, change }];
    });
  }

  /** Takes in the texts of a change the program kept. `undefined` where they are gone. */
  loaded(itemId: string, diff: FileDiff | undefined): Change[] {
    if (diff !== undefined) {
      this.diffs.set(itemId, diff);
      return [];
    }
    const known = this.step(itemId)?.diff;
    return known === undefined ? [] : this.patch(itemId, { diff: { ...known, canOpen: false } });
  }

  /** The texts behind a list of changes, for the editor's comparison of all of them. */
  changes(itemId: string): readonly ChangeTexts[] {
    return (this.changeSets.get(itemId) ?? []).flatMap(({ label, items }) => {
      const texts = items.map((item) => this.diffs.get(item));
      const [first, last] = [texts[0], texts[texts.length - 1]];
      // A comparison of all of it needs every change to the file: one whose texts are gone leaves none.
      return first === undefined || last === undefined || texts.includes(undefined) ? [] : [{ label, path: last.path, before: first.before, after: last.after }];
    });
  }

  /**
   * What the program calls the changes of an answer that can be taken back. A file with a
   * change it kept no texts of is left out whole: half of it would be worse than none.
   */
  undoable(itemId: string): string[] {
    const list = this.items.find((item) => item.id === itemId);
    const whole = new Set(list?.kind === 'changes' ? list.files.filter((file) => file.canUndo === true).map((file) => file.label) : []);
    const steps = (this.changeSets.get(itemId) ?? []).filter((file) => whole.has(file.label)).flatMap((file) => file.items);
    return steps.flatMap((item) => {
      const diff = this.step(item)?.diff;
      return diff?.changeId === undefined || diff.undone === true ? [] : [diff.changeId];
    });
  }

  /** Marks the files of an answer whose changes were taken back. */
  undone(itemId: string, labels: ReadonlySet<string>): Change[] {
    const list = this.items.find((item) => item.id === itemId);
    if (list?.kind !== 'changes') {
      return [];
    }
    const steps = (this.changeSets.get(itemId) ?? []).filter((file) => labels.has(file.label)).flatMap((file) => file.items);
    const marked = steps.flatMap((item) => {
      const diff = this.step(item)?.diff;
      return diff === undefined ? [] : this.patch(item, { diff: { ...diff, undone: true } });
    });
    const files = list.files.map((file) => (labels.has(file.label) ? { ...file, undone: true, canUndo: false } : file));
    return [...marked, ...this.patch(itemId, { files })];
  }

  private remove(id: string): Change {
    this.items = this.items.filter((item) => item.id !== id);
    this.changeSets.delete(id);
    return { type: 'remove', id };
  }

  /** The request failed. `retry` says that the program can repeat it. */
  failed(why: string, retry: boolean, withoutImages = false): Change[] {
    const item: Item = {
      id: this.id(),
      kind: 'notice',
      severity: 'error',
      title: 'The request failed',
      text: why,
      ...(retry ? { retry } : {}),
      ...(retry && withoutImages ? { withoutImages } : {}),
    };
    return [this.append(item)];
  }

  /** The failed request is not to be repeated any more: the conversation goes on without it. */
  private pass(): Change[] {
    return this.items.flatMap((item) => (item.kind === 'notice' && item.retry === true ? this.patch(item.id, { retry: false }) : []));
  }

  /**
   * The failed request is repeated: what it had said goes, and with it the error. Steps that
   * were done stay, and what they changed is listed again at the end of the whole answer.
   */
  retried(): Change[] {
    const from = this.items.findLastIndex((item) => item.kind === 'user' || item.kind === 'tool' || item.kind === 'question');
    return this.items
      .slice(from + 1)
      .filter((item) => item.kind !== 'notice' || item.retry === true)
      .map((item) => this.remove(item.id));
  }

  /** Takes the last message of the user back out: the program refused it before anything was said. */
  unsent(): Change[] {
    const last = this.items.at(-1);
    return last?.kind === 'user' ? [this.remove(last.id)] : [];
  }

  /** The files this chat changed, as the user knows them, each once and the newest last. */
  changedFiles(): string[] {
    const changed = this.items.flatMap((item) => (item.kind === 'tool' && item.diff !== undefined && item.status === 'done' && item.diff.undone !== true ? [item.diff.label] : []));
    return [...new Set(changed.reverse())].reverse();
  }

  user(prompt: string, attached: readonly string[], pictures: readonly Picture[] = []): Change[] {
    const item: Item = { id: this.id(), kind: 'user', text: prompt, attached, ...(pictures.length === 0 ? {} : { pictures }) };
    return [...this.pass(), ...this.closeTurn(), this.append(item)];
  }

  /**
   * A message the running turn has read. It stands where the program said it was taken: what
   * comes before it was written without knowing it. The turn goes on, so nothing is closed.
   */
  between(prompt: string, attached: readonly string[], pictures: readonly Picture[] = []): Change[] {
    return [this.append({ id: this.id(), kind: 'user', text: prompt, attached, between: true, ...(pictures.length === 0 ? {} : { pictures }) })];
  }

  /** An image of a prompt in a chat that is opened again, or the note that it is gone. */
  private picture(content: Record<string, unknown>): Picture | undefined {
    const said = record(meta(content, 'image'));
    const data = text(content['data']);
    const mimeType = text(content['mimeType']);
    const here = content['type'] === 'image' && data !== undefined && mimeType !== undefined;
    if (!here && said['missing'] !== true) {
      return undefined;
    }
    // Two messages may show the same image, so the place in the chat is part of what names it.
    const id = `p${this.items.length}-${this.nextPicture++}-${text(said['id']) ?? ''}`.slice(0, 80);
    if (here) {
      this.pictures.put(id, mimeType, data);
    }
    const width = count(said['width']);
    const height = count(said['height']);
    const bytes = count(said['bytes']);
    return {
      id,
      name: text(said['name']) ?? 'Image',
      ...(width === undefined || width === 0 ? {} : { width }),
      ...(height === undefined || height === 0 ? {} : { height }),
      ...(bytes === undefined ? {} : { bytes }),
      ...(here ? {} : { missing: true }),
    };
  }

  /**
   * Lists the files the answer so far has changed, once: every change that was written,
   * a file that was changed twice as one entry. Nothing is listed for an answer that
   * changed nothing.
   */
  private closeTurn(): Change[] {
    // A message that was read in between began no turn: what was changed before it counts too.
    const from = this.items.findLastIndex((item) => (item.kind === 'user' && item.between !== true) || item.kind === 'changes');
    const files = new Map<string, ChangedFile>();
    const sets = new Map<string, FileSteps>();
    for (const item of this.items.slice(from + 1)) {
      if (item.kind !== 'tool' || item.diff === undefined || item.status !== 'done') {
        continue;
      }
      const { diff } = item;
      const known = files.get(diff.label);
      const sum = (a: number | undefined, b: number | undefined): { n?: number } =>
        a === undefined && b === undefined ? {} : { n: (a ?? 0) + (b ?? 0) };
      const additions = sum(known?.additions, diff.additions).n;
      const deletions = sum(known?.deletions, diff.deletions).n;
      const steps = sets.get(diff.label) ?? { label: diff.label, items: [] };
      steps.items.push(item.id);
      sets.set(diff.label, steps);
      const undone = diff.undone === true;
      const canUndo = diff.changeId !== undefined && !undone && (known === undefined || known.canUndo === true || known.undone === true);
      files.set(diff.label, {
        label: diff.label,
        itemId: item.id,
        canOpen: diff.canOpen && known?.canOpen !== false,
        ...(canUndo ? { canUndo } : {}),
        ...(undone ? { undone } : {}),
        ...(additions === undefined ? {} : { additions }),
        ...(deletions === undefined ? {} : { deletions }),
      });
    }
    if (files.size === 0) {
      return [];
    }
    const id = this.id();
    this.changeSets.set(id, [...sets.values()]);
    return [this.append({ id, kind: 'changes', files: [...files.values()] })];
  }

  notice(severity: 'info' | 'warning' | 'error', title: string, body: string): Change[] {
    return [this.append({ id: this.id(), kind: 'notice', severity, title, text: body })];
  }

  /** A file that went with a prompt, named the way the prompt named it: `src/a.ts:3-9`. */
  private attachment(link: Record<string, unknown>): string | undefined {
    const uri = text(link['uri']) ?? '';
    try {
      const address = new URL(uri);
      const lines = /^#L(\d+)(?:-L(\d+))?$/.exec(address.hash);
      const range = lines === null ? '' : lines[2] === undefined || lines[2] === lines[1] ? `:${lines[1]}` : `:${lines[1]}-${lines[2]}`;
      address.hash = '';
      return `${this.label(fileURLToPath(address))}${range}`;
    } catch {
      // Not a file of this machine: the name the program gave it, or nothing.
      return text(link['name']);
    }
  }

  /**
   * A piece of a prompt in a chat that is opened again: what was written, or a file that
   * went with it. Pieces under one id are one prompt.
   */
  private told(messageId: string | undefined, content: Record<string, unknown>): Change[] {
    const picture = this.picture(content);
    // The note that stands for an image that is gone is no text of the user.
    const written = content['type'] === 'text' && picture === undefined ? (text(content['text']) ?? '') : '';
    const file = content['type'] === 'resource_link' ? this.attachment(content) : undefined;
    if (written === '' && file === undefined && picture === undefined) {
      return [];
    }
    const known = this.items.find((item) => messageId !== undefined && item.id === this.prompts.get(messageId));
    const before = known?.kind === 'user' ? known : { text: '', attached: [] as readonly string[] };
    const pictures = [...((known?.kind === 'user' ? known.pictures : undefined) ?? []), ...(picture === undefined ? [] : [picture])];
    // Problems that went with the prompt are a mark again, as they were when it was sent,
    // and come after the files as they did then.
    const sent = withoutProblems(before.text + written);
    const marks = before.attached.filter((mark) => PROBLEMS_LABEL.test(mark));
    const files = before.attached.filter((mark) => !PROBLEMS_LABEL.test(mark));
    const now = {
      text: sent?.text ?? before.text + written,
      attached: [...files, ...(file === undefined ? [] : [file]), ...marks, ...(sent === undefined ? [] : [sent.label])],
      ...(pictures.length === 0 ? {} : { pictures }),
    };
    if (known?.kind === 'user') {
      return this.patch(known.id, now);
    }
    const closed = this.closeTurn();
    const id = this.id();
    if (messageId !== undefined) {
      this.prompts.set(messageId, id);
    }
    return [...closed, this.append({ id, kind: 'user', ...now })];
  }

  /** Adds streamed text to the last item if it is of that kind, or starts a new one. */
  private stream(kind: 'assistant' | 'thought', delta: string): Change[] {
    if (delta === '') {
      return [];
    }
    const last = this.items[this.items.length - 1];
    if (last?.kind === kind) {
      this.items[this.items.length - 1] = { ...last, text: last.text + delta };
      return [{ type: 'delta', id: last.id, text: delta }];
    }
    return [this.append({ id: this.id(), kind, text: delta })];
  }

  private tool(callId: string): Tool | undefined {
    const id = this.tools.get(callId);
    const item = this.items.find((candidate) => candidate.id === id);
    return item?.kind === 'tool' ? item : undefined;
  }

  /**
   * `known` is what an earlier message said of the same change. The one that ends a call
   * carries the texts again but not the counts, which must not go for that.
   */
  private summary(diff: FileDiff, input: unknown, known?: DiffSummary, change?: unknown): DiffSummary {
    const stats = record(input);
    const changeId = text(record(change)['id']);
    const additions = count(stats['additions']) ?? known?.additions;
    const deletions = count(stats['deletions']) ?? known?.deletions;
    return {
      // The program names a change by where it lands, relative to the project. That is the
      // name to show; the absolute path is only for an agent that names nothing else.
      label: text(stats['path']) ?? known?.label ?? this.label(diff.path),
      canOpen: true,
      ...(changeId === undefined ? {} : { changeId }),
      ...(additions === undefined ? {} : { additions }),
      ...(deletions === undefined ? {} : { deletions }),
    };
  }

  /**
   * What a saved chat kept of a change: where it was and how many lines, and a name to ask
   * for its texts by, if those were kept.
   */
  private kept(change: unknown): DiffSummary | undefined {
    const saved = record(change);
    const label = text(saved['path']);
    const additions = count(saved['additions']);
    const deletions = count(saved['deletions']);
    const changeId = text(saved['id']);
    if (label === undefined) {
      return undefined;
    }
    return {
      label,
      canOpen: changeId !== undefined,
      ...(changeId === undefined ? {} : { changeId }),
      ...(saved['undone'] === true ? { undone: true } : {}),
      ...(additions === undefined ? {} : { additions }),
      ...(deletions === undefined ? {} : { deletions }),
    };
  }

  /** Reads the fields a tool call and its updates share. */
  private toolFields(update: Record<string, unknown>, itemId: string): ItemPatch {
    const content = toolContent(update['content']);
    const status = STATUS[text(update['status']) ?? ''];
    const title = text(update['title']);
    const duration = count(meta(update, 'durationMs'));
    if (content.diff !== undefined) {
      this.diffs.set(itemId, content.diff);
    }
    // What the program wrote as plain text comes first. `content` holds the same for
    // editors that draw Markdown, with a fence around it, and is only the fallback.
    const raw = record(update['rawOutput']);
    const output = text(raw['output']);
    const summary = text(raw['summary']);
    // A program that names its output never has it read from `content`, empty or not.
    const written = [output, summary, output === undefined ? content.texts.join('\n') : ''].find((said) => said !== undefined && said !== '') ?? '';
    // A call of a chat that is opened again which never ended says only that.
    const cancelled = meta(update, 'cancelled') === true;
    const detail = cancelled ? '' : shortened(plain(written), status === 'done' || status === 'failed');
    const ended = written !== output || summary === undefined ? undefined : Array.from(summary).slice(0, MAX_NOTE_CHARS).join('');
    const note = cancelled ? 'cancelled' : ended;
    const before = this.items.find((candidate) => candidate.id === itemId);
    const known = before?.kind === 'tool' ? before.diff : undefined;
    const diff = content.diff === undefined ? this.kept(meta(update, 'change')) : this.summary(content.diff, update['rawInput'], known, meta(update, 'change'));
    const proposal = this.proposed(itemId, meta(update, 'proposal'));
    return {
      ...(proposal === undefined ? {} : { proposal }),
      ...(status === undefined ? {} : { status }),
      ...(title === undefined ? {} : { title }),
      ...(detail === '' ? {} : { detail }),
      ...(note === undefined ? {} : { note }),
      ...(diff === undefined ? {} : { diff }),
      ...(duration === undefined ? {} : { durationMs: duration }),
    };
  }

  /**
   * A suggestion of the model, as the program checked it. Only what names a change the
   * workbench knows and says what it is for is shown; the change itself stays here.
   */
  private proposed(itemId: string, value: unknown): Proposal | undefined {
    const said = record(value);
    const request = actionRequest(said['action']);
    const title = text(said['title'])?.trim() ?? '';
    if (request === undefined || title === '') {
      return undefined;
    }
    this.proposals.set(itemId, request);
    return { title, why: text(said['why'])?.trim() ?? '', label: text(record(said['action'])['label'])?.trim() || 'Apply' };
  }

  /** What the suggestion an item shows would do, as the program named it, for the workbench to preview. */
  proposal(itemId: string): ActionRequest | undefined {
    const item = this.items.find((candidate) => candidate.id === itemId);
    return item?.kind !== 'tool' || item.proposal === undefined ? undefined : this.proposals.get(itemId);
  }

  private startTool(callId: string, update: Record<string, unknown>): Change[] {
    const id = this.id();
    this.tools.set(callId, id);
    const item: Tool = {
      id,
      kind: 'tool',
      title: 'Tool call',
      toolKind: text(update['kind']) ?? 'other',
      status: 'running',
      detail: '',
      startedAt: this.now(),
      ...this.toolFields(update, id),
    };
    return [this.append(item)];
  }

  /** One `session/update` of the program. Kinds this view does not know are ignored. */
  update(value: unknown): Change[] {
    const update = record(value);
    switch (update['sessionUpdate']) {
      case 'user_message_chunk':
        return this.told(text(update['messageId']), record(update['content']));
      case 'agent_message_chunk':
        return this.stream('assistant', text(record(update['content'])['text']) ?? '');
      case 'agent_thought_chunk':
        return this.stream('thought', text(record(update['content'])['text']) ?? '');
      case 'tool_call':
      case 'tool_call_update': {
        const callId = text(update['toolCallId']);
        if (callId === undefined) {
          return [];
        }
        const known = this.tool(callId);
        if (this.questions.has(callId) || (known === undefined && update['name'] === ASK_TOOL)) {
          return this.asking(callId, update);
        }
        if (known === undefined) {
          return this.startTool(callId, update);
        }
        return this.patch(known.id, this.toolFields(update, known.id));
      }
      case 'notice': {
        const severity = update['severity'];
        return this.notice(
          severity === 'error' || severity === 'info' ? severity : 'warning',
          text(update['title']) ?? 'Notice',
          text(update['description']) ?? '',
        );
      }
      case 'compaction_update':
        return this.notice('info', 'History compacted', text(meta(update, 'detail')) ?? '');
      default:
        return [];
    }
  }

  /**
   * The program asks for an approval; it is shown on the tool call it belongs to. `mode` is
   * the permission mode of the chat. In `auto` a command is allowed for one time only: an
   * answer that would hold for the session is not offered, whatever the program lists.
   */
  approvalRequested(requestId: string, params: unknown, mode?: string, others: readonly SameFile[] = []): Change[] {
    const request = record(params);
    const call = record(request['toolCall']);
    const callId = text(call['toolCallId']) ?? `approval-${requestId}`;
    const changes: Change[] = [];
    let tool = this.tool(callId);
    if (tool === undefined) {
      changes.push(...this.startTool(callId, call));
      tool = this.tool(callId);
    }
    if (tool === undefined) {
      return changes;
    }
    const content = toolContent(call['content']);
    if (content.diff !== undefined) {
      this.diffs.set(tool.id, content.diff);
    }
    const unsaved = text(record(meta(call, 'unsaved'))['path']);
    const kind = unsaved === undefined ? approvalKind(call, content.diff !== undefined) : 'edit';
    const where = text(record(call['rawInput'])['cwd']);
    const auto = mode === 'auto';
    const approval: Approval = {
      requestId,
      kind,
      title: text(call['title']) ?? 'Approve this action?',
      // Of a file that is not saved, the reason says the same.
      body: content.diff === undefined && unsaved === undefined ? content.texts.join('\n') : '',
      reason: text(meta(call, 'reason')) ?? '',
      choices: permissionOptions(request['options'])
        .map((option) => ({
          id: option.id,
          label: unsaved !== undefined && option.kind === 'allow_once' ? 'Save and Continue' : option.name,
          role: role(option.kind),
        }))
        .filter((choice) => !(auto && kind === 'command' && choice.role === 'session')),
      ...(where === undefined || where === '' ? {} : { where }),
      ...(auto ? { auto } : {}),
      ...(unsaved === undefined ? {} : { unsaved }),
      ...(others.length === 0 ? {} : { others }),
    };
    const patch: ItemPatch = {
      status: 'waiting',
      approval,
      ...(content.diff === undefined ? {} : { diff: this.summary(content.diff, call['rawInput']) }),
    };
    return [...changes, ...this.patch(tool.id, patch)];
  }

  approvalResolved(requestId: string, outcome: ApprovalOutcome): Change[] {
    const tool = this.items.find(
      (item): item is Tool => item.kind === 'tool' && item.approval?.requestId === requestId,
    );
    if (tool?.approval === undefined || tool.approval.outcome !== undefined) {
      return [];
    }
    const allowed = outcome === 'allowed' || outcome === 'allowed-session';
    return this.patch(tool.id, {
      approval: { ...tool.approval, outcome },
      status: allowed ? 'running' : 'failed',
      // It runs from the answer on, not from the question.
      ...(allowed ? { startedAt: this.now() } : {}),
    });
  }

  /**
   * The call by which the model asks the user something. It is no step of its own: the
   * question is shown once, as a question, with the answer beside it. While the chat is
   * live the question itself arrives right behind the call, see `questionAsked`. A chat
   * that is opened again has only the call, which then says what was asked and answered.
   */
  private asking(callId: string, update: Record<string, unknown>): Change[] {
    const shown = this.questions.get(callId);
    const status = STATUS[text(update['status']) ?? ''];
    const over = status === 'done' || status === 'failed';
    if (shown !== undefined) {
      // Live, the answer was taken before the call ended. One that ended without one was not answered.
      const item = this.items.find((candidate) => candidate.id === shown);
      return over && item?.kind === 'question' && item.answer === undefined ? this.patch(shown, { answer: null }) : [];
    }
    this.questions.set(callId, undefined);
    if (!over) {
      return [];
    }
    const kept = record(meta(update, 'question'));
    const said = text(record(update['rawOutput'])['summary']) ?? '';
    // A chat saved by an older program kept only how the question and the answer begin.
    const title = text(update['title']) ?? '';
    const question = text(kept['question']) ?? (title.startsWith(ASK_TITLE) ? title.slice(ASK_TITLE.length) : title);
    const answer = 'question' in kept ? (text(kept['answer']) ?? null) : status === 'done' && said !== '' ? said : null;
    const id = this.id();
    this.questions.set(callId, id);
    return [this.append({ id, kind: 'question', requestId: '', question, options: [], freeText: false, answer })];
  }

  /**
   * Another chat asks to change a file. An approval that waits here for the same file says
   * so from now on: the program tells only the chat that asks later.
   */
  alsoAsked(path: string, other: SameFile): Change[] {
    return this.items.flatMap((item) => {
      const approval = item.kind === 'tool' ? item.approval : undefined;
      if (approval === undefined || approval.outcome !== undefined || this.diffs.get(item.id)?.path !== path) {
        return [];
      }
      const others = [...(approval.others ?? []).filter((known) => known.title !== other.title), other];
      return this.patch(item.id, { approval: { ...approval, others } });
    });
  }

  questionAsked(requestId: string, form: QuestionForm): Change[] {
    const id = this.id();
    if (form.call !== undefined) {
      this.questions.set(form.call, id);
    }
    return [
      this.append({
        id,
        kind: 'question',
        requestId,
        question: form.question,
        options: form.options,
        freeText: form.textField !== undefined,
      }),
    ];
  }

  questionResolved(requestId: string, answer: string | null): Change[] {
    const question = this.items.find(
      (item) => item.kind === 'question' && item.requestId === requestId,
    );
    if (question?.kind !== 'question' || question.answer !== undefined) {
      return [];
    }
    return this.patch(question.id, { answer });
  }

  /**
   * The turn is over. Whatever still looked like running or waiting did not finish, and an
   * approval nobody answered can no longer be given.
   */
  settle(): Change[] {
    const changes: Change[] = [];
    for (const item of [...this.items]) {
      if (item.kind === 'tool' && (item.status === 'running' || item.status === 'waiting')) {
        const open = item.approval !== undefined && item.approval.outcome === undefined;
        changes.push(
          ...this.patch(item.id, {
            status: 'failed',
            ...(open
              ? { approval: { ...item.approval, outcome: 'cancelled' as const } }
              : {}),
          }),
        );
      } else if (item.kind === 'question' && item.answer === undefined) {
        changes.push(...this.patch(item.id, { answer: null }));
      }
    }
    changes.push(...this.closeTurn());
    return changes;
  }

  /** Open approvals and questions, which a cancelled turn has to answer. */
  open(): { approvals: string[]; questions: string[] } {
    const approvals: string[] = [];
    const questions: string[] = [];
    for (const item of this.items) {
      if (item.kind === 'tool' && item.approval !== undefined && item.approval.outcome === undefined) {
        approvals.push(item.approval.requestId);
      } else if (item.kind === 'question' && item.answer === undefined) {
        questions.push(item.requestId);
      }
    }
    return { approvals, questions };
  }
}
