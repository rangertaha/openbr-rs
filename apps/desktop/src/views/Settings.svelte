<script lang="ts">
  import { api } from "../lib/api";
  import { errorMessage, uptime } from "../lib/format";
  import { app, applyTheme, notify, refreshGalleries, refreshStatus } from "../lib/stores.svelte";
  import type { Settings } from "../lib/types";

  const defaults: Settings = { socket: "", operator: "", theme: "system", gallery: "", k: 5, fps: 2 };
  let s = $state<Settings>({ ...(app.settings ?? defaults) });
  let error = $state("");
  let saving = $state(false);

  const status = $derived(app.status);
  const h = $derived(status?.health ?? null);
  const sourceLabel = $derived(
    status?.socket_source === "settings" ? "set here" : status?.socket_source === "environment" ? "from OPENBR_SOCKET" : "system default",
  );

  async function save(e: Event) {
    e.preventDefault();
    saving = true;
    try {
      const saved = await api.settingsSet($state.snapshot(s));
      app.settings = saved;
      s = { ...saved };
      applyTheme(saved.theme);
      error = "";
      await refreshStatus();
      await refreshGalleries();
      notify("Settings saved");
    } catch (err) {
      error = errorMessage(err);
    } finally {
      saving = false;
    }
  }
</script>

<div class="view">
  <div class="content">
    <div class="cols">
      <form class="card stack" onsubmit={save}>
        <h2>Settings</h2>
        <label class="field">openbrd socket
          <input bind:value={s.socket} placeholder="empty: OPENBR_SOCKET, else /run/openbr/openbr.sock" class="mono" />
        </label>
        <label class="field">Operator name for reviews and the audit log
          <input bind:value={s.operator} placeholder="empty: your user name" />
        </label>
        <label class="field">Theme
          <select bind:value={s.theme}>
            <option value="system">Follow the system</option>
            <option value="light">Light</option>
            <option value="dark">Dark</option>
          </select>
        </label>
        <label class="field">Default gallery
          <select bind:value={s.gallery}>
            <option value="">Everyone</option>
            {#each app.galleries as g (g.id)}<option value={g.name}>{g.name}</option>{/each}
          </select>
        </label>
        <div class="row">
          <label class="field">Candidates per face<input type="number" min="1" max="100" bind:value={s.k} style="width: 90px" /></label>
          <label class="field">Video frames per second<input type="number" min="0.1" max="30" step="0.5" bind:value={s.fps} style="width: 90px" /></label>
        </div>
        {#if error}<p class="error-box small">{error}</p>{/if}
        <div class="row"><button class="primary" type="submit" disabled={saving}>Save</button></div>
      </form>

      <section class="card stack">
        <h2>Daemon</h2>
        <table>
          <tbody>
            <tr><th>Socket</th><td class="mono">{status?.socket ?? "-"} <span class="muted">({sourceLabel})</span></td></tr>
            <tr>
              <th>State</th>
              <td>
                {#if !status}checking...
                {:else if status.reachable && h}<span class={`badge ${h.status === "ok" ? "match" : "possible"}`}>{h.status}</span>
                {:else}<span class="badge danger">not reachable</span> <span class="small">{status.error?.message}</span>{/if}
              </td>
            </tr>
            {#if h}
              <tr><th>Version</th><td>openbrd {h.version}, up {uptime(h.uptime_secs)}</td></tr>
              <tr><th>Models</th><td>{h.engine ? `${h.engine.detector} + ${h.engine.recognizer}` : `none loaded: ${h.engine_error ?? ""}`}</td></tr>
              <tr><th>Records</th><td>{h.counts.identities} identities, {h.counts.faces} faces ({h.counts.unassigned_faces} unlinked), {h.counts.galleries} galleries, {h.counts.active_jobs} running jobs</td></tr>
            {/if}
            <tr><th>App</th><td>openbr desktop {status?.app_version ?? ""}</td></tr>
          </tbody>
        </table>
        <div class="row">
          <button onclick={refreshStatus}>Check again</button>
          <button onclick={() => (app.about = true)}>About</button>
        </div>
        <p class="small muted">
          The app talks to openbrd only over this socket, as your user. To use the system service, your user has to be in the
          <span class="mono">openbr</span> group.
        </p>
      </section>
    </div>
  </div>
</div>

<style>
  .cols {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(360px, 1fr));
    gap: 14px;
    align-items: start;
  }
  th {
    position: static;
    width: 1%;
    white-space: nowrap;
  }
  p {
    margin: 0;
  }
</style>
