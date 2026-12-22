<script lang="ts">
  import { onMount } from 'svelte';
  import icon from '../../src-tauri/icons/128x128@2x.png';
  import { builtLine } from '../lib/built';
  import { api, problemsOf, type AboutInfo } from './api';
  import Problems from './Problems.svelte';

  let { onlicenses }: { onlicenses: () => void } = $props();

  let info = $state<AboutInfo | null>(null);
  let problems = $state<string[]>([]);

  onMount(() => {
    api.aboutInfo().then(
      (loaded) => (info = loaded),
      (error) => (problems = problemsOf(error)),
    );
  });

  async function openRepository() {
    try {
      await api.openRepository();
      problems = [];
    } catch (error) {
      problems = problemsOf(error);
    }
  }
</script>

<div class="flex h-full flex-col items-center justify-center gap-4 text-center">
  <img src={icon} alt="" width="96" height="96" />
  <h1 class="text-2xl font-semibold text-zinc-100">Flintkey</h1>
  {#if info}
    <div class="text-sm select-text" data-annotate="about-version">
      <div class="text-zinc-200">Version {info.version}</div>
      <div class="text-zinc-400">{builtLine(new Date(info.built_at * 1000), info.zone)}</div>
    </div>
    <p class="text-sm text-zinc-400">A keyboard launcher.</p>
    <button
      type="button"
      data-annotate="about-repository"
      class="text-sm text-zinc-300 underline hover:text-zinc-100"
      onclick={openRepository}
    >
      {info.repository.replace(/^https?:\/\//, '')}
    </button>
  {/if}
  <button
    type="button"
    data-annotate="about-licenses"
    class="text-sm text-zinc-300 underline hover:text-zinc-100"
    onclick={onlicenses}
  >
    Third-Party Licenses
  </button>
  <Problems {problems} />
</div>
