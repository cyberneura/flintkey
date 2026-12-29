<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { onMount } from 'svelte';
  import { Chat, PROVIDER_LABELS, type ChatSession, type Started } from '../lib/chat/chat.svelte';
  import ChatLog from '../lib/chat/ChatLog.svelte';
  import { isImeKey } from '../lib/keys';
  import { tooltip } from '../lib/tooltip';

  const chat = new Chat({
    reset: () => invoke('agent_reset'),
    start: (id: number, generation: number) => invoke<Started>('agent_start', { id, generation }),
    respond: (id: number, generation: number, conversation: number, prompt: string) =>
      invoke('agent_respond', { id, generation, conversation, prompt }),
    write: (id: number, line: string) => invoke('agent_write', { id, line }),
    stop: (id: number, generation: number) => invoke('agent_stop', { id, generation }),
  });

  const mac = navigator.userAgent.includes('Mac');
  let input = $state<HTMLTextAreaElement>();
  let log = $state<ReturnType<typeof ChatLog>>();
  let draft = $state('');
  let composing = false;

  const assistant = $derived(PROVIDER_LABELS[chat.provider]);
  const status = $derived(
    (chat.starting ? 'Starting…' : chat.busy ? 'Answering…' : chat.ready ? 'Ready' : 'Not connected') +
      (chat.usage ? ` · ${chat.usage}` : ''),
  );
  const sendKey = mac ? '⌘↵' : 'Ctrl+Enter';

  /** Takes the text of a quick chat that has begun, and starts the conversation with it. */
  async function opened() {
    // `open` drops the answer when the window was closed (or another quick chat began) while it was on its way.
    await chat.open(
      () => invoke<ChatSession>('chat_session'),
      () => {
        draft = '';
        log?.follow();
        input?.focus();
      },
    );
  }

  function submit() {
    if (!chat.send(draft)) return;
    draft = '';
    log?.follow();
  }

  function onKeydown(event: KeyboardEvent) {
    const primary = mac ? event.metaKey : event.ctrlKey;
    // The app has no menu bar of its own, so close the window with ⌘W / Ctrl+W here.
    if (primary && event.key.toLowerCase() === 'w') {
      event.preventDefault();
      getCurrentWindow().close();
    }
  }

  function onInputKeydown(event: KeyboardEvent) {
    // WebKit sends the Enter that commits IME composition with `isComposing: false`; keyCode tells.
    if (composing || isImeKey(event)) return;
    const primary = mac ? event.metaKey : event.ctrlKey;
    if (event.key === 'Enter' && primary && !event.shiftKey && !event.altKey) {
      event.preventDefault();
      if (!event.repeat) submit();
    }
  }

  onMount(() => {
    const listeners = [
      listen('chat-opened', opened),
      listen('chat-closed', () => chat.closed()),
      listen<{ id: number; line: string }>('agent_event', ({ payload }) => chat.line(payload.id, payload.line)),
      listen<{ id: number; text: string }>('agent_chunk', ({ payload }) => chat.chunk(payload.id, payload.text)),
      listen<{ id: number; line: string }>('agent_stderr', ({ payload }) => chat.stderr(payload.id, payload.line)),
      listen<{ id: number; code: number | null }>('agent_exit', ({ payload }) => chat.exit(payload.id, payload.code)),
    ];
    // A quick chat may have begun before this page listened.
    Promise.all(listeners).then(opened);
    return () => listeners.forEach((pending) => pending.then((stop) => stop()));
  });

  const buttonClass =
    'rounded-md border border-zinc-700 bg-zinc-800 px-2 py-1 text-sm leading-none text-zinc-200 hover:bg-zinc-700 disabled:opacity-50';
</script>

<svelte:window onkeydown={onKeydown} />

<div class="flex h-screen flex-col bg-zinc-900 text-sm text-zinc-100">
  <header class="flex shrink-0 items-center gap-2 border-b border-zinc-800 px-4 py-2">
    <div class="flex min-w-0 flex-1 flex-col">
      <div class="flex items-center gap-2">
        <span class="font-medium" data-annotate="chat-provider">{assistant}</span>
        {#if chat.model}
          <span class="rounded bg-zinc-800 px-1.5 font-mono text-xs text-zinc-400" data-annotate="chat-model"
            >{chat.model}</span
          >
        {/if}
        {#if chat.inherit}
          <span
            class="rounded bg-amber-500/20 px-1.5 text-xs text-amber-300"
            use:tooltip={'quick_chat.inherit is on: the CLI loads your own settings, skills, MCP servers and hooks'}
            >your CLI settings</span
          >
        {/if}
        {#if chat.provider === 'claude' && !chat.sandbox}
          <span
            class="rounded bg-amber-500/20 px-1.5 text-xs text-amber-300"
            data-annotate="chat-no-sandbox"
            use:tooltip={'quick_chat.sandbox is off: shell commands run outside the sandbox with your permissions'}
            >no sandbox</span
          >
        {/if}
      </div>
      <!-- fm only answers with text: it runs in no folder of the user's. -->
      {#if chat.provider !== 'fm'}
        <span class="truncate text-xs text-zinc-500" title={chat.cwd} data-annotate="chat-directory">{chat.cwd}</span>
      {/if}
    </div>
    <button
      type="button"
      data-annotate="button-chat-new"
      class={buttonClass}
      aria-label="New chat"
      use:tooltip={'New chat'}
      disabled={chat.starting || chat.cwd === ''}
      onclick={() => chat.restart()}
    >
      <i class="bi bi-pencil-square" aria-hidden="true"></i>
    </button>
    <button
      type="button"
      data-annotate="button-chat-close"
      class={buttonClass}
      aria-label="Close"
      use:tooltip={`Close (${mac ? '⌘W' : 'Ctrl+W'})`}
      onclick={() => getCurrentWindow().close()}
    >
      <i class="bi bi-x-lg" aria-hidden="true"></i>
    </button>
  </header>

  <ChatLog bind:this={log} {chat} {assistant} onOpenLink={(url) => invoke('open_link', { url })} />

  <form
    class="flex shrink-0 flex-col gap-1.5 border-t border-zinc-800 px-4 py-3"
    onsubmit={(event) => {
      event.preventDefault();
      submit();
    }}
  >
    <textarea
      bind:this={input}
      data-annotate="input-chat"
      aria-label="Message to the AI"
      class="resize-none rounded-lg border border-zinc-700 bg-zinc-800 px-3 py-2 outline-none placeholder:text-zinc-500 focus:border-amber-500/60"
      rows="3"
      placeholder="Message ({sendKey} to send)"
      bind:value={draft}
      onkeydown={onInputKeydown}
      oncompositionstart={() => (composing = true)}
      oncompositionend={() => (composing = false)}
    ></textarea>
    <div class="flex items-center gap-2 text-xs">
      <span class="min-w-0 flex-1 truncate text-zinc-500" role="status">{status}</span>
      <button
        type="button"
        data-annotate="button-chat-stop"
        class={buttonClass}
        aria-label="Stop"
        use:tooltip={'Stop the answer'}
        disabled={!chat.busy}
        onclick={() => chat.interrupt()}
      >
        <i class="bi bi-stop-fill" aria-hidden="true"></i>
      </button>
      <button
        type="submit"
        data-annotate="button-chat-send"
        class="rounded-md bg-amber-600 px-3 py-1 text-sm leading-none text-zinc-950 hover:bg-amber-500 disabled:opacity-50"
        aria-label="Send"
        use:tooltip={`Send (${sendKey})`}
        disabled={!chat.ready || chat.busy}
      >
        <i class="bi bi-send-fill" aria-hidden="true"></i>
      </button>
    </div>
  </form>
</div>
