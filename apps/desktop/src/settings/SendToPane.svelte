<script lang="ts">
  import { api, type SendToForm } from './api';
  import ModifierSelect from './ModifierSelect.svelte';
  import Problems from './Problems.svelte';
  import SaveBar from './SaveBar.svelte';
  import SettingsNotices from './SettingsNotices.svelte';
  import { settings } from './state.svelte';

  const input =
    'rounded-md border border-zinc-600 bg-zinc-800 px-2 py-1 text-sm text-zinc-100 outline-none focus:border-amber-500';
  const label = 'text-sm font-medium text-zinc-200';
  const hint = 'text-xs text-zinc-500';
  const small =
    'rounded-md border border-zinc-600 bg-zinc-800 px-2 py-0.5 text-xs text-zinc-200 hover:bg-zinc-700 disabled:opacity-40';

  const kinds: { value: SendToForm['kind']; label: string }[] = [
    { value: 'url', label: 'Web address' },
    { value: 'run', label: 'Command' },
    { value: 'spotlight', label: 'Spotlight' },
  ];

  /** For each destination, what is allowed but likely a mistake (a command that cannot quote the text). */
  let warnings = $state<string[][]>([]);
  let asked = 0;
  $effect(() => {
    const request = ++asked;
    api
      .sendToWarnings($state.snapshot(settings.form.send_to))
      .then((found) => {
        if (request === asked) warnings = found;
      })
      .catch(() => {
        if (request === asked) warnings = [];
      });
  });

  function add() {
    settings.form.send_to.push({ title: '', kind: 'url', url: '', run: '', modifier: '' });
  }

  function remove(index: number) {
    settings.form.send_to.splice(index, 1);
  }

  /** Swaps a destination with the one before (`-1`) or after (`1`) it: the list is shown in this order. */
  function move(index: number, by: -1 | 1) {
    const list = settings.form.send_to;
    [list[index], list[index + by]] = [list[index + by], list[index]];
  }

  function restore() {
    if (settings.page) settings.form.send_to = structuredClone($state.snapshot(settings.page.send_to_defaults));
  }
</script>

{#if settings.page}
  {@const page = settings.page}
  {@const destinations = settings.form.send_to}
  <div class="flex max-w-3xl flex-col gap-6">
    <div class="flex flex-col gap-2">
      <h1 class="text-lg font-semibold text-zinc-100">Send to</h1>
      <p class="text-sm text-zinc-400">
        Where the text typed in the launcher can be sent. When nothing matches what is typed, the list offers these,
        in this order. A destination with keys can also be sent to at any time, with those keys and Enter.
      </p>
    </div>

    <SettingsNotices />

    {#if settings.editingSource}
      <p class="text-sm text-zinc-400">
        <code>settings.yaml</code> is being edited as YAML on the General pane. Switch back to the form there to use
        these fields.
      </p>
    {:else}
      {#if destinations.length === 0}
        <p class="text-sm text-zinc-400" data-annotate="send-none">
          No destinations: nothing is offered when nothing matches. Saving writes <code>send_to: []</code>.
        </p>
      {/if}

      {#each destinations as destination, index (index)}
        <div class="flex flex-col gap-3 rounded-lg border border-zinc-700 p-4" data-annotate="send-{index}">
          <div class="flex items-end gap-2">
            <label class="flex min-w-0 flex-1 flex-col gap-1">
              <span class={label}>Title</span>
              <input data-annotate="send-{index}-title" class={input} bind:value={destination.title} />
            </label>
            <button
              type="button"
              data-annotate="send-{index}-up"
              class={small}
              aria-label="Move up"
              disabled={index === 0}
              onclick={() => move(index, -1)}>↑</button
            >
            <button
              type="button"
              data-annotate="send-{index}-down"
              class={small}
              aria-label="Move down"
              disabled={index === destinations.length - 1}
              onclick={() => move(index, 1)}>↓</button
            >
            <button type="button" data-annotate="send-{index}-remove" class={small} onclick={() => remove(index)}>
              Remove
            </button>
          </div>

          <div class="flex flex-col gap-1">
            <span class={label}>Send to</span>
            <div class="flex gap-1">
              {#each kinds as kind (kind.value)}
                <!-- Only macOS has Spotlight; a file shared with a Mac may still name it. -->
                {#if kind.value !== 'spotlight' || page.os === 'macos' || destination.kind === 'spotlight'}
                  <button
                    type="button"
                    data-annotate="send-{index}-kind-{kind.value}"
                    aria-pressed={destination.kind === kind.value}
                    class="rounded-md border px-2.5 py-1 text-sm {destination.kind === kind.value
                      ? 'border-amber-500 bg-amber-500/20 text-amber-100'
                      : 'border-zinc-600 bg-zinc-800 text-zinc-300 hover:bg-zinc-700'}"
                    onclick={() => (destination.kind = kind.value)}>{kind.label}</button
                  >
                {/if}
              {/each}
            </div>
          </div>

          {#if destination.kind === 'url'}
            <label class="flex flex-col gap-1">
              <span class={label}>Address</span>
              <input
                data-annotate="send-{index}-url"
                class="{input} font-mono"
                placeholder={'https://www.google.com/search?q={query}'}
                spellcheck="false"
                bind:value={destination.url}
              />
              <span class={hint}>
                <code>{'{query}'}</code> is where the typed text goes (percent-encoded). Opened like a URL command.
              </span>
            </label>
          {:else if destination.kind === 'run'}
            <label class="flex flex-col gap-1">
              <span class={label}>Command</span>
              <textarea
                data-annotate="send-{index}-run"
                class="{input} h-20 font-mono"
                placeholder={'~/bin/note {query}'}
                spellcheck="false"
                bind:value={destination.run}
              ></textarea>
              <span class={hint}>
                Run by your shell like a script command. <code>{'{query}'}</code> is the typed text, quoted as one
                argument.
              </span>
              {#each warnings[index] ?? [] as warning (warning)}
                <span class="text-xs text-amber-300" data-annotate="send-{index}-warning">{warning}</span>
              {/each}
            </label>
          {:else}
            <p class={hint}>
              Shows Spotlight's results for the text in a Finder window.
              {#if page.os !== 'macos'}Only macOS has it; this destination is not offered on this system.{/if}
            </p>
          {/if}

          <ModifierSelect
            name="send-{index}"
            value={destination.modifier}
            os={page.os}
            optional
            onchange={(value) => (destination.modifier = value)}
          />
        </div>
      {/each}

      <div class="flex items-center gap-2">
        <button
          type="button"
          data-annotate="send-add"
          class="rounded-md border border-zinc-600 bg-zinc-800 px-3 py-1 text-sm text-zinc-200 hover:bg-zinc-700"
          onclick={add}>Add a destination</button
        >
        <button
          type="button"
          data-annotate="send-restore"
          class="rounded-md px-3 py-1 text-sm text-zinc-300 hover:bg-zinc-800"
          onclick={restore}>Restore the defaults</button
        >
      </div>
      <p class={hint}>
        The keys of a destination must not be ones that also start quick translation, quick chat or another
        destination; Save says so.
      </p>
    {/if}

    <SaveBar name="send" />
  </div>
{:else}
  <Problems problems={settings.problems} />
{/if}
