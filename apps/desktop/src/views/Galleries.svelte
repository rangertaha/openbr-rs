<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import { api } from "../lib/api";
  import { dateTime, errorMessage, score } from "../lib/format";
  import { isTyping, keyName } from "../lib/keys";
  import { move } from "../lib/queue";
  import { app, notify, notifyError, refreshGalleries, refreshStatus } from "../lib/stores.svelte";
  import type { Gallery, Identity } from "../lib/types";
  import IdentityPicker from "../components/IdentityPicker.svelte";
  import Modal from "../components/Modal.svelte";

  let selId = $state<string | null>(null);
  let members = $state<Identity[]>([]);
  let membersTotal = $state(0);
  let creating = $state(false);
  let adding = $state(false);
  let newName = $state("");
  let newDesc = $state("");
  let formError = $state("");
  let description = $state("");
  let threshold = $state<number | null>(null);
  let possible = $state<number | null>(null);
  let fmr = $state(0.001);

  const list = $derived(app.galleries);
  const gallery = $derived(list.find((g) => g.id === selId) ?? null);

  async function loadMembers(g: Gallery) {
    try {
      const page = await api.identities("", g.name, 500, 0);
      members = page.items;
      membersTotal = page.total;
    } catch (e) {
      notifyError(e);
    }
  }

  function select(g: Gallery | undefined) {
    if (!g) return;
    selId = g.id;
    description = g.description;
    threshold = g.thresholds.threshold;
    possible = g.thresholds.possible;
    loadMembers(g);
  }

  async function reload() {
    await refreshGalleries();
    if (gallery) select(gallery);
  }

  async function create(e: Event) {
    e.preventDefault();
    try {
      const g = await api.galleryCreate(newName.trim(), newDesc.trim());
      creating = false;
      newName = "";
      newDesc = "";
      formError = "";
      await refreshGalleries();
      refreshStatus();
      select(app.galleries.find((x) => x.id === g.id));
      notify(`Created gallery ${g.name}`);
    } catch (err) {
      formError = errorMessage(err);
    }
  }

  async function save() {
    if (!gallery) return;
    const patch: { description?: string; threshold?: number; possible?: number } = {};
    if (description !== gallery.description) patch.description = description;
    if (threshold != null && Math.abs(threshold - gallery.thresholds.threshold) > 1e-6) patch.threshold = threshold;
    if (possible != null && Math.abs(possible - gallery.thresholds.possible) > 1e-6) patch.possible = possible;
    if (!Object.keys(patch).length) return;
    if (patch.threshold != null && gallery.thresholds.calibrated) {
      const ok = await ask("Setting the threshold by hand clears this gallery's calibration. Go on?", { title: "Threshold", kind: "warning" });
      if (!ok) return;
    }
    try {
      await api.galleryUpdate(gallery.id, patch);
      notify(`Saved ${gallery.name}`);
      reload();
    } catch (e) {
      notifyError(e);
    }
  }

  async function remove() {
    if (!gallery) return;
    const ok = await ask(`Delete gallery ${gallery.name}? Its ${gallery.members} identities stay.`, { title: "Delete gallery", kind: "warning" });
    if (!ok) return;
    try {
      await api.galleryDelete(gallery.id);
      selId = null;
      members = [];
      await refreshGalleries();
      refreshStatus();
    } catch (e) {
      notifyError(e);
    }
  }

  async function add(ids: Identity[]) {
    adding = false;
    if (!gallery || !ids.length) return;
    try {
      await api.galleryAdd(gallery.id, ids.map((i) => i.id));
      notify(`Added ${ids.length} to ${gallery.name}`);
      reload();
    } catch (e) {
      notifyError(e);
    }
  }

  async function removeMember(i: Identity) {
    if (!gallery) return;
    try {
      await api.galleryRemove(gallery.id, i.id);
      reload();
    } catch (e) {
      notifyError(e);
    }
  }

  async function calibrate() {
    if (!gallery) return;
    try {
      const j = await api.jobStart({ kind: "calibrate", gallery: gallery.name, target_fmr: fmr });
      notify(`Calibration started (${j.id}); follow it in Models and jobs`);
    } catch (e) {
      notifyError(e);
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (creating || adding || app.help || app.about || isTyping(e.target)) return;
    const k = keyName(e);
    const i = list.findIndex((g) => g.id === selId);
    if (k === "n") creating = true;
    else if (k === "f5") reload();
    else if (k === "j" || k === "arrowdown") select(list[move(i, 1, list.length)]);
    else if (k === "k" || k === "arrowup") select(list[move(i, -1, list.length)]);
    else return;
    e.preventDefault();
  }
</script>

<svelte:window {onkeydown} />

<div class="view">
  <div class="toolbar">
    <h1>Galleries</h1>
    <span class="muted small">Watchlists that scope searches, each with its own thresholds.</span>
    <span class="spacer"></span>
    <button onclick={reload} title="F5">Reload</button>
    <button class="primary" onclick={() => (creating = true)} title="N">New gallery</button>
  </div>
  <div class="split">
    <div>
      <table>
        <thead><tr><th>Name</th><th>Description</th><th class="num">Members</th><th class="num">Match</th><th class="num">Possible</th><th>Calibrated</th></tr></thead>
        <tbody>
          {#each list as g (g.id)}
            <tr class={{ selected: g.id === selId }} onclick={() => select(g)}>
              <td><strong>{g.name}</strong></td>
              <td class="small">{g.description}</td>
              <td class="num">{g.members}</td>
              <td class="num mono">{score(g.thresholds.threshold)}</td>
              <td class="num mono">{score(g.thresholds.possible)}</td>
              <td>{#if g.thresholds.calibrated}<span class="badge match">yes</span>{:else}<span class="muted small">default</span>{/if}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if !list.length}<div class="empty">No galleries yet. Press N to create one.</div>{/if}
    </div>
    <aside class="side">
      {#if gallery}
        <div class="stack">
          <div>
            <h1>{gallery.name}</h1>
            <p class="small muted"><span class="mono">{gallery.id}</span>, created {dateTime(gallery.created)}</p>
          </div>
          <label class="field">Description<input bind:value={description} /></label>
          <div class="row">
            <label class="field">Match threshold<input type="number" step="0.001" min="-1" max="1" bind:value={threshold} style="width: 110px" /></label>
            <label class="field">Possible threshold<input type="number" step="0.001" min="-1" max="1" bind:value={possible} style="width: 110px" /></label>
            <button onclick={save}>Save</button>
          </div>
          {#if gallery.calibration}
            <details>
              <summary class="small">Calibration</summary>
              <pre class="small mono">{JSON.stringify(gallery.calibration, null, 2)}</pre>
            </details>
          {/if}
          <div class="row">
            <label class="field">Target false match rate<input type="number" step="0.0001" min="0.00001" max="0.5" bind:value={fmr} style="width: 110px" /></label>
            <button onclick={calibrate}>Calibrate</button>
            <span class="spacer"></span>
            <button class="danger" onclick={remove}>Delete gallery</button>
          </div>
          <div class="row">
            <h3>Members ({membersTotal})</h3>
            <span class="spacer"></span>
            <button onclick={() => (adding = true)}>Add identities</button>
          </div>
          <table>
            <tbody>
              {#each members as m (m.id)}
                <tr>
                  <td><button class="link" onclick={() => { app.openIdentity = m.id; app.view = "identities"; }}>{m.name}</button></td>
                  <td class="mono small">{m.external_id ?? ""}</td>
                  <td class="small num">{m.faces} faces</td>
                  <td class="num"><button class="link" onclick={() => removeMember(m)}>remove</button></td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {:else}
        <div class="empty">Select a gallery.</div>
      {/if}
    </aside>
  </div>
</div>

{#if creating}
  <Modal title="New gallery" onclose={() => (creating = false)}>
    <form id="gallery-form" class="stack" onsubmit={create}>
      <label class="field">Name (letters, digits, _ - .)<input bind:value={newName} required pattern="[A-Za-z0-9_.\-]+" /></label>
      <label class="field">Description<input bind:value={newDesc} /></label>
      {#if formError}<p class="error-box small">{formError}</p>{/if}
    </form>
    {#snippet footer()}
      <button onclick={() => (creating = false)}>Cancel</button>
      <button class="primary" type="submit" form="gallery-form">Create</button>
    {/snippet}
  </Modal>
{/if}
{#if adding && gallery}
  <IdentityPicker title={`Add to ${gallery.name}`} action="Add" multiple exclude={members.map((m) => m.id)} onpick={add} onclose={() => (adding = false)} />
{/if}

<style>
  tbody tr {
    cursor: pointer;
  }
  pre {
    background: var(--panel-2);
    padding: 8px;
    border-radius: var(--radius);
    overflow: auto;
  }
  p {
    margin: 0;
  }
</style>
