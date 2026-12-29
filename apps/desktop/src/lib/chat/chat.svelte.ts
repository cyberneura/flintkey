// The quick chat's conversation: starting and stopping the AI's process, sending, and answering permissions and
// questions. The window (ChatWindow.svelte) shows this state and calls these operations. Ported from Kayoiji's text
// pad chat (Cyberneura, MIT).
import { createProtocol, type Provider } from './agents';
import { createFmProtocol, type FmProtocol } from '$ai-chat/fm.ts';
import type {
  ChatHost,
  ChatProtocol,
  Item,
  PermissionDecision,
  PermissionItem,
  QuestionItem,
} from '$ai-chat/types.ts';

export type { Provider };

export const PROVIDER_LABELS: Record<Provider, string> = {
  claude: 'Claude Code',
  codex: 'Codex',
  fm: 'Apple Foundation Models',
};

/** What `chat_session` returns: the settings of `quick_chat`, and the text of a quick chat that has just begun. */
export interface ChatSession {
  text: string | null;
  provider: Provider;
  model: string;
  inherit: boolean;
  /** Whether Claude Code runs its commands in its sandbox (`quick_chat.sandbox`). */
  sandbox: boolean;
  /** The folder the agent runs in. */
  directory: string;
}

/** What a process was started with: Rust takes it from the settings as they are when it starts. */
export interface Started {
  provider: Provider;
  model: string;
  inherit: boolean;
  /** False only for Claude Code started without its sandbox. */
  sandbox: boolean;
}

/** The Rust `agent_*` commands. Replaced in tests. */
export interface AgentIo {
  /** Stops every process and returns the numbers to continue from. */
  reset(): Promise<{ highestId: number; generation: number }>;
  /**
   * Starts the CLI as the settings say; the page does not choose the CLI, the model or `inherit`. For fm no process
   * starts: `id` numbers the conversation, and each message starts a process with [`respond`].
   */
  start(id: number, generation: number): Promise<Started>;
  /** Sends one message of fm conversation `conversation`, as process `id`. The answer arrives as chunks, then an exit. */
  respond(id: number, generation: number, conversation: number, prompt: string): Promise<void>;
  write(id: number, line: string): Promise<void>;
  stop(id: number, generation: number): Promise<void>;
}

// Codex runs in its read-only sandbox, and with approval `never` it cannot ask to leave it: a command approved in the
// window would run outside the sandbox. Do not loosen this.
const CODEX_THREAD = { sandbox: 'read-only', approvalPolicy: 'never' };

export class Chat {
  provider = $state<Provider>('claude');
  /** Empty leaves the model to the CLI. */
  model = $state('');
  /**
   * Whether Claude Code and Codex load the user's own settings (MCP servers, hooks, approval rules, skills). Those
   * run outside the sandbox.
   */
  inherit = $state(false);
  /**
   * Whether Claude Code runs its commands in its sandbox. Only shown; the page cannot change it: Rust reads it from
   * the settings when it starts the CLI. Codex is always in its read-only sandbox.
   */
  sandbox = $state(true);
  /** The folder the agent runs in. */
  cwd = $state('');
  items = $state<Item[]>([]);
  /** A message can be sent. */
  ready = $state(false);
  /** An answer is being written. */
  busy = $state(false);
  starting = $state(false);
  /** Usage limits (e.g. "5h 25% · 7d 43%"). */
  usage = $state('');
  /** Moves on whenever the conversation grows; the scroll to the end follows it. */
  revision = $state(0);

  private readonly io: AgentIo;
  private generation = 0;
  private nextId = 0;
  /** Whether the numbers from Rust are current (a closed window or a new quick chat resets them). */
  private initialized = false;
  /** Numbers each [`begin`], so only the latest one starts a process. */
  private begins = 0;
  /** Times a message was sent. Ties a stop to the turn it was pressed in. */
  private turns = 0;
  /** The id of the current process. For fm, which has a process per message, the number of the conversation. */
  private conversation: number | null = null;
  /** The id of the fm process that is answering. */
  private turn: number | null = null;
  /** Ends the current fm turn (set while the chat runs fm). */
  private fmExit: ((code: number | null) => void) | null = null;
  private fm: FmProtocol | null = null;
  /** The conversation was stopped. Output arriving after that is dropped. */
  private stopped = false;
  private protocol: ChatProtocol | null = null;
  private sessionId: string | null = null;
  /** The first message, sent once the process can take it. */
  private pending: string | null = null;

  constructor(io: AgentIo) {
    this.io = io;
  }

  /**
   * Fetches what the app holds for a quick chat that has just begun, and begins it. A fetch overtaken by a close or by
   * another quick chat is dropped. True when a conversation began.
   */
  async open(fetch: () => Promise<ChatSession>, beginning: () => void = () => {}): Promise<boolean> {
    const token = this.begins;
    let session: ChatSession;
    try {
      session = await fetch();
    } catch {
      // Quick chat was turned off meanwhile; nothing to start.
      return false;
    }
    if (token !== this.begins || session.text === null) return false;
    beginning();
    await this.begin(session);
    return true;
  }

  /**
   * Starts a new conversation with `session`'s settings, and sends its text as the first message once the process is
   * ready. Whatever ran before is stopped (by Rust's reset).
   */
  async begin(session: ChatSession): Promise<void> {
    const token = ++this.begins;
    this.halt();
    this.provider = session.provider;
    this.model = session.model;
    this.inherit = session.inherit;
    this.sandbox = session.sandbox;
    this.cwd = session.directory;
    this.items = [];
    this.usage = '';
    this.sessionId = null;
    this.pending = session.text?.trim() || null;
    this.starting = true;
    try {
      const reset = await this.io.reset();
      if (token !== this.begins) return;
      this.nextId = Math.max(this.nextId, reset.highestId);
      this.generation = reset.generation;
      this.initialized = true;
    } catch (cause) {
      if (token !== this.begins) return;
      this.starting = false;
      this.note(String(cause), true);
      return;
    }
    await this.launch(null);
  }

  /** The window was closed and Rust stopped the process. The next conversation starts with [`begin`]. */
  closed(): void {
    this.begins++;
    this.halt();
    this.initialized = false;
    this.starting = false;
    this.pending = null;
  }

  /** Throws the conversation away and starts again. With `resume`, restarts only the process, continuing that session. */
  async restart(resume: string | null = null): Promise<void> {
    if (this.starting || !this.initialized) return;
    this.starting = true;
    // A quick chat that begins (or a close) while this waits takes over; this must not start a second process.
    const token = this.begins;
    // An fm conversation's number is not a process; stopping an id that is not running does nothing.
    const running = [this.conversation, this.turn].filter((id): id is number => id !== null);
    this.halt();
    try {
      for (const id of running) await this.io.stop(id, this.generation);
    } catch (cause) {
      if (token !== this.begins) return;
      this.starting = false;
      this.note(String(cause), true);
      return;
    }
    if (token !== this.begins) return;
    if (!resume) {
      this.items = [];
      this.usage = '';
      this.sessionId = null;
      this.pending = null;
    }
    // When the conversation stays on the screen, unanswered permissions and questions are retired: the new process
    // numbers its requests from the start again, so a leftover card would answer another request with the same number.
    for (const item of this.items) {
      if (item.kind === 'permission' && !item.decision) item.decision = 'deny';
      if (item.kind === 'question' && !item.decision) item.decision = 'declined';
    }
    await this.launch(resume);
  }

  /** Sends a message. True when accepted; the answer arrives in `items`. */
  send(text: string): boolean {
    const request = text.trim();
    if (!request || !this.ready || this.busy || !this.protocol) return false;
    this.items.push({ kind: 'user', text: request });
    this.busy = true;
    this.turns++;
    this.revision++;
    void this.protocol.send(request);
    return true;
  }

  async interrupt(): Promise<void> {
    const protocol = this.protocol;
    const turn = this.turns;
    // A turn that ended (and a next one that began) while waiting is not stopped.
    const live = () => !this.stopped && this.protocol === protocol && this.turns === turn && this.busy;
    if (!protocol || !live()) return;
    // Permissions and questions waiting for an answer are declined first.
    for (const item of this.items) {
      if (!live()) return;
      if (item.kind === 'permission' && !item.decision) await this.respondPermission(item, 'deny');
      if (item.kind === 'question' && !item.decision) await this.answerQuestion(item, null);
    }
    if (!live()) return;
    const interrupted = await protocol.interrupt();
    if (live() && !interrupted) this.note('Could not stop the answer. Use New chat to end the AI.', true);
  }

  async respondPermission(item: PermissionItem, decision: PermissionDecision): Promise<void> {
    if (this.stopped || !this.protocol || !this.items.includes(item) || item.decision) return;
    const protocol = this.protocol;
    // Decided before sending, so pressing twice sends once. When sending fails, the engine clears it again.
    item.decision = decision;
    await protocol.respondPermission(item, decision);
    // Restarted while sending: the engine reports a failure and clears the decision. The card belongs to the previous
    // process, so it must not stay pressable (it would answer another request of the new process with the same number).
    if (this.protocol !== protocol && !item.decision) item.decision = 'deny';
  }

  /** Answers a question. `answers` maps each question to its answer; null declines. */
  async answerQuestion(item: QuestionItem, answers: Record<string, string> | null): Promise<void> {
    if (this.stopped || !this.protocol?.answerQuestion || !this.items.includes(item) || item.decision) return;
    const protocol = this.protocol;
    item.decision = answers ? 'answered' : 'declined';
    item.answers = answers ?? {};
    await protocol.answerQuestion?.(item, answers);
    if (this.protocol !== protocol && !item.decision) item.decision = 'declined';
  }

  /**
   * Whether to show the thinking indicator: only while answering, and only for items after the last user message (an
   * item left open by a process that ended must not keep moving).
   */
  thinking(item: Item): boolean {
    if (item.kind !== 'thinking' || !item.streaming || !this.busy) return false;
    for (let index = this.items.length - 1; index >= 0; index--) {
      if (this.items[index] === item) return true;
      if (this.items[index].kind === 'user') return false;
    }
    return false;
  }

  /** A line Claude Code or Codex wrote to standard output. */
  line(id: number, line: string): void {
    if (id !== this.conversation || this.stopped) return;
    try {
      this.protocol?.handleMessage(JSON.parse(line));
    } catch (cause) {
      this.note(`Could not read the AI's output: ${cause}`, true);
    }
    this.revision++;
  }

  /** More of the answer fm wrote to standard output. */
  chunk(id: number, text: string): void {
    if (id !== this.turn || this.stopped) return;
    this.fm?.handleChunk(text);
    this.revision++;
  }

  stderr(id: number, line: string): void {
    if ((id === this.conversation || id === this.turn) && !this.stopped) this.note(line, true);
  }

  exit(id: number, code: number | null): void {
    if (id === this.turn && !this.stopped) {
      this.turn = null;
      this.fmExit?.(code);
      return;
    }
    if (id !== this.conversation || this.stopped) return;
    this.ready = false;
    this.busy = false;
    this.stopped = true;
    // 127: the login shell did not find the command.
    const missing =
      code === 127 ? ` Is ${PROVIDER_LABELS[this.provider]} installed and on your login shell's PATH, and signed in?` : '';
    this.note(`The AI exited (exit code ${code ?? 'unknown'}).${missing} Use New chat to start again.`, true);
  }

  /** Marks the current process as gone, so its late output and calls change nothing. */
  private halt(): void {
    this.stopped = true;
    this.ready = false;
    this.busy = false;
    this.conversation = null;
    this.turn = null;
    this.protocol = null;
    this.fm = null;
    this.fmExit = null;
  }

  private note(text: string, error = false): void {
    this.items.push({ kind: 'note', text, level: error ? 'error' : 'info' });
    this.revision++;
  }

  private async launch(resume: string | null): Promise<void> {
    this.starting = true;
    this.ready = false;
    this.stopped = false;
    const id = ++this.nextId;
    this.conversation = id;
    // A restarted process has another id. Late calls for an earlier process must not change the current state.
    const live = () => this.conversation === id && !this.stopped;
    const chat = this;
    // The engine's own notes are dropped while this is set, where the page writes its own instead.
    let muted = false;
    // Writes reach Rust one at a time, in the order asked. Handed over together, they can arrive reordered (the next
    // message before a stop, for instance).
    let writing: Promise<unknown> = Promise.resolve();
    const write = async (payload: unknown): Promise<boolean> => {
      if (!live()) return false;
      try {
        await this.io.write(id, JSON.stringify(payload));
        return live();
      } catch (cause) {
        if (live()) {
          this.ready = false;
          this.busy = false;
          this.note(String(cause), true);
        }
        return false;
      }
    };
    const host: ChatHost = {
      // The engine looks items up here again after waiting. An earlier conversation's host sees none of this one's.
      get items() {
        return live() ? chat.items : [];
      },
      push: (item) => {
        if (!live()) return;
        this.items.push(item);
        this.revision++;
      },
      note: (text, level) => {
        if (live() && !muted) this.note(text, level === 'error');
      },
      scrollToBottom: () => {
        this.revision++;
      },
      write: (payload) => {
        const written = writing.then(() => write(payload));
        writing = written;
        return written;
      },
      setBusy: (busy) => {
        if (!live()) return;
        this.busy = busy;
        this.revision++;
      },
      setReady: (ready) => {
        if (!live()) return;
        this.ready = ready;
        // The text typed in the launcher goes as soon as the process takes messages.
        if (ready && this.pending !== null) {
          const text = this.pending;
          this.pending = null;
          this.send(text);
        }
      },
      setSession: (session) => {
        if (!live()) return;
        this.sessionId = session?.sessionId || null;
        if (session && !muted) this.note([session.model, session.detail].filter(Boolean).join(' · '));
      },
      setUsage: (usage) => {
        if (live()) this.usage = usage ?? '';
      },
      setWorkingDirectory: (cwd) => {
        if (live()) this.cwd = cwd;
      },
      setCommands: () => {},
      setModels: () => {},
      clear: () => {
        if (live()) this.items = [];
      },
      restart: (message) => {
        if (!live()) return;
        this.note(message);
        void this.restart(this.sessionId);
      },
      interruptFailed: (message) => {
        if (live()) this.note(message, true);
      },
    };

    try {
      const started = await this.io.start(id, this.generation);
      if (!live()) {
        await this.io.stop(id, this.generation);
        return;
      }
      // The protocol follows what Rust started, which may differ from what the page was shown if the settings
      // changed in between. Output cannot arrive before this: the CLI waits for the first line written.
      this.provider = started.provider;
      this.model = started.model;
      this.inherit = started.inherit;
      this.sandbox = started.sandbox;
      if (started.provider === 'fm') {
        const fm = createFmProtocol(host, {
          respond: async (prompt) => {
            const turn = ++this.nextId;
            this.turn = turn;
            try {
              await this.io.respond(turn, this.generation, id, prompt);
              return live();
            } catch (cause) {
              // Stopped while it was starting: Rust refuses the start, which is not an error to show.
              if (live() && this.turn === turn) {
                this.turn = null;
                this.note(String(cause), true);
              }
              return false;
            }
          },
          stop: async () => {
            const turn = this.turn;
            this.turn = null;
            if (turn !== null) await this.io.stop(turn, this.generation);
          },
        });
        this.fm = fm;
        this.protocol = fm;
        // The engine words these two for another app; this one says them itself.
        this.fmExit = (code) => {
          muted = true;
          fm.handleExit(code);
          muted = false;
          if (code !== 0 && live()) this.note(`fm failed (exit code ${code ?? 'unknown'}).`, true);
          this.revision++;
        };
        this.note('Apple Foundation Models · runs on this Mac, without tools');
        muted = true;
        fm.start();
        muted = false;
        return;
      }
      const protocol = createProtocol(started.provider, host, {
        resume,
        // After a restart the conversation is still on the screen.
        replayHistory: false,
        // Rust enforces these too (`checked_line` in agent.rs); sent so the thread is started as intended.
        threadParams: { ...CODEX_THREAD, ...(started.model ? { model: started.model } : {}) },
        // Without the user's settings, MCP servers were turned off at start; do not talk while one is left on.
        requireNoMcpTools: !started.inherit,
        readClaudeSessions: async () => '',
      });
      this.protocol = protocol;
      protocol.start();
    } catch (cause) {
      if (live()) this.note(String(cause), true);
    } finally {
      if (this.conversation === id) this.starting = false;
    }
  }
}
