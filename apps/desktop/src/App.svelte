<script lang="ts">
  import { onMount } from "svelte";
  import { api } from "./lib/api";
  import { isTyping, keyName } from "./lib/keys";
  import { VIEWS, app, applyTheme, go, refreshGalleries, refreshStatus } from "./lib/stores.svelte";
  import About from "./components/About.svelte";
  import Help from "./components/Help.svelte";
  import Notices from "./components/Notices.svelte";
  import StatusBar from "./components/StatusBar.svelte";
  import Unreachable from "./components/Unreachable.svelte";
  import Recognize from "./views/Recognize.svelte";
  import Identities from "./views/Identities.svelte";
  import Review from "./views/Review.svelte";
  import Galleries from "./views/Galleries.svelte";
  import ModelsJobs from "./views/ModelsJobs.svelte";
  import Audit from "./views/Audit.svelte";
  import SettingsView from "./views/Settings.svelte";

  let wasReachable = false;

  async function poll() {
    await refreshStatus();
    const now = app.status?.reachable ?? false;
    if (now && !wasReachable) await refreshGalleries();
    wasReachable = now;
  }

  onMount(() => {
    api.settingsGet().then((s) => {
      app.settings = s;
      applyTheme(s.theme);
    });
    poll();
    const t = setInterval(poll, 5000);
    return () => clearInterval(t);
  });

  function onkeydown(e: KeyboardEvent) {
    const k = keyName(e);
    if (k.startsWith("ctrl+") && /^ctrl\+[1-7]$/.test(k)) {
      go(VIEWS[Number(k.slice(5)) - 1].id);
      e.preventDefault();
      return;
    }
    if (k === "ctrl+,") {
      go("settings");
      e.preventDefault();
      return;
    }
    if (k === "f1" || (k === "?" && !isTyping(e.target))) {
      app.help = !app.help;
      e.preventDefault();
      return;
    }
    if (k === "escape" && (app.help || app.about)) {
      app.help = false;
      app.about = false;
      e.preventDefault();
    }
  }

  const needsDaemon = $derived(app.view !== "settings");
  const reachable = $derived(app.status?.reachable ?? false);
</script>

<svelte:window {onkeydown} />

<div class="shell">
  <nav class="sidebar" aria-label="Views">
    <div class="brand">
      <img src="/icon.svg" alt="" width="26" height="26" />
      <span>openbr</span>
    </div>
    {#each VIEWS as v (v.id)}
      <button class={["nav", { active: app.view === v.id }]} onclick={() => go(v.id)} title={`Ctrl+${v.key}`}>
        <span>{v.label}</span>
        {#if v.id === "review" && app.status?.health?.counts.unassigned_faces}
          <span class="count">{app.status.health.counts.unassigned_faces}</span>
        {/if}
        <kbd>{v.key}</kbd>
      </button>
    {/each}
    <div class="spacer"></div>
    <button class="nav" onclick={() => (app.help = true)}><span>Shortcuts</span><kbd>?</kbd></button>
    <button class="nav" onclick={() => (app.about = true)}><span>About</span></button>
  </nav>

  <main>
    {#if needsDaemon && app.status && !reachable}
      <Unreachable />
    {:else if needsDaemon && !app.status}
      <div class="empty">Connecting to openbrd...</div>
    {:else if app.view === "recognize"}
      <Recognize />
    {:else if app.view === "identities"}
      <Identities />
    {:else if app.view === "review"}
      <Review />
    {:else if app.view === "galleries"}
      <Galleries />
    {:else if app.view === "models"}
      <ModelsJobs />
    {:else if app.view === "audit"}
      <Audit />
    {:else}
      <SettingsView />
    {/if}
  </main>

  <StatusBar />
</div>

{#if app.about}<About />{/if}
{#if app.help}<Help />{/if}
<Notices />

<style>
  .shell {
    display: grid;
    grid-template-columns: 200px 1fr;
    grid-template-rows: 1fr auto;
    height: 100%;
  }
  .sidebar {
    grid-row: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 10px 8px;
    background: var(--panel);
    border-right: 1px solid var(--border);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 700;
    font-size: 16px;
    padding: 4px 8px 12px;
  }
  .nav {
    display: flex;
    align-items: center;
    gap: 6px;
    border: none;
    background: none;
    text-align: left;
    padding: 7px 8px;
  }
  .nav span:first-child {
    flex: 1;
  }
  .nav kbd {
    opacity: 0.6;
  }
  .nav.active {
    background: var(--panel-2);
    font-weight: 600;
    box-shadow: inset 3px 0 0 var(--accent);
  }
  .count {
    background: var(--accent);
    color: var(--accent-text);
    border-radius: 9px;
    font-size: 11px;
    padding: 0 6px;
  }
  main {
    grid-row: 1;
    min-height: 0;
    min-width: 0;
    overflow: hidden;
  }
</style>
