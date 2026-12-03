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
  {@const translator = page.translators.find((item) => item.name === translate.provider)}
  {@const keyRefused = !/^(op:\/\/|env:)/.test(translate.api_key.trim())}
  <div class="flex max-w-3xl flex-col gap-6">
    <div class="flex flex-col gap-2">
      <h1 class="text-lg font-semibold text-zinc-100">Quick translation</h1>
      <p class="text-sm text-zinc-400">
        Hold the keys and press Enter in the launcher to translate the typed text between two languages: with the
        Anthropic API, with a CLI on this machine (Claude Code, Codex, or fm, the model on the Mac), or with a script
        of your own.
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
          <span class={label}>Translate with</span>
          <select
            data-annotate="translate-provider"
            class="{input} w-72"
            value={translate.provider}
            onchange={(event) => settings.setTranslator(event.currentTarget.value)}
          >
            {#each page.translators as translator (translator.name)}
              <option value={translator.name}>{translator.label}</option>
            {/each}
          </select>
          {#if translator && !translator.available}
            <span class="text-xs text-amber-300" data-annotate="translate-provider-unavailable">
              {translator.label} is part of macOS 27 and later; it does not start on this system.
            </span>
          {:else if translate.provider === 'anthropic'}
            <span class={hint}>The Anthropic API, with the API key below. The fastest of these.</span>
          {:else if translate.provider === 'claude' || translate.provider === 'codex'}
            <span class={hint}>
              The CLI installed on this machine, with the account it is signed in to; no API key. It is started for
              each translation, without tools and without your own CLI settings, so it takes a few seconds.
            </span>
          {:else if translate.provider === 'fm'}
            <span class={hint}>
              The model on this Mac (macOS 27 and later); nothing leaves the machine. The first use needs Apple's
              terms agreed to once, with <code>sudo fm license</code> in a terminal.
            </span>
          {/if}
        </label>

        <!-- The fields of the other translators keep what was typed; only what the chosen one uses is shown. -->
        {#if translate.provider !== 'script'}
          <label class="flex flex-col gap-1">
            <span class={label}>Model</span>
            <input data-annotate="translate-model" class="{input} w-72 font-mono" bind:value={translate.model} />
          </label>
        {/if}

        <!-- Also while another translator is chosen and what is typed here is not a source: Save refuses a key
             typed by mistake whatever the translator, so it must stay reachable to be cleared. -->
        {#if translate.provider === 'anthropic' || (translate.api_key.trim() !== '' && keyRefused)}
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

        {#if translate.provider === 'script'}
          <label class="flex flex-col gap-1">
            <span class={label}>Command</span>
            <textarea
              data-annotate="translate-run"
              class="{input} h-24 w-full max-w-xl font-mono"
              placeholder="~/bin/translate"
              spellcheck="false"
              bind:value={translate.run}
            ></textarea>
            <span class={hint}>
              Run by your shell like a script command. It reads the text from its standard input and prints the
              translation. The two languages are in <code>FLINTKEY_FIRST_LANGUAGE</code> and
              <code>FLINTKEY_SECOND_LANGUAGE</code>. It may print JSON instead, with <code>translation</code> and,
              optionally, <code>source_language</code>, <code>target_language</code> and
              <code>pronunciation</code>. It has 60 seconds.
            </span>
          </label>
        {/if}
      {/if}
    {/if}

    <SaveBar name="translate" />
  </div>
{:else}
  <Problems problems={settings.problems} />
{/if}
