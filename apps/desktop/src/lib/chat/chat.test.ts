import { describe, expect, it } from 'vitest';
import { Chat, type AgentIo, type ChatSession, type Provider, type Started } from './chat.svelte';

type Call =
  | { command: 'start'; id: number; agent: string; model: string; inherit: boolean }
  | { command: 'respond'; id: number; conversation: number; prompt: string }
  | { command: 'write'; id: number; payload: any }
  | { command: 'stop'; id: number; generation: number };

type Command = Call['command'] | 'reset';

/** Holds a call until it is let through. `fail` makes the call fail. */
function gate() {
  let open!: () => void;
  let fail!: (reason: string) => void;
  const opened = new Promise<void>((resolve, reject) => {
    open = resolve;
    fail = (reason) => reject(new Error(reason));
  });
  return { opened, open, fail };
}

/**
 * Stands in for the Rust side and remembers the calls. A gate put in `holds` holds the next call of that command until
 * it opens.
 */
function setup(failing: Partial<Record<Command, string>> = {}) {
  const calls: Call[] = [];
  const holds: Partial<Record<Command, Promise<void>>> = {};
  const generations: number[] = [];
  let resets = 0;
  /** What Rust reports it started. By default the settings the page was given; a test may change the settings. */
  const rust: { settings: Started | null } = { settings: null };
  const pass = async (command: Command) => {
    const hold = holds[command];
    delete holds[command];
    await hold;
    if (failing[command]) throw new Error(failing[command]);
  };
  const io: AgentIo = {
    reset: async () => {
      resets++;
      await pass('reset');
      return { highestId: 10, generation: 2 + resets };
    },
    start: async (id, generation) => {
      const started = rust.settings ?? { provider: chat.provider, model: chat.model, inherit: chat.inherit, sandbox: chat.sandbox };
      calls.push({ command: 'start', id, agent: started.provider, model: started.model, inherit: started.inherit });
      generations.push(generation);
      await pass('start');
      return started;
    },
    respond: async (id, generation, conversation, prompt) => {
      calls.push({ command: 'respond', id, conversation, prompt });
      generations.push(generation);
      await pass('respond');
    },
    write: async (id, line) => {
      calls.push({ command: 'write', id, payload: JSON.parse(line) });
      await pass('write');
    },
    stop: async (id, generation) => {
      calls.push({ command: 'stop', id, generation });
      await pass('stop');
    },
  };
  const chat = new Chat(io);
  const of = <C extends Call['command']>(command: C) =>
    calls.filter((call): call is Extract<Call, { command: C }> => call.command === command);
  return { chat, calls, of, holds, generations, rust };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

function session(provider: Provider, text: string | null = null, extra: Partial<ChatSession> = {}): ChatSession {
  return {
    text,
    provider,
    model: { claude: 'claude-sonnet-5-5', codex: 'gpt-6.2-sol', fm: 'system' }[provider],
    inherit: false,
    sandbox: true,
    directory: '/home/me/notes',
    ...extra,
  };
}

describe('Chat with Claude Code', () => {
  it('starts the process with the settings and sends the launcher text once it is ready', async () => {
    // Arrange
    const { chat, of, generations } = setup();

    // Act
    await chat.begin(session('claude', '  Summarize the notes  '));
    await settle();

    // Assert
    expect(of('start')).toEqual([
      { command: 'start', id: 11, agent: 'claude', model: 'claude-sonnet-5-5', inherit: false },
    ]);
    expect(generations).toEqual([3]);
    const [initialize, message] = of('write').map((call) => call.payload);
    expect(initialize).toMatchObject({ type: 'control_request', request: { subtype: 'initialize' } });
    expect(message).toEqual({ type: 'user', message: { role: 'user', content: 'Summarize the notes' } });
    expect(chat.items[0]).toEqual({ kind: 'user', text: 'Summarize the notes' });
    expect(chat.busy).toBe(true);
    expect(chat.cwd).toBe('/home/me/notes');
  });

  it('shows the streamed answer', async () => {
    // Arrange
    const { chat } = setup();
    await chat.begin(session('claude', 'Hello'));
    await settle();

    // Act
    const event = (payload: unknown) => chat.line(11, JSON.stringify(payload));
    event({ type: 'stream_event', event: { type: 'content_block_start', content_block: { type: 'text' } } });
    event({ type: 'stream_event', event: { type: 'content_block_delta', delta: { type: 'text_delta', text: 'Hi' } } });
    event({ type: 'assistant', message: { content: [{ type: 'text', text: 'Hi there' }] } });
    event({ type: 'result', subtype: 'success', result: 'Hi there', num_turns: 1, duration_ms: 1200 });

    // Assert
    expect(chat.busy).toBe(false);
    expect(chat.items.find((item) => item.kind === 'text')).toMatchObject({ text: 'Hi there', streaming: false });
  });

  it('answers a permission request once, even when the button is pressed twice', async () => {
    // Arrange
    const { chat, of } = setup();
    await chat.begin(session('claude'));
    await settle();
    chat.line(
      11,
      JSON.stringify({
        type: 'control_request',
        request_id: 'r1',
        request: { subtype: 'can_use_tool', tool_name: 'Bash', input: { command: 'touch a' } },
      }),
    );
    const item = chat.items.find((entry) => entry.kind === 'permission')!;

    // Act
    await Promise.all([chat.respondPermission(item, 'deny'), chat.respondPermission(item, 'allow')]);

    // Assert
    const responses = of('write').filter((call) => call.payload.type === 'control_response');
    expect(responses).toHaveLength(1);
    expect(responses[0].payload.response.response.behavior).toBe('deny');
  });

  it('starts only the latest quick chat when another begins while the first is waiting for Rust', async () => {
    // Arrange
    const { chat, of, holds } = setup();
    const reset = gate();
    holds.reset = reset.opened;
    const first = chat.begin(session('claude', 'first'));

    // Act
    const second = chat.begin(session('codex', 'second'));
    reset.open();
    await Promise.all([first, second]);
    await settle();

    // Assert: the first never starts; the second starts with the numbers of the last reset.
    expect(of('start').map((call) => [call.id, call.agent])).toEqual([[11, 'codex']]);
  });

  it('does not stop the next turn with a stop pressed during the previous one', async () => {
    // Arrange: stop while the turn waits for a permission, then, before denying it is written…
    const { chat, of, holds } = setup();
    await chat.begin(session('claude', 'first'));
    await settle();
    const event = (payload: unknown) => chat.line(11, JSON.stringify(payload));
    event({ type: 'control_request', request_id: 'r1', request: { subtype: 'can_use_tool', tool_name: 'Bash', input: {} } });
    const write = gate();
    holds.write = write.opened;
    const stopping = chat.interrupt();

    // Act: …the turn ends and the next message is sent. Then the write returns.
    event({ type: 'result', subtype: 'success', result: '', num_turns: 1 });
    chat.send('second');
    await settle();
    write.open();
    await stopping;

    // Assert
    const interrupts = of('write').filter((call) => call.payload.request?.subtype === 'interrupt');
    expect(interrupts).toEqual([]);
    expect(chat.busy).toBe(true);
  });

  it('hands writes to the process in the order they were made', async () => {
    // Arrange: the turn ends while the stop is on its way to Rust.
    const { chat, of, holds } = setup();
    await chat.begin(session('claude', 'first'));
    await settle();
    const write = gate();
    holds.write = write.opened;
    const stopping = chat.interrupt();
    await settle();
    chat.line(11, JSON.stringify({ type: 'result', subtype: 'success', result: '', num_turns: 1 }));

    // Act: send the next message before the stop has gone through.
    chat.send('second');
    await settle();
    const whileStopping = of('write').at(-1)!.payload;
    write.open();
    await stopping;
    await settle();

    // Assert: the next message goes after the stop (before it, the next answer would be stopped).
    expect(whileStopping.request?.subtype).toBe('interrupt');
    expect(of('write').at(-1)!.payload.message.content).toBe('second');
  });

  it('starts without the settings of the CLI unless they are asked for', async () => {
    const { chat, of } = setup();

    await chat.begin(session('claude', null));
    await chat.begin(session('claude', null, { inherit: true }));

    expect(of('start').map((call) => call.inherit)).toEqual([false, true]);
  });

  it('shows whether Claude Code was started without its sandbox, as Rust reports it', async () => {
    // Arrange: the page was shown the sandbox on, and the settings turned it off before the start.
    const { chat, rust } = setup();
    rust.settings = { provider: 'claude', model: 'claude-sonnet-5-5', inherit: false, sandbox: false };

    // Act
    await chat.begin(session('claude', null));
    await settle();

    // Assert
    expect(chat.sandbox).toBe(false);
  });

  it('reports the exit of the process and stops accepting messages', async () => {
    const { chat } = setup();
    await chat.begin(session('claude'));
    await settle();

    chat.exit(11, 127);

    expect(chat.ready).toBe(false);
    expect(chat.send('Hello')).toBe(false);
    expect(chat.items.at(-1)).toMatchObject({ kind: 'note', level: 'error' });
    expect(chat.items.at(-1)).toHaveProperty('text', expect.stringContaining('PATH'));
  });

  it('ignores output from the process of the previous conversation after a new chat', async () => {
    // Arrange
    const { chat, of } = setup();
    await chat.begin(session('claude'));
    await settle();

    // Act
    await chat.restart();
    await settle();
    chat.line(11, JSON.stringify({ type: 'assistant', message: { content: [{ type: 'text', text: 'old' }] } }));
    chat.exit(11, 0);

    // Assert: the stop carries the generation from the reset.
    expect(of('stop')).toEqual([{ command: 'stop', id: 11, generation: 3 }]);
    expect(of('start').map((call) => call.id)).toEqual([11, 12]);
    expect(chat.items.some((item) => item.kind === 'text')).toBe(false);
    expect(chat.ready).toBe(true);
  });

  it('forgets the conversation when the window is closed, and a new chat does nothing until the next quick chat', async () => {
    // Arrange
    const { chat, of } = setup();
    await chat.begin(session('claude'));
    await settle();

    // Act
    chat.closed();
    chat.line(11, JSON.stringify({ type: 'assistant', message: { content: [{ type: 'text', text: 'late' }] } }));
    await chat.restart();

    // Assert
    expect(chat.ready).toBe(false);
    expect(chat.items.some((item) => item.kind === 'text')).toBe(false);
    expect(of('start')).toHaveLength(1);
  });

  it('does not send the launcher text when the window is closed before the process is ready', async () => {
    // Arrange
    const { chat, of, holds } = setup();
    const start = gate();
    holds.start = start.opened;
    const beginning = chat.begin(session('claude', 'Hello'));
    await settle();

    // Act
    chat.closed();
    start.open();
    await beginning;
    await settle();

    // Assert
    expect(of('write')).toEqual([]);
    expect(of('stop').map((call) => call.id)).toEqual([11]);
  });

  it('shows the error when the process cannot be started', async () => {
    const { chat } = setup({ start: 'The chat folder /home/me/notes does not exist' });

    await chat.begin(session('claude', 'Hello'));

    expect(chat.ready).toBe(false);
    expect(chat.starting).toBe(false);
    expect(chat.items.at(-1)).toMatchObject({ kind: 'note', level: 'error' });
  });
});

describe('Chat lifecycle', () => {
  it('reads the output with the protocol of what Rust started, not what the page was shown', async () => {
    // Arrange: the settings changed to Codex after the window fetched them.
    const { chat, of, rust } = setup();
    rust.settings = { provider: 'codex', model: 'gpt-6.2-sol', inherit: false, sandbox: true };

    // Act
    await chat.begin(session('claude', 'Hello'));
    await settle();

    // Assert: Codex's initialize, not Claude Code's.
    expect(of('write')[0].payload.method).toBe('initialize');
    expect(chat.provider).toBe('codex');
    expect(chat.model).toBe('gpt-6.2-sol');
  });

  it('does not let a late New chat start a process over a newer quick chat', async () => {
    // Arrange: New chat waits for the stop of the first process…
    const { chat, of, holds } = setup();
    await chat.begin(session('claude', 'first'));
    await settle();
    const stop = gate();
    holds.stop = stop.opened;
    const restarting = chat.restart();
    await settle();

    // Act: …while another quick chat begins.
    const beginning = chat.begin(session('codex', 'second'));
    await settle();
    stop.open();
    await Promise.all([restarting, beginning]);
    await settle();

    // Assert: only the quick chat starts after the first process.
    expect(of('start').map((call) => [call.id, call.agent])).toEqual([
      [11, 'claude'],
      [12, 'codex'],
    ]);
  });

  it('drops the quick chat text that arrives after the window was closed', async () => {
    // Arrange
    const { chat, of } = setup();
    const fetched = gate();
    const opening = chat.open(async () => {
      await fetched.opened;
      return session('claude', 'Hello');
    });

    // Act
    chat.closed();
    fetched.open();
    const began = await opening;

    // Assert
    expect(began).toBe(false);
    expect(of('start')).toEqual([]);
  });

  it('opens a quick chat that is waiting, and nothing when there is none', async () => {
    const { chat, of } = setup();

    const none = await chat.open(async () => session('claude', null));
    const opened = await chat.open(async () => session('claude', 'Hello'));

    expect([none, opened]).toEqual([false, true]);
    expect(of('start')).toHaveLength(1);
  });
});

describe('Chat with Codex', () => {
  it('starts the thread in a read-only sandbox that it cannot ask to leave', async () => {
    // Arrange
    const { chat, of } = setup();
    await chat.begin(session('codex'));
    await settle();
    const initialize = of('write')[0].payload;

    // Act: after initialize, the MCP servers are checked, then thread/start is sent.
    chat.line(11, JSON.stringify({ id: initialize.id, result: {} }));
    await settle();
    const list = of('write').find((call) => call.payload.method === 'mcpServerStatus/list')!.payload;
    chat.line(11, JSON.stringify({ id: list.id, result: { data: [{ name: 'stopped', tools: {} }] } }));
    await settle();

    // Assert
    const start = of('write').find((call) => call.payload.method === 'thread/start')!.payload;
    expect(initialize.method).toBe('initialize');
    expect(initialize.params.clientInfo).toEqual({ name: 'flintkey', title: 'Flintkey', version: '0' });
    expect(start.params).toEqual({ sandbox: 'read-only', approvalPolicy: 'never', model: 'gpt-6.2-sol' });
  });

  it('does not start the thread while an MCP server that should have been stopped still offers tools', async () => {
    // Arrange: an MCP server turned off by the start arguments is still there with tools.
    const { chat, of } = setup();
    await chat.begin(session('codex', 'Hello'));
    await settle();
    chat.line(11, JSON.stringify({ id: of('write')[0].payload.id, result: {} }));
    await settle();
    const list = of('write').find((call) => call.payload.method === 'mcpServerStatus/list')!.payload;

    // Act
    chat.line(
      11,
      JSON.stringify({
        id: list.id,
        result: { data: [{ name: 'stopped', tools: {} }, { name: 'node_repl', tools: { js: {} } }] },
      }),
    );
    await settle();

    // Assert
    expect(of('write').some((call) => call.payload.method === 'thread/start')).toBe(false);
    expect(chat.ready).toBe(false);
    expect(chat.items.at(-1)).toMatchObject({ kind: 'note', level: 'error' });
    expect(chat.items.at(-1)).toHaveProperty('text', expect.stringContaining('quick_chat.inherit'));
  });

  it('starts the thread without that check when the user settings were asked for', async () => {
    const { chat, of } = setup();
    await chat.begin(session('codex', null, { inherit: true }));
    await settle();

    chat.line(11, JSON.stringify({ id: of('write')[0].payload.id, result: {} }));
    await settle();

    expect(of('write').some((call) => call.payload.method === 'mcpServerStatus/list')).toBe(false);
    expect(of('write').some((call) => call.payload.method === 'thread/start')).toBe(true);
    expect(of('start')[0].inherit).toBe(true);
  });

  it('retires an unanswered approval when the process is restarted, so it cannot answer a reused request id', async () => {
    // Arrange: a turn waiting for a command approval ends interrupted, and Codex is started again.
    const { chat, of } = setup();
    await chat.begin(session('codex'));
    await settle();
    const event = (id: number, payload: unknown) => chat.line(id, JSON.stringify(payload));
    const answer = (id: number, method: string, result: unknown) =>
      event(id, {
        id: of('write')
          .reverse()
          .find((call) => call.id === id && call.payload.method === method)!.payload.id,
        result,
      });
    answer(11, 'initialize', {});
    await settle();
    answer(11, 'mcpServerStatus/list', { data: [] });
    await settle();
    answer(11, 'thread/start', { thread: { id: 'thread-1' } });
    chat.send('Run it');
    await settle();
    answer(11, 'turn/start', { turn: { id: 'turn-1' } });
    event(11, { method: 'item/started', params: { item: { type: 'commandExecution', id: 'c1', command: 'sleep 60' } } });
    event(11, { id: 0, method: 'item/commandExecution/requestApproval', params: { itemId: 'c1', command: 'rm a' } });
    const card = chat.items.find((item) => item.kind === 'permission')!;

    // Act: a command left in an interrupted turn makes the engine restart the process. Then the old card is pressed.
    event(11, { method: 'turn/completed', params: { turn: { status: 'interrupted' } } });
    await settle();
    await chat.respondPermission(card, 'allow');

    // Assert: nothing answers the new process (12).
    expect(of('start').map((call) => call.id)).toEqual([11, 12]);
    expect(card).toMatchObject({ decision: 'deny' });
    expect(of('write').filter((call) => call.id === 12 && 'result' in call.payload)).toEqual([]);
    expect(of('write').find((call) => call.id === 12 && call.payload.method === 'initialize')).toBeDefined();
  });
});

describe('Chat with fm', () => {
  it('starts no process for the conversation and one per message', async () => {
    // Arrange
    const { chat, of } = setup();

    // Act
    await chat.begin(session('fm', 'What is a flint?'));
    await settle();

    // Assert: the conversation takes id 11 without a process; the message is process 12 of conversation 11.
    expect(of('start')).toEqual([{ command: 'start', id: 11, agent: 'fm', model: 'system', inherit: false }]);
    expect(of('respond')).toEqual([{ command: 'respond', id: 12, conversation: 11, prompt: 'What is a flint?' }]);
    expect(of('write')).toEqual([]);
    expect(chat.items).toEqual([
      { kind: 'note', text: 'Apple Foundation Models · runs on this Mac, without tools', level: 'info' },
      { kind: 'user', text: 'What is a flint?' },
    ]);
    expect(chat.busy).toBe(true);
  });

  it('shows the answer as it arrives and is ready for the next message when fm ends', async () => {
    // Arrange
    const { chat, of } = setup();
    await chat.begin(session('fm', 'Hello'));
    await settle();

    // Act
    chat.chunk(12, 'A flint is ');
    chat.chunk(12, 'a stone.\n');
    // Output of a process that is not this turn's is dropped.
    chat.chunk(99, 'stray');
    chat.exit(12, 0);
    const sent = chat.send('And a key?');
    await settle();

    // Assert
    expect(chat.items.find((item) => item.kind === 'text')).toEqual({
      kind: 'text',
      text: 'A flint is a stone.',
      streaming: false,
    });
    expect(chat.items.some((item) => item.kind === 'note' && item.level === 'error')).toBe(false);
    expect(sent).toBe(true);
    expect(of('respond').map((call) => [call.id, call.conversation, call.prompt])).toEqual([
      [12, 11, 'Hello'],
      [13, 11, 'And a key?'],
    ]);
  });

  it('reports a failed answer in its own words, after what fm wrote', async () => {
    // Arrange
    const { chat } = setup();
    await chat.begin(session('fm', 'Hello'));
    await settle();

    // Act
    chat.stderr(12, 'The model is not available');
    chat.exit(12, 1);

    // Assert
    const errors = chat.items.filter((item) => item.kind === 'note' && item.level === 'error');
    expect(errors.map((item) => (item.kind === 'note' ? item.text : ''))).toEqual([
      'The model is not available',
      'fm failed (exit code 1).',
    ]);
    expect(chat.busy).toBe(false);
    expect(chat.ready).toBe(true);
  });

  it('shows why a message could not be sent and can send again', async () => {
    // Arrange
    const { chat, of } = setup({ respond: '/usr/bin/fm was not found' });

    // Act
    await chat.begin(session('fm', 'Hello'));
    await settle();

    // Assert
    expect(chat.items.at(-1)).toEqual({ kind: 'note', text: 'Error: /usr/bin/fm was not found', level: 'error' });
    expect(chat.busy).toBe(false);
    expect(of('respond')).toHaveLength(1);
  });

  it('stops the process of the answer on Stop, and drops what arrives afterwards', async () => {
    // Arrange
    const { chat, of } = setup();
    await chat.begin(session('fm', 'Hello'));
    await settle();
    chat.chunk(12, 'A fli');

    // Act
    await chat.interrupt();
    chat.chunk(12, 'nt');
    chat.exit(12, null);

    // Assert
    expect(of('stop')).toEqual([{ command: 'stop', id: 12, generation: 3 }]);
    expect(chat.items.find((item) => item.kind === 'text')).toMatchObject({ text: 'A fli', streaming: false });
    expect(chat.busy).toBe(false);
    expect(chat.items.some((item) => item.kind === 'note' && item.text.startsWith('fm failed'))).toBe(false);
  });

  it('New chat stops the answer and starts another conversation', async () => {
    // Arrange
    const { chat, of } = setup();
    await chat.begin(session('fm', 'Hello'));
    await settle();

    // Act
    await chat.restart();
    chat.chunk(12, 'late');
    chat.send('Again');
    await settle();

    // Assert: both the conversation's number and the running answer are stopped; the new conversation is 13.
    expect(of('stop').map((call) => call.id)).toEqual([11, 12]);
    expect(of('start').map((call) => call.id)).toEqual([11, 13]);
    expect(of('respond').at(-1)).toEqual({ command: 'respond', id: 14, conversation: 13, prompt: 'Again' });
    expect(chat.items.some((item) => item.kind === 'text')).toBe(false);
  });
});
