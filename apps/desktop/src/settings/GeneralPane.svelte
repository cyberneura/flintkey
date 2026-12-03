<script lang="ts">
  import { untrack } from 'svelte';
  import { api, problemsOf } from './api';
  import HotkeyPicker from './HotkeyPicker.svelte';
  import Problems from './Problems.svelte';
  import SaveBar from './SaveBar.svelte';
  import SettingsNotices from './SettingsNotices.svelte';
  import { settings } from './state.svelte';

  let { reloadKey, changedKey }: { reloadKey: number; changedKey: number } = $props();

  // `null` until the OS has answered.
  let launchAtLogin = $state<boolean | null>(null);
  let launchProblems = $state<string[]>([]);

  async function loadLaunchAtLogin() {
    try {
      launchAtLogin = await api.launchAtLogin();
      launchProblems = [];
    } catch (error) {
      launchProblems = problemsOf(error);
    }
  }

  async function setLaunchAtLogin(box: HTMLInputElement) {
    const enabled = box.checked;
    try {
      launchAtLogin = await api.launchAtLoginSet(enabled);
      launchProblems = [];
    } catch (error) {
      const failed = problemsOf(error);
      await loadLaunchAtLogin();
      launchProblems = [...failed, ...launchProblems];
      // The click already flipped the box; when the state did not change, Svelte has nothing to redraw.
      box.checked = launchAtLogin ?? false;
    }
  }

  // The login item file can be removed outside Flintkey, so ask again each time the window is shown.
  $effect(() => {
    void reloadKey;
    untrack(() => loadLaunchAtLogin());
  });

  const terminals = [
    { value: '', label: 'OS default' },
    { value: 'terminal', label: 'Terminal.app (macOS)' },
    { value: 'astragal', label: 'Astragal (macOS)' },
    { value: 'windows-terminal', label: 'Windows Terminal (Windows)' },
  ];
</script>

{#if settings.page}
  {@const page = settings.page}
  {@const form = settings.form}
  <div class="flex max-w-3xl flex-col gap-6">
    <div class="flex items-center justify-between gap-4">
      <h1 class="text-lg font-semibold text-zinc-100">General</h1>
      <div class="flex items-center gap-2">
        <button
          type="button"
          data-annotate="general-toggle-yaml"
          class="rounded-md px-2.5 py-1 text-sm text-zinc-400 hover:text-zinc-100"
          onclick={() => {
            if (!settings.dirty) settings.editingSource = !settings.editingSource;
          }}
          disabled={settings.dirty || !page.readable}
          title={settings.dirty
            ? 'Save or revert first'
            : !page.readable
              ? 'settings.yaml has problems; fix it as YAML'
              : ''}
        >
          {settings.editingSource ? 'Edit as form' : 'Edit as YAML'}
        </button>
      </div>
    </div>

    <SettingsNotices />

    {#if settings.editingSource}
      <textarea
        data-annotate="general-yaml"
        class="h-72 w-full rounded-md border border-zinc-600 bg-zinc-950 p-3 font-mono text-sm text-zinc-100 outline-none focus:border-amber-500"
        spellcheck="false"
        bind:value={settings.source}
      ></textarea>
    {:else}
      <section class="flex flex-col gap-2">
        <h2 class="text-sm font-medium text-zinc-200">Launcher hotkey</h2>
        <p class="text-sm text-zinc-400">The key combination that shows and hides the launcher from any app.</p>
        <HotkeyPicker
          name="launcher"
          value={form.hotkey}
          os={page.os}
          launcher
          epoch={reloadKey + changedKey}
          onchange={(value) => (form.hotkey = value)}
        />
      </section>

      <section class="flex flex-col gap-2">
        <h2 class="text-sm font-medium text-zinc-200">Show the launcher on</h2>
        <div class="flex flex-col gap-1.5">
          <label class="flex items-center gap-2 text-sm text-zinc-300">
            <input type="radio" data-annotate="general-display-cursor" bind:group={form.display} value="cursor" />
            The display with the mouse pointer
          </label>
          <label class="flex items-center gap-2 text-sm text-zinc-300">
            <input type="radio" data-annotate="general-display-primary" bind:group={form.display} value="primary" />
            The main display
          </label>
        </div>
      </section>

      <section class="flex flex-col gap-2">
        <h2 class="text-sm font-medium text-zinc-200">Launcher background opacity</h2>
        <div class="flex items-center gap-3">
          <input
            type="range"
            data-annotate="general-opacity"
            class="w-72 accent-amber-500"
            min="30"
            max="100"
            step="5"
            value={form.opacity}
            oninput={(event) => (form.opacity = Number(event.currentTarget.value))}
          />
          <span class="w-12 text-sm text-zinc-300">{form.opacity}%</span>
        </div>
      </section>

      <section class="flex flex-col gap-2">
        <h2 class="text-sm font-medium text-zinc-200">Terminal for <code>type: terminal</code></h2>
        <select
          data-annotate="general-terminal"
          class="w-72 rounded-md border border-zinc-600 bg-zinc-800 px-2 py-1 text-sm text-zinc-100"
          value={form.terminal ?? ''}
          onchange={(event) => (form.terminal = event.currentTarget.value || null)}
        >
          {#each terminals as terminal (terminal.value)}
            <option value={terminal.value}>{terminal.label}</option>
          {/each}
        </select>
      </section>
    {/if}

    <SaveBar name="general" />

    <section class="flex flex-col gap-2 border-t border-zinc-800 pt-4">
      <label class="flex items-center gap-2 text-sm text-zinc-300">
        <input
          type="checkbox"
          data-annotate="general-launch-at-login"
          checked={launchAtLogin ?? false}
          disabled={launchAtLogin === null}
          onchange={(event) => setLaunchAtLogin(event.currentTarget)}
        />
        Start Flintkey when you log in
      </label>
      <p class="text-sm text-zinc-400">Applied at once; this is not part of <code>settings.yaml</code>.</p>
      <Problems problems={launchProblems} />
    </section>

    <section class="flex flex-col gap-1 border-t border-zinc-800 pt-4 text-sm text-zinc-400">
      <span>Settings are saved to <code class="text-zinc-300">{page.config_dir}/settings.yaml</code>.</span>
      <span>
        <button
          type="button"
          data-annotate="general-reveal"
          class="underline hover:text-zinc-100"
          onclick={() => api.reveal(null)}
        >
          Open the configuration folder
        </button>
      </span>
    </section>
  </div>
{:else}
  <Problems problems={settings.problems} />
{/if}
