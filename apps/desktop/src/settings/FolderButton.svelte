<script lang="ts">
  import { api } from './api';

  interface Props {
    name: string;
    /** What the field holds now: the picker starts there when it is a folder that exists. */
    start: string;
    onpick: (folder: string) => void;
  }

  let { name, start, onpick }: Props = $props();
  let picking = $state(false);

  async function pick() {
    picking = true;
    try {
      const folder = await api.pickFolder(start.trim() === '' ? null : start);
      if (folder !== null) onpick(folder);
    } finally {
      picking = false;
    }
  }
</script>

<button
  type="button"
  data-annotate="{name}-choose"
  class="shrink-0 rounded-md border border-zinc-600 bg-zinc-800 px-2.5 py-1 text-sm text-zinc-200 hover:bg-zinc-700 disabled:opacity-50"
  disabled={picking}
  onclick={pick}
>
  Choose…
</button>
