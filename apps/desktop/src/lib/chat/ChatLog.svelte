<script lang="ts">
  import { handleCopyClick } from '$ai-chat/copy.ts';
  import { isExternalLink, LINK_ATTRIBUTE, renderMarkdown } from '$ai-chat/markdown.ts';
  import { shouldFollowBottom, type ScrollMetrics } from '$ai-chat/scroll.ts';
  import type { Chat } from './chat.svelte';
  import ChatQuestion from './ChatQuestion.svelte';
  import { buttonTitles } from '../tooltip';

  let {
    chat,
    assistant,
    onOpenLink,
  }: {
    chat: Chat;
    /** The name put on the AI's messages. */
    assistant: string;
    onOpenLink: (url: string) => void;
  } = $props();

  let log = $state<HTMLElement>();
  // Whether new output scrolls to the end (scroll.ts): stops when the user scrolls up, resumes at the end.
  let following = true;
  let last: ScrollMetrics = { scrollTop: 0, scrollHeight: 0, clientHeight: 0 };

  function metrics(): ScrollMetrics {
    return { scrollTop: log?.scrollTop ?? 0, scrollHeight: log?.scrollHeight ?? 0, clientHeight: log?.clientHeight ?? 0 };
  }

  function scrolled() {
    const now = metrics();
    following = shouldFollowBottom(following, last, now);
    last = now;
  }

  /** After the user sends a message, go back to the end even when scrolled up. */
  export function follow() {
    following = true;
  }

  $effect(() => {
    void chat.revision;
    if (!log || !following) return;
    log.scrollTop = log.scrollHeight;
    // Scroll events are batched per frame. Remember where it went, so a scroll up in the same frame is not missed.
    last = metrics();
  });

  function clicked(event: MouseEvent) {
    if (handleCopyClick(event)) return;
    const href = (event.target as Element).closest(`[${LINK_ATTRIBUTE}]`)?.getAttribute(LINK_ATTRIBUTE);
    if (href && isExternalLink(href)) {
      event.preventDefault();
      onOpenLink(href);
    }
  }
</script>

<!-- The click handler catches the buttons and links inside the Markdown in one place. With the keyboard, the buttons themselves are pressed. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div
  bind:this={log}
  class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-3 select-text"
  aria-label="Conversation"
  data-annotate="chat-log"
  onscroll={scrolled}
  onclick={clicked}
  use:buttonTitles
>
  {#each chat.items as item, index (index)}
    {#if item.kind === 'user'}
      <article class="flex flex-col gap-0.5" data-annotate="chat-item-user">
        <span class="text-xs text-zinc-500">You</span>
        <p class="rounded-lg bg-amber-500/15 px-3 py-1.5 whitespace-pre-wrap">{item.text}</p>
      </article>
    {:else if item.kind === 'text'}
      <article class="flex flex-col gap-0.5" data-annotate="chat-item-text">
        <span class="text-xs text-zinc-500">{assistant}</span>
        <div class="chat-markdown">{@html renderMarkdown(item.text)}</div>
      </article>
    {:else if item.kind === 'thinking'}
      {#if chat.thinking(item)}
        <p class="chat-thinking text-zinc-500" role="status">Thinking…</p>
      {/if}
    {:else if item.kind === 'tool_use'}
      <details class="rounded-lg border border-zinc-700 px-2 py-1 text-xs" data-annotate="chat-item-tool">
        <summary class={item.isError ? 'text-red-400' : 'text-zinc-300'}>
          {item.name}{item.isError ? ' · failed' : item.result === null ? ' · running' : ''}
        </summary>
        <pre class="overflow-x-auto whitespace-pre-wrap">{JSON.stringify(item.input, null, 2)}
{item.result ?? ''}</pre>
      </details>
    {:else if item.kind === 'permission'}
      <article class="flex flex-col gap-1 rounded-lg border border-amber-500/60 p-2" data-annotate="chat-item-permission">
        <strong>Permission: {item.toolName}</strong>
        {#if item.description}<p class="whitespace-pre-wrap">{item.description}</p>{/if}
        <pre class="overflow-x-auto text-xs whitespace-pre-wrap">{JSON.stringify(item.input, null, 2)}</pre>
        {#if item.decision}
          <p class="text-zinc-500">{item.decision === 'allow' ? 'Allowed' : 'Denied'}</p>
        {:else}
          <div class="flex gap-2">
            <button
              type="button"
              data-annotate="button-chat-permission-allow"
              class="flex items-center gap-1 rounded bg-amber-600 px-3 py-0.5 text-zinc-950 hover:bg-amber-500"
              onclick={() => chat.respondPermission(item, 'allow')}
            >
              <i class="bi bi-check-lg" aria-hidden="true"></i>
              Allow
            </button>
            <button
              type="button"
              data-annotate="button-chat-permission-deny"
              class="flex items-center gap-1 rounded border border-zinc-600 bg-zinc-800 px-3 py-0.5 hover:bg-zinc-700"
              onclick={() => chat.respondPermission(item, 'deny')}
            >
              <i class="bi bi-x-lg" aria-hidden="true"></i>
              Deny
            </button>
          </div>
        {/if}
      </article>
    {:else if item.kind === 'question'}
      <ChatQuestion {item} onAnswer={(answers) => chat.answerQuestion(item, answers)} />
    {:else if item.kind === 'result'}
      <small class="text-zinc-600">{item.summary}</small>
    {:else}
      <p class="text-xs whitespace-pre-wrap {item.level === 'error' ? 'text-red-400' : 'text-zinc-500'}">
        {item.text}
      </p>
    {/if}
  {:else}
    <p class="text-zinc-500">
      Type in the launcher and press the quick chat modifier with Enter to start a chat here.
    </p>
  {/each}
</div>

<style>
  .chat-thinking {
    animation: chat-pulse 1.4s ease-in-out infinite;
  }

  @keyframes chat-pulse {
    50% {
      opacity: 0.4;
    }
  }

  /* The Markdown goes in as an HTML string, which Svelte's scoped selectors do not reach. */
  .chat-markdown {
    overflow-wrap: anywhere;
  }

  .chat-markdown :global(:is(p, ul, ol, blockquote, table, .details, .code-block)) {
    margin: 0.4em 0;
  }

  .chat-markdown :global(:is(ul, ol)) {
    padding-left: 1.4em;
  }

  .chat-markdown :global(ul) {
    list-style: disc;
  }

  .chat-markdown :global(ol) {
    list-style: decimal;
  }

  .chat-markdown :global(:is(h1, h2, h3, h4, h5, h6)) {
    margin: 0.6em 0 0.3em;
    font-weight: 700;
  }

  .chat-markdown :global(a) {
    color: #fcd34d;
    text-decoration: underline;
    cursor: pointer;
  }

  .chat-markdown :global(blockquote) {
    border-left: 3px solid #52525b;
    padding-left: 0.6em;
    color: #a1a1aa;
  }

  .chat-markdown :global(code) {
    border-radius: 3px;
    background: rgb(255 255 255 / 0.08);
    padding: 0 0.25em;
    font-family: ui-monospace, monospace;
    font-size: 0.92em;
  }

  .chat-markdown :global(pre) {
    overflow-x: auto;
    border-radius: 4px;
    background: rgb(255 255 255 / 0.08);
    padding: 0.5em 0.6em;
  }

  .chat-markdown :global(pre code) {
    background: none;
    padding: 0;
    white-space: pre-wrap;
  }

  .chat-markdown :global(:is(th, td)) {
    border: 1px solid #52525b;
    padding: 0.15em 0.5em;
  }

  .chat-markdown :global(.details) {
    border: 1px solid #52525b;
    border-radius: 4px;
    padding: 0.3em 0.6em;
  }

  .chat-markdown :global(.details > .summary) {
    font-weight: 700;
  }

  /* The copy button sits under the code block, on the right. */
  .chat-markdown :global(.code-block) {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.25em;
  }

  .chat-markdown :global(.code-block > pre) {
    flex: 0 0 100%;
    box-sizing: border-box;
    margin: 0;
  }

  .chat-markdown :global(.code-block > button) {
    border: 1px solid #52525b;
    border-radius: 4px;
    padding: 0 0.4em;
    color: #a1a1aa;
    font-size: 0.75rem;
    line-height: 1.5;
  }

  .chat-markdown :global(.code-block > button:hover) {
    background: rgb(255 255 255 / 0.08);
  }

  /* The button is empty (so its label does not mix into selected text); the icon is drawn here, from Bootstrap Icons
     (`bi-clipboard`, then `bi-check-lg`). */
  .chat-markdown :global(.copy-code::before) {
    font-family: 'bootstrap-icons';
    content: '\f290';
  }

  .chat-markdown :global(.copy-code.copied::before) {
    content: '\f633';
  }
</style>
