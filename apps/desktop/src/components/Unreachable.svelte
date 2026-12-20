<script lang="ts">
  import { app, go, refreshStatus } from "../lib/stores.svelte";

  const s = $derived(app.status);
  const source = $derived(
    s?.socket_source === "settings" ? "from Settings" : s?.socket_source === "environment" ? "from OPENBR_SOCKET" : "the system socket",
  );
  let checking = $state(false);

  async function retry() {
    checking = true;
    await refreshStatus();
    checking = false;
  }
</script>

<div class="wrap">
  <div class="card stack">
    <h1>openbrd is not reachable</h1>
    <p class="error-box mono small">{s?.error?.message ?? "no answer"}</p>
    <p>Socket: <span class="mono">{s?.socket}</span> <span class="muted">({source})</span></p>
    {#if s?.error?.kind === "permission"}
      <p>The socket exists but your user may not use it. Add yourself to the <span class="mono">openbr</span> group and log in again:</p>
      <pre>sudo usermod -aG openbr "$USER"</pre>
    {:else}
      <p>Start the service, or point the app at a daemon you run yourself:</p>
      <pre>sudo systemctl enable --now openbrd.socket
# or, without systemd:
make run OPENBR_MODELS=~/openbr-models</pre>
    {/if}
    <div class="row">
      <button class="primary" onclick={retry} disabled={checking}>{checking ? "Checking..." : "Retry"}</button>
      <button onclick={() => go("settings")}>Change socket</button>
    </div>
  </div>
</div>

<style>
  .wrap {
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding: 60px 20px;
    overflow: auto;
    height: 100%;
  }
  .card {
    max-width: 620px;
    width: 100%;
  }
  pre {
    background: var(--panel-2);
    padding: 10px;
    border-radius: var(--radius);
    font-family: var(--mono);
    font-size: 12px;
    margin: 0;
  }
  p {
    margin: 0;
  }
</style>
