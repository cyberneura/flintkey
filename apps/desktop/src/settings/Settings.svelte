<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { onMount } from 'svelte';
  import type { Os } from '../lib/hotkey';
  import AboutPane from './AboutPane.svelte';
  import CommandsPane from './CommandsPane.svelte';
  import GeneralPane from './GeneralPane.svelte';
  import LicensesPane from './LicensesPane.svelte';
  import QuickChatPane from './QuickChatPane.svelte';
  import QuickTranslatePane from './QuickTranslatePane.svelte';
  import SendToPane from './SendToPane.svelte';
  import { api } from './api';
  import { newCommandFields } from './newCommand';
  import { settings } from './state.svelte';

  // General and the quick features each have a pane, but they are all `settings.yaml`: they share one form and one
  // Save (`state.svelte.ts`).
  const panes = [
    { value: 'general', label: 'General' },
    { value: 'commands', label: 'Commands' },
    { value: 'translate', label: 'Quick translation' },
    { value: 'chat', label: 'Quick chat' },
    { value: 'send', label: 'Send to' },
    { value: 'about', label: 'About' },
  ] as const;
  // Licenses is a page of About, without an entry of its own in the list.
  type Pane = (typeof panes)[number]['value'] | 'licenses';

  let pane = $state<Pane>('general');
  const os = $derived<Os>(settings.page?.os ?? 'macos');
  let reloadKey = $state(0);
  /** Counts changes of the configuration files on disk. */
  let changedKey = $state(0);
  let commandsPane: CommandsPane | undefined = $state();

  /**
   * Goes where the app was asked to open the window: a pane (About from the tray, a command of the launcher), a new
   * command, or a command to edit (the launcher's row menu). The app keeps the request until it is taken here,
   * so one made before this page loaded is not lost.
   */
  async function follow() {
    const request = await api.settingsRequest().catch(() => null);
    if (!request) return;
    const named = panes.find((item) => item.value === request.pane);
    if (named) pane = named.value;
    else if (request.pane === 'licenses') pane = 'licenses';
    if (request.new_command !== null) commandsPane?.newCommand(newCommandFields(request.new_command));
    if (request.new_app !== null) commandsPane?.newCommand({ kind: 'app', ...request.new_app });
    if (request.edit_command !== null) commandsPane?.editCommand(request.edit_command);
  }

  onMount(() => {
    void settings.load();
    const shown = listen('settings-shown', () => {
      reloadKey++;
      settings.shown();
      void follow();
    });
    // A request may have been made before this page listened. Asked for once it does, so one that arrives in
    // between is not left waiting until the window is shown again.
    void shown.then(follow);
    const changed = listen('config-changed', () => {
      changedKey++;
      settings.changedOnDisk();
    });
    const failed = listen<{ id: string; message: string }>('settings-try-failed', (event) => commandsPane?.showTryFailure(event.payload));
    return () => {
      shown.then((stop) => stop());
      changed.then((stop) => stop());
      failed.then((stop) => stop());
    };
  });

  // The app has no menu bar of its own, so close the window with ⌘W / Ctrl+W here.
  function onKeydown(event: KeyboardEvent) {
    const modifier = os === 'macos' ? event.metaKey : event.ctrlKey;
    if (modifier && event.key.toLowerCase() === 'w') {
      event.preventDefault();
      getCurrentWindow().close();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="flex h-screen bg-zinc-900 text-zinc-100">
  <nav class="flex w-44 shrink-0 flex-col gap-1 border-r border-zinc-800 bg-zinc-950/60 p-3">
    {#each panes as item (item.value)}
      <button
        type="button"
        data-annotate="settings-nav-{item.value}"
        class="rounded-md px-3 py-1.5 text-left text-sm {pane === item.value ||
        (pane === 'licenses' && item.value === 'about')
          ? 'bg-zinc-700 text-zinc-50'
          : 'text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100'}"
        onclick={() => (pane = item.value)}
      >
        {item.label}
      </button>
    {/each}
  </nav>
  <main class="min-w-0 flex-1 overflow-hidden p-6">
    <!-- Both stay mounted so switching panes keeps unsaved edits. -->
    <div class="h-full overflow-y-auto" class:hidden={pane !== 'general'}>
      <GeneralPane {reloadKey} {changedKey} />
    </div>
    <div class="h-full overflow-y-auto" class:hidden={pane !== 'translate'}>
      <QuickTranslatePane />
    </div>
    <div class="h-full overflow-y-auto" class:hidden={pane !== 'chat'}>
      <QuickChatPane />
    </div>
    <div class="h-full overflow-y-auto" class:hidden={pane !== 'send'}>
      <SendToPane />
    </div>
    <div class="h-full" class:hidden={pane !== 'commands'}>
      <CommandsPane bind:this={commandsPane} {os} {reloadKey} {changedKey} />
    </div>
    <div class="h-full" class:hidden={pane !== 'about'}>
      <AboutPane onlicenses={() => (pane = 'licenses')} />
    </div>
    {#if pane === 'licenses'}
      <LicensesPane onback={() => (pane = 'about')} />
    {/if}
  </main>
</div>
