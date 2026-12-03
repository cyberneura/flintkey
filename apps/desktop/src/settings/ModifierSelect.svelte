<script lang="ts">
  import { modifierLabels, type Os } from '../lib/hotkey';
  import {
    formatModifiers,
    KEYS,
    modifierLabel,
    noModifiers,
    parseModifiers,
    type Key,
    type Side,
  } from '../lib/modifier';

  interface Props {
    name: string;
    /** As `settings.yaml` writes it: `alt`, `shift+right-meta`. */
    value: string;
    os: Os;
    /** No key at all is a choice too (a destination sent to only from the list). */
    optional?: boolean;
    onchange: (value: string) => void;
  }

  let { name, value, os, optional = false, onchange }: Props = $props();

  const chosen = $derived(parseModifiers(value) ?? noModifiers());
  const none = $derived(KEYS.every((key) => chosen[key] === null));
  /** The keys, named as on this OS. */
  const names = $derived.by((): Record<Key, string> => {
    const labels = modifierLabels(os);
    return { ctrl: labels.ctrl, alt: labels.alt, shift: labels.shift, meta: labels.cmd };
  });

  function choose(key: Key, side: string) {
    onchange(formatModifiers({ ...chosen, [key]: side === 'off' ? null : (side as Side) }));
  }
</script>

<fieldset class="flex flex-col gap-1">
  <legend class="mb-1 text-sm font-medium text-zinc-200">
    Keys held with Enter{optional ? ' (optional)' : ''}
  </legend>
  <div class="flex flex-wrap gap-3">
    {#each KEYS as key (key)}
      <label class="flex flex-col gap-1 text-xs text-zinc-400">
        {names[key]}
        <select
          data-annotate="{name}-modifier-{key}"
          class="w-32 rounded-md border px-2 py-1 text-sm outline-none focus:border-amber-500 {chosen[key] === null
            ? 'border-zinc-700 bg-zinc-900 text-zinc-500'
            : 'border-amber-500/60 bg-zinc-800 text-zinc-100'}"
          value={chosen[key] ?? 'off'}
          onchange={(event) => choose(key, event.currentTarget.value)}
        >
          <option value="off">Not held</option>
          <option value="either">Either side</option>
          <option value="left">Left</option>
          <option value="right">Right</option>
        </select>
      </label>
    {/each}
  </div>
  {#if none && optional}
    <p class="text-xs text-zinc-500" data-annotate="{name}-modifier-none">No keys: chosen from the list only.</p>
  {:else if none}
    <p class="text-xs text-amber-300" data-annotate="{name}-modifier-none">Choose at least one key.</p>
  {:else}
    <p class="text-xs text-zinc-500" data-annotate="{name}-modifier-summary">
      In the launcher: {modifierLabel(chosen, os === 'macos')}↵
    </p>
  {/if}
</fieldset>
