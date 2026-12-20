<script lang="ts">
  import { uptime } from "../lib/format";
  import { app, go } from "../lib/stores.svelte";

  const s = $derived(app.status);
  const h = $derived(s?.health ?? null);
</script>

<footer class="status">
  {#if !s}
    <span class="dot"></span><span>checking openbrd...</span>
  {:else if !s.reachable}
    <span class="dot down"></span>
    <button class="link" onclick={() => go("settings")}>openbrd not reachable</button>
    <span class="muted mono">{s.socket}</span>
  {:else if h}
    <span class={["dot", { ok: h.status === "ok", warn: h.status !== "ok" }]}></span>
    <span>openbrd {h.version}</span>
    <span class="sep"></span>
    {#if h.engine}
      <span title="Active models">{h.engine.detector} + {h.engine.recognizer}</span>
    {:else}
      <button class="link warn" onclick={() => go("models")}>no models loaded</button>
    {/if}
    <span class="sep"></span>
    <span>{h.counts.identities} identities</span>
    <span>{h.counts.faces} faces</span>
    {#if h.counts.active_jobs}<span>{h.counts.active_jobs} jobs running</span>{/if}
    <span class="spacer"></span>
    <span class="muted">up {uptime(h.uptime_secs)}</span>
    <span class="muted mono" title={`socket from ${s.socket_source}`}>{s.socket}</span>
  {/if}
</footer>

<style>
  .status {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 4px 12px;
    font-size: 12px;
    border-top: 1px solid var(--border);
    background: var(--panel);
    white-space: nowrap;
    overflow: hidden;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--nomatch);
    flex: none;
  }
  .dot.ok {
    background: var(--match);
  }
  .dot.warn {
    background: var(--possible);
  }
  .dot.down {
    background: var(--danger);
  }
  .sep {
    width: 1px;
    height: 12px;
    background: var(--border);
  }
  .warn {
    color: var(--possible);
  }
</style>
