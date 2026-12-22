<script lang="ts">
  import { onMount } from 'svelte';
  import { api, problemsOf } from './api';
  import Problems from './Problems.svelte';

  let { onback }: { onback: () => void } = $props();

  let notices = $state('');
  let problems = $state<string[]>([]);

  onMount(() => {
    api.thirdPartyNotices().then(
      (text) => (notices = text),
      (error) => (problems = problemsOf(error)),
    );
  });
</script>

<div class="flex h-full flex-col gap-3">
  <div class="flex items-center gap-3">
    <button
      type="button"
      data-annotate="licenses-back"
      class="text-sm text-zinc-300 hover:text-zinc-100"
      onclick={onback}
    >
      &lsaquo; About
    </button>
    <h1 class="text-lg font-semibold text-zinc-100">Third-Party Licenses</h1>
  </div>
  <p class="text-sm text-zinc-400">
    Flintkey is MIT licensed and bundles the open source libraries listed below, under the licenses shown.
  </p>
  <Problems {problems} />
  <!-- Focusable so the arrow keys can scroll it: WebKit does not focus a scrolling box by itself. -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <pre
    tabindex="0"
    role="region"
    aria-label="License texts"
    data-annotate="licenses-text"
    class="min-h-0 flex-1 overflow-auto rounded-md border border-zinc-800 bg-zinc-950 p-3 outline-none focus-visible:border-zinc-500 font-mono text-[11px] leading-snug whitespace-pre-wrap text-zinc-300 select-text">{notices}</pre>
</div>
