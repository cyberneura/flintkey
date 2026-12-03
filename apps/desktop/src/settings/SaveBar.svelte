<script lang="ts">
  import { settings } from './state.svelte';

  /** The pane the bar is on. The panes of `settings.yaml` share one Save: it saves what all of them changed. */
  let { name }: { name: string } = $props();
</script>

<div class="flex items-center gap-3">
  <button
    type="button"
    data-annotate="{name}-save"
    class="rounded-md bg-amber-500 px-4 py-1.5 text-sm font-medium text-zinc-950 hover:bg-amber-400 disabled:opacity-40"
    disabled={!settings.canSave}
    onclick={() => settings.save()}
  >
    Save
  </button>
  <button
    type="button"
    data-annotate="{name}-revert"
    class="rounded-md px-3 py-1.5 text-sm text-zinc-300 hover:bg-zinc-800 disabled:opacity-40"
    onclick={() => settings.revert()}
  >
    Revert
  </button>
  {#if settings.status}<span class="text-sm text-emerald-300">{settings.status}</span>{/if}
</div>
