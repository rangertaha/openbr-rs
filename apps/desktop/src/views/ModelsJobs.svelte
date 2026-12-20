<script lang="ts">
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { api } from "../lib/api";
  import { ago, errorMessage, jobKind, jobProgress } from "../lib/format";
  import { isTyping, keyName } from "../lib/keys";
  import { app, notify, notifyError, refreshStatus } from "../lib/stores.svelte";
  import type { Job, Models } from "../lib/types";

  let models = $state<Models | null>(null);
  let modelsError = $state("");
  let jobs = $state<Job[]>([]);
  let jobsError = $state("");
  let fetching = $state(false);
  let fetchOutput = $state("");
  let open = $state<string | null>(null);
  let jobGallery = $state("");

  const active = $derived(jobs.some((j) => j.state === "running" || j.state === "queued"));

  async function loadModels() {
    try {
      models = await api.models();
      modelsError = "";
    } catch (e) {
      modelsError = errorMessage(e);
    }
  }

  async function loadJobs() {
    try {
      jobs = await api.jobs(100);
      jobsError = "";
    } catch (e) {
      jobsError = errorMessage(e);
    }
  }

  async function activate(id: string, role: string) {
    const msg =
      role === "recognizer"
        ? `Activate ${id}? Every stored face is re-embedded with it, and calibration done for the old model stops applying until you calibrate again.`
        : `Activate ${id}?`;
    if (!(await ask(msg, { title: "Activate model", kind: "warning" }))) return;
    try {
      const job = await api.modelActivate(id);
      notify(job ? `Activated ${id}; re-embed job ${job.id} started` : `Activated ${id}`);
      await Promise.all([loadModels(), loadJobs()]);
      refreshStatus();
    } catch (e) {
      notifyError(e);
    }
  }

  async function reload() {
    try {
      models = await api.modelsReload();
      notify(models.engine ? "Models reloaded" : `No engine: ${models.engine_error ?? "unknown"}`, models.engine ? "info" : "error");
      refreshStatus();
    } catch (e) {
      notifyError(e);
    }
  }

  async function fetchModels() {
    if (!models) return;
    fetching = true;
    fetchOutput = "";
    try {
      const out = await api.modelsFetch(models.dir);
      fetchOutput = out.output;
      notify(out.ok ? "Models fetched" : "Fetching the models failed", out.ok ? "info" : "error");
      await loadModels();
      refreshStatus();
    } catch (e) {
      fetchOutput = errorMessage(e);
    } finally {
      fetching = false;
    }
  }

  async function start(kind: "refresh_prototypes" | "reembed" | "calibrate") {
    try {
      const req =
        kind === "calibrate"
          ? { kind, gallery: jobGallery, target_fmr: null }
          : kind === "refresh_prototypes"
            ? { kind, gallery: jobGallery || null }
            : { kind };
      const j = await api.jobStart(req);
      notify(`${jobKind(j.kind)} started`);
      loadJobs();
    } catch (e) {
      notifyError(e);
    }
  }

  async function cancel(j: Job) {
    try {
      await api.jobCancel(j.id);
      loadJobs();
    } catch (e) {
      notifyError(e);
    }
  }

  function show(j: Job) {
    app.openJob = j.id;
    app.view = "recognize";
  }

  function onkeydown(e: KeyboardEvent) {
    if (isTyping(e.target) || app.help || app.about) return;
    if (keyName(e) === "f5") {
      loadModels();
      loadJobs();
      e.preventDefault();
    }
  }

  onMount(() => {
    loadModels();
    loadJobs();
    let t: ReturnType<typeof setTimeout>;
    const tick = async () => {
      await loadJobs();
      t = setTimeout(tick, active ? 1500 : 8000);
    };
    t = setTimeout(tick, 1500);
    return () => clearTimeout(t);
  });
</script>

<svelte:window {onkeydown} />

<div class="view">
  <div class="content stack">
    <section class="card stack">
      <div class="row">
        <h2>Models</h2>
        <span class="spacer"></span>
        <button onclick={reload}>Reload</button>
        <button class="primary" onclick={fetchModels} disabled={fetching || !models}>{fetching ? "Fetching..." : "Fetch missing"}</button>
      </div>
      {#if modelsError}<p class="error-box small">{modelsError}</p>{/if}
      {#if models}
        <p class="small">
          Directory <span class="mono">{models.dir}</span>.
          {#if models.engine}
            Loaded: <strong>{models.engine.detector}</strong> + <strong>{models.engine.recognizer}</strong>, {models.engine.dim}-d embeddings, default threshold {models.engine.match_threshold}.
          {:else}
            <span class="err">No engine loaded: {models.engine_error ?? "unknown"}</span>
          {/if}
        </p>
        <table>
          <thead><tr><th>Model</th><th>Role</th><th>License</th><th>File</th><th>State</th><th></th></tr></thead>
          <tbody>
            {#each models.models as m (m.id)}
              <tr>
                <td><strong>{m.id}</strong>{#if m.source}<br /><span class="small muted">{m.source}</span>{/if}</td>
                <td>{m.role}</td>
                <td class="small">{m.license}</td>
                <td class="small mono">{m.file}</td>
                <td>
                  {#if m.active}<span class="badge match">active</span>{/if}
                  {#if m.present}<span class="badge">present</span>{:else}<span class="badge danger">missing</span>{/if}
                </td>
                <td class="num">
                  {#if !m.active}<button onclick={() => activate(m.id, m.role)} disabled={!m.present}>Activate</button>{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        <p class="small muted">Fetch runs <span class="mono">openbr model fetch</span> into the daemon's directory: pinned URLs, SHA-256 checked, then the daemon reloads. If the directory belongs to the service, run <span class="mono">sudo openbr model fetch</span> instead.</p>
        {#if fetchOutput}<pre class="out">{fetchOutput}</pre>{/if}
      {/if}
    </section>

    <section class="card stack">
      <div class="row">
        <h2>Jobs</h2>
        <span class="spacer"></span>
        <select bind:value={jobGallery} aria-label="Gallery for jobs">
          <option value="">All identities</option>
          {#each app.galleries as g (g.id)}<option value={g.name}>{g.name}</option>{/each}
        </select>
        <button onclick={() => start("calibrate")} disabled={!jobGallery} title="Pick a gallery first">Calibrate</button>
        <button onclick={() => start("refresh_prototypes")}>Refresh prototypes</button>
        <button onclick={() => start("reembed")}>Re-embed</button>
      </div>
      {#if jobsError}<p class="error-box small">{jobsError}</p>{/if}
      <table>
        <thead><tr><th>Job</th><th>State</th><th>Progress</th><th>Message</th><th>Started</th><th></th></tr></thead>
        <tbody>
          {#each jobs as j (j.id)}
            {const p = $derived(jobProgress(j))}
            <tr onclick={() => (open = open === j.id ? null : j.id)} class="click">
              <td><strong>{jobKind(j.kind)}</strong><br /><span class="mono small muted">{j.id}</span></td>
              <td><span class={`badge ${j.state}`}>{j.state}</span></td>
              <td>
                {#if j.state === "running" || j.state === "queued"}
                  <div class={["progress", { indeterminate: p == null }]}><div style:width={`${p ?? 0}%`}></div></div>
                  {#if p != null}<span class="small">{p}%</span>{/if}
                {:else if p != null}<span class="small">{p}%</span>{/if}
              </td>
              <td class="small">{j.error ?? j.message}</td>
              <td class="small muted">{ago(j.created)}</td>
              <td class="num">
                {#if j.kind === "recognize_video"}<button onclick={(e) => { e.stopPropagation(); show(j); }}>Show</button>{/if}
                {#if j.state === "running" || j.state === "queued"}<button class="danger" onclick={(e) => { e.stopPropagation(); cancel(j); }}>Cancel</button>{/if}
              </td>
            </tr>
            {#if open === j.id}
              <tr><td colspan="6"><pre class="out">{JSON.stringify({ params: j.params, result: j.result, error: j.error, events: j.events, updated: j.updated }, null, 2)}</pre></td></tr>
            {/if}
          {/each}
        </tbody>
      </table>
      {#if !jobs.length}<p class="muted small">No jobs yet.</p>{/if}
    </section>
  </div>
</div>

<style>
  .out {
    background: var(--panel-2);
    padding: 8px;
    border-radius: var(--radius);
    font-family: var(--mono);
    font-size: 12px;
    white-space: pre-wrap;
    margin: 0;
    max-height: 260px;
    overflow: auto;
  }
  .err {
    color: var(--danger);
  }
  .click {
    cursor: pointer;
  }
  p {
    margin: 0;
  }
</style>
