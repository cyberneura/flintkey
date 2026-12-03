<script lang="ts">
  import ModifierSelect from './ModifierSelect.svelte';
  import Problems from './Problems.svelte';
  import SaveBar from './SaveBar.svelte';
  import SettingsNotices from './SettingsNotices.svelte';
  import { settings } from './state.svelte';

  const input =
    'rounded-md border border-zinc-600 bg-zinc-800 px-2 py-1 text-sm text-zinc-100 outline-none focus:border-amber-500';
  const label = 'text-sm font-medium text-zinc-200';
  const hint = 'text-xs text-zinc-500';
</script>

{#if settings.page}
  {@const page = settings.page}
  {@const translate = settings.form.quick_translate}
  <div class="flex max-w-3xl flex-col gap-6">
    <div class="flex flex-col gap-2">
      <h1 class="text-lg font-semibold text-zinc-100">Quick translation</h1>
      <p class="text-sm text-zinc-400">
        Hold a key and press Enter in the launcher to translate the typed text between two languages with Claude (the
        Anthropic API).
      </p>
    </div>

    <SettingsNotices />

    {#if settings.editingSource}
      <p class="text-sm text-zinc-400">
        <code>settings.yaml</code> is being edited as YAML on the General pane. Switch back to the form there to use
        these fields.
      </p>
    {:else}
      <div class="flex flex-col gap-1">
        <label class="flex items-center gap-2 text-sm text-zinc-300">
          <input type="checkbox" data-annotate="translate-enabled" bind:checked={translate.enabled} />
          Turn on quick translation
        </label>
        {#if !translate.enabled && page.form.quick_translate.enabled}
          <p class={hint}>Saving removes <code>quick_translate</code> and its values from settings.yaml.</p>
        {/if}
      </div>

      {#if translate.enabled}
        <div class="flex flex-col gap-1">
          <ModifierSelect
            name="translate"
            value={translate.modifier}
            os={page.os}
            onchange={(value) => (translate.modifier = value)}
          />
          {#if settings.sameModifier}
            <p class="text-xs text-amber-300">
              Quick chat starts with these keys too. Give one of them another key, or the other side.
            </p>
          {/if}
        </div>

        <div class="flex flex-col gap-1">
          <span class={label}>Languages</span>
          <div class="flex items-center gap-2">
            <input
              data-annotate="translate-language-0"
              aria-label="First language"
              class="{input} w-32"
              list="translate-languages"
              bind:value={translate.languages[0]}
            />
            <span class="text-sm text-zinc-500">⇄</span>
            <input
              data-annotate="translate-language-1"
              aria-label="Second language"
              class="{input} w-32"
              list="translate-languages"
              bind:value={translate.languages[1]}
            />
          </div>
          <datalist id="translate-languages">
            {#each page.languages as [code, name] (code)}
              <option value={code}>{name}</option>
            {/each}
          </datalist>
          <span class={hint}>
            Two different languages, as codes (<code>ja</code>, <code>en</code>, <code>fr</code>, …) or names. Text in
            the first is translated into the second, anything else into the first.
          </span>
        </div>

        <label class="flex flex-col gap-1">
          <span class={label}>Model</span>
          <input data-annotate="translate-model" class="{input} w-72 font-mono" bind:value={translate.model} />
        </label>

        <label class="flex flex-col gap-1">
          <span class={label}>API key from</span>
          <input
            data-annotate="translate-api-key"
            class="{input} w-full max-w-xl font-mono"
            placeholder="op://Vault/Item/credential"
            spellcheck="false"
            autocomplete="off"
            bind:value={translate.api_key}
            onchange={(event) => (translate.api_key = event.currentTarget.value.trim())}
          />
          <span class={hint}>
            Where the Anthropic API key is read from: a 1Password reference (<code>op://vault/item/field</code>) or
            <code>env:NAME</code> for an environment variable. Do not type the key itself; it is refused.
          </span>
        </label>
      {/if}
    {/if}

    <SaveBar name="translate" />
  </div>
{:else}
  <Problems problems={settings.problems} />
{/if}
