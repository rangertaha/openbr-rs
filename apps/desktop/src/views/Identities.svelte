<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import { api } from "../lib/api";
  import { IMAGE_EXTENSIONS, ago, baseName, clock, dateTime, errorMessage, mediaKind, pose, score } from "../lib/format";
  import { isTyping, keyName } from "../lib/keys";
  import { move } from "../lib/queue";
  import { app, notify, notifyError, refreshGalleries, refreshStatus } from "../lib/stores.svelte";
  import type { EnrollOutcome, Face, Identity, IdentityDetail } from "../lib/types";
  import AttachFaces from "../components/AttachFaces.svelte";
  import FaceSource from "../components/FaceSource.svelte";
  import IdentityForm from "../components/IdentityForm.svelte";
  import IdentityPicker from "../components/IdentityPicker.svelte";
  import Thumb from "../components/Thumb.svelte";

  const PAGE = 100;
  let q = $state("");
  let gallery = $state("");
  let items = $state<Identity[]>([]);
  let total = $state(0);
  let loading = $state(false);
  let error = $state("");
  let sel = $state(-1);
  let search: HTMLInputElement;

  let detail = $state<IdentityDetail | null>(null);
  let detailError = $state("");
  let form = $state<"new" | "edit" | null>(null);
  let merging = $state(false);
  let attaching = $state(false);
  let viewing = $state<Face | null>(null);
  let allowTurned = $state(false);
  let enrolling = $state(false);
  let enrollResults = $state<EnrollOutcome[]>([]);
  let dragging = $state(false);

  const sightings = $derived(detail?.faces.filter((f) => f.source.kind === "video" || f.track) ?? []);

  async function load(append = false) {
    loading = true;
    try {
      const page = await api.identities(q, gallery, PAGE, append ? items.length : 0);
      items = append ? [...items, ...page.items] : page.items;
      total = page.total;
      error = "";
      if (!append && sel >= items.length) sel = items.length ? 0 : -1;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      loading = false;
    }
  }

  async function openDetail(id: string) {
    detailError = "";
    enrollResults = [];
    try {
      detail = await api.identityGet(id);
    } catch (e) {
      detail = null;
      detailError = errorMessage(e);
    }
  }

  function select(i: number) {
    sel = i;
    if (items[i]) openDetail(items[i].id);
  }

  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    void q;
    void gallery;
    clearTimeout(timer);
    timer = setTimeout(() => load(), 200);
    return () => clearTimeout(timer);
  });

  function replaceItem(i: Identity) {
    const n = items.findIndex((x) => x.id === i.id);
    if (n >= 0) items[n] = i;
  }

  async function saved(i: Identity) {
    const created = form === "new";
    form = null;
    notify(created ? `Created ${i.name}` : `Saved ${i.name}`);
    if (created) {
      await load();
      const n = items.findIndex((x) => x.id === i.id);
      sel = n;
      refreshStatus();
      refreshGalleries();
    } else replaceItem(i);
    openDetail(i.id);
  }

  async function remove() {
    if (!detail) return;
    const i = detail.identity;
    const ok = await ask(`Delete ${i.name}? Its ${i.faces} faces stay, unlinked, in the review queue.`, { title: "Delete identity", kind: "warning" });
    if (!ok) return;
    try {
      await api.identityDelete(i.id);
      notify(`Deleted ${i.name}`);
      detail = null;
      await load();
      refreshStatus();
    } catch (e) {
      notifyError(e);
    }
  }

  async function merge(from: Identity[]) {
    merging = false;
    if (!detail || !from.length) return;
    const into = detail.identity;
    const names = from.map((f) => f.name).join(", ");
    const ok = await ask(`Merge ${names} into ${into.name}? Their faces and galleries move to ${into.name} and they are deleted.`, { title: "Merge identities", kind: "warning" });
    if (!ok) return;
    try {
      const merged = await api.identityMerge(into.id, from.map((f) => f.id));
      notify(`Merged ${from.length} into ${merged.name}`);
      await load();
      openDetail(merged.id);
    } catch (e) {
      notifyError(e);
    }
  }

  async function enroll(paths: string[]) {
    if (!detail || !paths.length) return;
    const images = paths.filter((p) => mediaKind(p) === "image");
    if (!images.length) {
      notify("Enroll takes photos (JPEG, PNG, WebP...)", "error");
      return;
    }
    enrolling = true;
    try {
      enrollResults = await api.identityEnroll(detail.identity.id, images, allowTurned);
      const ok = enrollResults.filter((r) => r.enrolled).length;
      notify(`Enrolled ${ok} of ${images.length} photos into ${detail.identity.name}`, ok ? "info" : "error");
      const keep = enrollResults;
      await openDetail(detail.identity.id);
      enrollResults = keep;
      if (detail) replaceItem(detail.identity);
      refreshStatus();
    } catch (e) {
      notifyError(e);
    } finally {
      enrolling = false;
    }
  }

  async function pickPhotos() {
    const r = await open({ multiple: true, filters: [{ name: "Photos", extensions: IMAGE_EXTENSIONS }] });
    if (Array.isArray(r)) enroll(r);
    else if (typeof r === "string") enroll([r]);
  }

  async function detach(f: Face) {
    if (!detail) return;
    try {
      const i = await api.identityDetach(detail.identity.id, f.id);
      notify(`Detached ${f.id}; it is back in the review queue`);
      replaceItem(i);
      openDetail(i.id);
    } catch (e) {
      notifyError(e);
    }
  }

  async function deleteFace(f: Face) {
    const ok = await ask(`Delete face ${f.id} and its stored crop for good?`, { title: "Delete face", kind: "warning" });
    if (!ok || !detail) return;
    try {
      await api.faceDelete(f.id);
      openDetail(detail.identity.id);
      refreshStatus();
    } catch (e) {
      notifyError(e);
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (form || merging || attaching || viewing || app.help || app.about) return;
    const k = keyName(e);
    if (k === "f5") {
      load();
      e.preventDefault();
      return;
    }
    if (isTyping(e.target)) {
      if (k === "arrowdown" && e.target === search) {
        select(move(sel, 1, items.length));
        e.preventDefault();
      }
      return;
    }
    if (k === "/") {
      search.focus();
      e.preventDefault();
    } else if (k === "n") {
      form = "new";
      e.preventDefault();
    } else if (k === "j" || k === "arrowdown") {
      select(move(sel, 1, items.length));
      e.preventDefault();
    } else if (k === "k" || k === "arrowup") {
      select(move(sel, -1, items.length));
      e.preventDefault();
    } else if (k === "enter" && sel >= 0) {
      select(sel);
    } else if (k === "e" && detail) {
      form = "edit";
      e.preventDefault();
    } else if (k === "delete" && detail) {
      remove();
    }
  }

  onMount(() => {
    if (app.openIdentity) {
      openDetail(app.openIdentity);
      app.openIdentity = null;
    }
    const un = getCurrentWebview().onDragDropEvent((e) => {
      if (!detail) return;
      if (e.payload.type === "enter" || e.payload.type === "over") dragging = true;
      else if (e.payload.type === "leave") dragging = false;
      else if (e.payload.type === "drop") {
        dragging = false;
        enroll(e.payload.paths);
      }
    });
    return () => {
      un.then((f) => f());
    };
  });
</script>

<svelte:window {onkeydown} />

<div class="view">
  <div class="toolbar">
    <input bind:this={search} bind:value={q} placeholder="Search name, external id or tag  ( / )" size="34" aria-label="Search identities" />
    <select bind:value={gallery} aria-label="Gallery">
      <option value="">All galleries</option>
      {#each app.galleries as g (g.id)}<option value={g.name}>{g.name}</option>{/each}
    </select>
    <span class="muted small">{total} identities</span>
    <span class="spacer"></span>
    <button class="primary" onclick={() => (form = "new")} title="N">New identity</button>
  </div>
  {#if error}<div class="error-box">{error}</div>{/if}
  <div class="split">
    <div>
      <table>
        <thead><tr><th>Name</th><th>External id</th><th class="num">Faces</th><th>Galleries</th><th>Tags</th><th>Updated</th></tr></thead>
        <tbody>
          {#each items as i, n (i.id)}
            <tr class={{ selected: detail?.identity.id === i.id, cursor: n === sel }} onclick={() => select(n)}>
              <td><strong>{i.name}</strong></td>
              <td class="mono">{i.external_id ?? ""}</td>
              <td class="num">{i.faces}</td>
              <td class="small">{i.galleries.join(", ")}</td>
              <td class="small">{#each i.tags as t (t)}<span class="badge">{t}</span> {/each}</td>
              <td class="small muted">{ago(i.updated)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if !loading && items.length === 0}
        <div class="empty">{q || gallery ? "No identities match." : "No identities yet. Press N to create one, then enroll photos."}</div>
      {/if}
      {#if items.length < total}
        <div class="row" style="padding: 10px"><button onclick={() => load(true)} disabled={loading}>Load more ({total - items.length})</button></div>
      {/if}
    </div>

    <aside class={["side", { dragging }]}>
      {#if detailError}
        <p class="error-box">{detailError}</p>
      {:else if detail}
        {const i = $derived(detail.identity)}
        <div class="stack">
          <div>
            <h1>{i.name}</h1>
            <p class="muted small"><span class="mono">{i.id}</span>{#if i.external_id}, external id <span class="mono">{i.external_id}</span>{/if}</p>
            <p class="small">
              {#each i.galleries as g (g)}<span class="badge">{g}</span> {/each}
              {#each i.tags as t (t)}<span class="badge">#{t}</span> {/each}
            </p>
            {#if Object.keys(i.metadata ?? {}).length}
              <pre class="meta">{JSON.stringify(i.metadata, null, 2)}</pre>
            {/if}
            <p class="small muted">created {dateTime(i.created)}, updated {dateTime(i.updated)}</p>
          </div>
          <div class="row">
            <button onclick={() => (form = "edit")} title="E">Edit</button>
            <button onclick={pickPhotos} disabled={enrolling}>{enrolling ? "Enrolling..." : "Enroll photos"}</button>
            <button onclick={() => (attaching = true)}>Attach faces</button>
            <button onclick={() => (merging = true)}>Merge into this</button>
            <button class="danger" onclick={remove} title="Delete">Delete</button>
          </div>
          <label class="check small"><input type="checkbox" bind:checked={allowTurned} /> Enroll turned faces too (past the daemon's pose limits)</label>
          <p class="muted small">Drop photos here to enroll them.</p>

          {#if enrollResults.length}
            <div class="card small">
              {#each enrollResults as r (r.file)}
                <div>
                  <strong>{baseName(r.file)}</strong>:
                  {#if r.enrolled}
                    quality {score(r.enrolled.face.quality)}, pose <span class="mono">{pose(r.enrolled.face.pose)}</span>
                    {#each r.enrolled.warnings as w (w)}<span class="warn"> {w}</span>{/each}
                  {:else}
                    <span class="err">{r.error?.message}</span>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}

          <h3>Faces ({detail.total_faces})</h3>
          <div class="faces">
            {#each detail.faces as f (f.id)}
              <div class={["face", { outlier: f.outlier }]}>
                <button class="link" onclick={() => (viewing = f)} title="Show the source"><Thumb face={f.id} size="large" title={f.source.name} /></button>
                <span class="small ellipsis" title={f.source.name}>{f.source.name}</span>
                <span class="small muted">q {score(f.quality)} <span class="mono">{pose(f.pose)}</span></span>
                {#if f.outlier}<span class="badge danger" title="Far from this identity's other faces; left out of search">outlier</span>{/if}
                <span class="row small">
                  <button class="link" onclick={() => detach(f)}>detach</button>
                  <button class="link" onclick={() => deleteFace(f)}>delete</button>
                </span>
              </div>
            {:else}
              <p class="muted small">No faces yet: enroll photos or attach faces from the review queue.</p>
            {/each}
          </div>

          {#if sightings.length}
            <h3>Sightings</h3>
            <table>
              <thead><tr><th>When</th><th>Source</th><th>At</th></tr></thead>
              <tbody>
                {#each sightings as f (f.id)}
                  <tr onclick={() => (viewing = f)} class="click">
                    <td class="small">{dateTime(f.created)}</td>
                    <td class="small ellipsis">{f.source.name}</td>
                    <td class="small mono">{f.source.timestamp_ms != null ? clock(f.source.timestamp_ms) : "-"}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        </div>
      {:else}
        <div class="empty">Select an identity, or press <kbd>N</kbd> to create one.</div>
      {/if}
    </aside>
  </div>
</div>

{#if form}
  <IdentityForm identity={form === "edit" ? detail?.identity : null} onsaved={saved} onclose={() => (form = null)} />
{/if}
{#if merging && detail}
  <IdentityPicker
    title={`Merge into ${detail.identity.name}`}
    action="Merge"
    multiple
    exclude={[detail.identity.id]}
    onpick={merge}
    onclose={() => (merging = false)}
  />
{/if}
{#if attaching && detail}
  <AttachFaces
    identity={detail.identity}
    ondone={(i) => {
      attaching = false;
      replaceItem(i);
      openDetail(i.id);
      refreshStatus();
    }}
    onclose={() => (attaching = false)}
  />
{/if}
{#if viewing}<FaceSource face={viewing} onclose={() => (viewing = null)} />{/if}

<style>
  tbody tr {
    cursor: pointer;
  }
  tr.cursor td:first-child {
    box-shadow: inset 3px 0 0 var(--focus);
  }
  .side.dragging {
    outline: 2px dashed var(--accent);
    outline-offset: -6px;
  }
  .faces {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(118px, 1fr));
    gap: 10px;
  }
  .face {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .face.outlier :global(.thumb) {
    opacity: 0.55;
  }
  .ellipsis {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 180px;
  }
  .meta {
    background: var(--panel-2);
    padding: 6px 8px;
    border-radius: var(--radius);
    font-family: var(--mono);
    font-size: 12px;
    margin: 6px 0;
  }
  .warn {
    color: var(--possible);
  }
  .err {
    color: var(--danger);
  }
  .click {
    cursor: pointer;
  }
  p {
    margin: 0 0 4px;
  }
</style>
