<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import { api, sourceUrl } from "../lib/api";
  import { ago, clock, decisionLabel, errorMessage, pose, poseHint, score } from "../lib/format";
  import { isTyping, keyName } from "../lib/keys";
  import { move, nextIndex, split, type QueueTab } from "../lib/queue";
  import { app, notify, notifyError, refreshStatus } from "../lib/stores.svelte";
  import type { Identity, QueueItem } from "../lib/types";
  import CandidateList from "../components/CandidateList.svelte";
  import FaceOverlay from "../components/FaceOverlay.svelte";
  import IdentityPicker from "../components/IdentityPicker.svelte";
  import Thumb from "../components/Thumb.svelte";

  const PAGE = 50;
  let gallery = $state(app.settings?.gallery ?? "");
  let items = $state<QueueItem[]>([]);
  let total = $state(0);
  let loading = $state(false);
  let error = $state("");
  let tab = $state<QueueTab>("pending");
  let sel = $state(0);
  let note = $state("");
  let assigning = $state(false);
  let working = $state(false);

  const groups = $derived(split(items));
  const list = $derived(groups[tab]);
  const item = $derived(list[sel] ?? null);

  async function load(append = false) {
    loading = true;
    try {
      const q = await api.reviewQueue(gallery, 5, PAGE, append ? items.length : 0);
      items = append ? [...items, ...q.items] : q.items;
      total = q.total;
      error = "";
      if (!append) {
        sel = 0;
        if (!groups.pending.length && groups.unlinked.length) tab = "unlinked";
      }
    } catch (e) {
      error = errorMessage(e);
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void gallery;
    load();
  });

  function drop(faceId: string) {
    const i = list.findIndex((x) => x.face.id === faceId);
    const len = list.length;
    items = items.filter((x) => x.face.id !== faceId);
    total = Math.max(0, total - 1);
    sel = Math.max(0, nextIndex(i, len));
    note = "";
    refreshStatus();
  }

  async function confirm(n = 0) {
    const it = item;
    const c = it?.candidates.candidates[n];
    if (!it || !c || working) return;
    working = true;
    try {
      await api.faceReview(it.face.id, c.identity_id, "confirm", note);
      notify(`Confirmed: ${c.name}`);
      drop(it.face.id);
    } catch (e) {
      notifyError(e);
    } finally {
      working = false;
    }
  }

  async function reject() {
    const it = item;
    const c = it?.candidates.candidates[0];
    if (!it || !c || working) return;
    working = true;
    try {
      await api.faceReview(it.face.id, c.identity_id, "reject", note);
      notify(`Rejected: not ${c.name}`);
      const rest = it.candidates.candidates.slice(1);
      const idx = items.findIndex((x) => x.face.id === it.face.id);
      const before = list.length;
      const pos = sel;
      items[idx] = { ...it, candidates: { ...it.candidates, candidates: rest, decision: rest[0]?.decision ?? "no_match" } };
      if (list.length < before) sel = Math.max(0, nextIndex(pos, before));
      note = "";
    } catch (e) {
      notifyError(e);
    } finally {
      working = false;
    }
  }

  async function assign(picked: Identity[]) {
    assigning = false;
    const it = item;
    const who = picked[0];
    if (!it || !who) return;
    try {
      await api.faceAssign(it.face.id, who.id, note);
      notify(`Assigned to ${who.name}`);
      drop(it.face.id);
    } catch (e) {
      notifyError(e);
    }
  }

  async function deleteFace() {
    const it = item;
    if (!it) return;
    const ok = await ask(`Delete face ${it.face.id} and its stored crop for good?`, { title: "Delete face", kind: "warning" });
    if (!ok) return;
    try {
      await api.faceDelete(it.face.id);
      drop(it.face.id);
    } catch (e) {
      notifyError(e);
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (assigning || app.help || app.about) return;
    const k = keyName(e);
    if (k === "f5") {
      load();
      e.preventDefault();
      return;
    }
    if (isTyping(e.target)) return;
    if (k === "j" || k === "arrowdown") sel = Math.max(0, move(sel, 1, list.length));
    else if (k === "k" || k === "arrowup") sel = Math.max(0, move(sel, -1, list.length));
    else if (k === "c") confirm(0);
    else if (/^[1-9]$/.test(k)) confirm(Number(k) - 1);
    else if (k === "r") reject();
    else if (k === "a" && item) assigning = true;
    else if (k === "s") sel = Math.max(0, move(sel, 1, list.length));
    else if (k === "delete" || k === "x") deleteFace();
    else if (k === "tab") {
      tab = tab === "pending" ? "unlinked" : "pending";
      sel = 0;
    } else return;
    e.preventDefault();
  }

  function openIdentity(id: string) {
    app.openIdentity = id;
    app.view = "identities";
  }

</script>

<svelte:window {onkeydown} />

<div class="view">
  <div class="toolbar">
    <div class="tabs" role="tablist">
      <button class={{ on: tab === "pending" }} role="tab" aria-selected={tab === "pending"} onclick={() => { tab = "pending"; sel = 0; }}>
        Pending matches <span class="badge">{groups.pending.length}</span>
      </button>
      <button class={{ on: tab === "unlinked" }} role="tab" aria-selected={tab === "unlinked"} onclick={() => { tab = "unlinked"; sel = 0; }}>
        Unlinked faces <span class="badge">{groups.unlinked.length}</span>
      </button>
    </div>
    <label class="field">Candidates from
      <select bind:value={gallery}>
        <option value="">Everyone</option>
        {#each app.galleries as g (g.id)}<option value={g.name}>{g.name}</option>{/each}
      </select>
    </label>
    <span class="spacer"></span>
    <span class="muted small">{items.length} of {total} unlinked faces loaded</span>
    <button onclick={() => load()} disabled={loading} title="F5">Reload</button>
  </div>
  {#if error}<div class="error-box">{error}</div>{/if}

  <div class="split review">
    <div class="list">
      {#each list as it, n (it.face.id)}
        {const top = $derived(it.candidates.candidates[0])}
        <button class={["row-item", { sel: n === sel }]} onclick={() => (sel = n)}>
          <Thumb face={it.face.id} size="small" />
          <span class="grow">
            <span class="ellipsis">{it.face.source.name}</span>
            <span class="small muted">{ago(it.face.created)}{it.face.source.timestamp_ms != null ? ` at ${clock(it.face.source.timestamp_ms)}` : ""}</span>
          </span>
          {#if top}
            <span class="small right">
              {top.name}<br /><span class={`badge ${top.decision}`}>{score(top.score)}</span>
            </span>
          {/if}
        </button>
      {:else}
        <div class="empty">
          {#if loading}Loading...{:else if tab === "pending"}No pending matches.{:else}No unlinked faces.{/if}
        </div>
      {/each}
      {#if items.length < total}
        <div style="padding: 10px"><button onclick={() => load(true)} disabled={loading}>Load more</button></div>
      {/if}
    </div>

    <aside class="side">
      {#if item}
        {const f = $derived(item.face)}
        <div class="stack">
          <div class="row top">
            <Thumb face={f.id} size="large" />
            <div class="grow">
              <h2 class="ellipsis" title={f.source.name}>{f.source.name}</h2>
              <p class="small muted">
                <span class="mono">{f.id}</span><br />
                {f.source.kind}{f.source.timestamp_ms != null ? ` at ${clock(f.source.timestamp_ms)}` : ""}, {ago(f.created)}<br />
                quality {score(f.quality)}, pose <span class="mono">{pose(f.pose)}</span> ({poseHint(f.pose)})
              </p>
              <p class="small">
                <span class={`badge ${item.candidates.decision}`}>{decisionLabel(item.candidates.decision)}</span>
                <span class="muted">threshold {score(item.candidates.thresholds.threshold)}{item.candidates.thresholds.calibrated ? " (calibrated)" : ""}</span>
              </p>
            </div>
          </div>
          {#if f.source.stored}
            <div class="frame">
              <FaceOverlay
                src={sourceUrl(f.id)}
                faces={[{ face: { bbox: f.bbox, landmarks: f.landmarks, pose: f.pose, score: f.det_score }, decision: item.candidates.decision, label: "" }]}
                selected={0}
              />
            </div>
          {/if}
          <CandidateList candidates={item.candidates.candidates} numbered onopen={openIdentity} />
          <input bind:value={note} placeholder="Note for the review record (optional)" aria-label="Review note" />
          <div class="row">
            <button class="primary" onclick={() => confirm(0)} disabled={!item.candidates.candidates.length || working}>Confirm top <kbd>C</kbd></button>
            <button onclick={reject} disabled={!item.candidates.candidates.length || working}>Reject top <kbd>R</kbd></button>
            <button onclick={() => (assigning = true)}>Assign... <kbd>A</kbd></button>
            <button onclick={() => (sel = Math.max(0, move(sel, 1, list.length)))}>Skip <kbd>S</kbd></button>
            <button class="danger" onclick={deleteFace}>Delete face</button>
          </div>
          <p class="small muted">Confirming links the face and records the review; reviews feed calibration. A match is a recommendation, not proof.</p>
        </div>
      {:else}
        <div class="empty">Nothing to review.</div>
      {/if}
    </aside>
  </div>
</div>

{#if assigning && item}
  <IdentityPicker title="Assign face to" onpick={assign} onclose={() => (assigning = false)} />
{/if}

<style>
  .review {
    grid-template-columns: minmax(280px, 380px) 1fr;
  }
  .tabs {
    display: flex;
    gap: 4px;
  }
  .tabs button.on {
    background: var(--panel-2);
    font-weight: 600;
    border-color: var(--accent);
  }
  .list {
    display: flex;
    flex-direction: column;
    padding: 6px;
    gap: 3px;
  }
  .row-item {
    display: flex;
    align-items: center;
    gap: 8px;
    text-align: left;
    border-color: transparent;
    background: none;
  }
  .row-item.sel {
    background: var(--panel-2);
    border-color: var(--focus);
  }
  .grow {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .right {
    text-align: right;
  }
  .ellipsis {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .top {
    align-items: flex-start;
    flex-wrap: nowrap;
  }
  .frame {
    height: 260px;
    background: var(--bg);
    border-radius: var(--radius);
  }
  p {
    margin: 0 0 4px;
  }
</style>
