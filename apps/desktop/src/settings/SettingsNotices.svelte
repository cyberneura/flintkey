<script lang="ts">
  import Problems from './Problems.svelte';
  import { settings } from './state.svelte';
</script>

<!-- What every pane of `settings.yaml` shows above its fields. -->
<Problems problems={settings.problems} />

{#if settings.changedWhileEditing}
  <div class="rounded-md border border-amber-700 bg-amber-950/60 px-3 py-2 text-sm text-amber-100">
    The configuration files changed on disk while you were editing. If this file changed, Save will be refused;
    Revert loads it again.
  </div>
{/if}
