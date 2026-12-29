<script lang="ts">
  import FolderButton from './FolderButton.svelte';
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
  {@const chat = settings.form.quick_chat}
  {@const provider = page.providers.find((item) => item.name === chat.provider)}
  <div class="flex max-w-3xl flex-col gap-6">
    <div class="flex flex-col gap-2">
      <h1 class="text-lg font-semibold text-zinc-100">Quick chat</h1>
      <p class="text-sm text-zinc-400">
        Hold the keys and press Enter in the launcher to open a chat that starts with the typed text: with Claude Code
        or Codex (the CLI installed on this machine), or with the model on the Mac (fm, Apple Foundation Models).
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
          <input type="checkbox" data-annotate="chat-enabled" bind:checked={chat.enabled} />
          Turn on quick chat
        </label>
        {#if !chat.enabled && page.form.quick_chat.enabled}
          <p class={hint}>Saving removes <code>quick_chat</code> and its values from settings.yaml.</p>
        {/if}
      </div>

      {#if chat.enabled}
        <div class="flex flex-col gap-1">
          <ModifierSelect
            name="chat"
            value={chat.modifier}
            os={page.os}
            onchange={(value) => (chat.modifier = value)}
          />
          {#if settings.sameModifier}
            <p class="text-xs text-amber-300">
              Quick translation starts with these keys too. Give one of them another key, or the other side.
            </p>
          {:else if page.os === 'windows' && chat.modifier.includes('meta')}
            <p class={hint}>Windows may take the Windows key for itself; another key is safer.</p>
          {/if}
        </div>

        <label class="flex flex-col gap-1">
          <span class={label}>AI</span>
          <select
            data-annotate="chat-provider"
            class="{input} w-72"
            value={chat.provider}
            onchange={(event) => settings.setProvider(event.currentTarget.value)}
          >
            {#each page.providers as provider (provider.name)}
              <option value={provider.name}>{provider.label}</option>
            {/each}
          </select>
          {#if page.os === 'windows' && chat.provider === 'claude'}
            <span class="text-xs text-amber-300">
              Claude Code does not start on Windows (the sandbox the chat requires is not available there). Choose
              Codex.
            </span>
          {:else if provider && !provider.available}
            <span class="text-xs text-amber-300" data-annotate="chat-provider-unavailable">
              {provider.label} is part of macOS 27 and later; it does not start on this system.
            </span>
          {:else if provider && !provider.agent}
            <span class={hint} data-annotate="chat-provider-note">
              Runs on this Mac (macOS 27 and later) and only answers with text: it reads no files and runs no
              commands. The first use needs Apple's terms agreed to once, with <code>sudo fm license</code> in a
              terminal.
            </span>
          {/if}
        </label>

        <label class="flex flex-col gap-1">
          <span class={label}>Model</span>
          <input data-annotate="chat-model" class="{input} w-72 font-mono" bind:value={chat.model} />
          <span class={hint}>As the CLI names it.</span>
        </label>

        <!-- Kept in the form for an AI that has no use for them, so choosing an agent again finds them as left. -->
        {#if provider?.agent ?? true}
          <div class="flex flex-col gap-1">
            <label class={label} for="chat-directory">Folder the agent runs in</label>
            <div class="flex w-full max-w-xl items-center gap-2">
              <input
                id="chat-directory"
                data-annotate="chat-directory"
                class="{input} min-w-0 flex-1 font-mono"
                placeholder={page.chat_directory}
                spellcheck="false"
                bind:value={chat.directory}
              />
              <FolderButton
                name="chat-directory"
                start={chat.directory}
                onpick={(folder) => (chat.directory = folder)}
              />
            </div>
            <span class={hint}>
              An absolute path or one starting with <code>~</code>; the folder must exist. Empty uses the folder
              shown, which is made on first use.
            </span>
          </div>

          <div class="flex flex-col gap-1">
            <label class="flex items-center gap-2 text-sm text-zinc-300">
              <input type="checkbox" data-annotate="chat-inherit" bind:checked={chat.inherit} />
              Load my own CLI settings, skills, MCP servers and hooks
            </label>
            {#if chat.inherit}
              <p class="text-xs text-amber-300">
                These run outside the sandbox the chat starts the agent in, with your own permissions.
              </p>
            {/if}
          </div>

          {#if chat.provider === 'claude'}
            <div class="flex flex-col gap-1">
              <label class="flex items-center gap-2 text-sm text-zinc-300">
                <input type="checkbox" data-annotate="chat-sandbox" bind:checked={chat.sandbox} />
                Run Claude Code's shell commands in its sandbox
              </label>
              {#if chat.sandbox}
                <span class={hint}>
                  Shell commands run inside Claude Code's sandbox, and the chat does not start where the sandbox is
                  unavailable.
                </span>
              {:else}
                <p class="text-xs text-amber-300">
                  Shell commands run outside the sandbox, with your own permissions. Commands other than reading ones
                  still ask in the chat window before they run{chat.inherit
                    ? ', except those your own Claude Code permission rules allow'
                    : ''}. Applies to the next chat.
                </p>
              {/if}
            </div>
          {/if}
        {/if}
      {/if}
    {/if}

    <SaveBar name="chat" />
  </div>
{:else}
  <Problems problems={settings.problems} />
{/if}
