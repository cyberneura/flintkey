<script lang="ts">
  import { modifierLabels, type Os } from '../lib/hotkey';

  interface Props {
    name: string;
    value: string;
    os: Os;
    onchange: (value: string) => void;
  }

  let { name, value, os, onchange }: Props = $props();

  /** The keys that can be held with Enter, named as on this OS. */
  const modifiers = $derived.by(() => {
    const labels = modifierLabels(os);
    return [
      { value: 'alt', label: labels.alt },
      { value: 'ctrl', label: labels.ctrl },
      { value: 'shift', label: labels.shift },
      { value: 'meta', label: labels.cmd },
    ];
  });
</script>

<label class="flex flex-col gap-1">
  <span class="text-sm font-medium text-zinc-200">Key held with Enter</span>
  <select
    data-annotate="{name}-modifier"
    class="w-72 rounded-md border border-zinc-600 bg-zinc-800 px-2 py-1 text-sm text-zinc-100 outline-none focus:border-amber-500"
    {value}
    onchange={(event) => onchange(event.currentTarget.value)}
  >
    {#each modifiers as modifier (modifier.value)}
      <option value={modifier.value}>{modifier.label}</option>
    {/each}
  </select>
</label>
