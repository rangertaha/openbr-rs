<script lang="ts">
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import { distinct, matches, prepend, summary } from "../lib/audit";
  import { dateTime, errorMessage } from "../lib/format";
  import { isTyping, keyName } from "../lib/keys";
  import { app } from "../lib/stores.svelte";
  import type { AuditEntry } from "../lib/types";

  const PAGE = 1000;
  const MAX = 20000;
  const ACTIONS = ["recognize", "recognize_video", "detect", "compare", "identity", "face", "gallery", "model", "job"];

  let action = $state("");
  let target = $state("");
  let operator = $state("");
  let client = $state("");
  let text = $state("");
  let live = $state(true);
  let entries = $state<AuditEntry[]>([]);
  let loading = $state(false);
  let truncated = $state(false);
  let error = $state("");
  let open = $state<number | null>(null);
  let textInput: HTMLInputElement;

  const shown = $derived(entries.filter((e) => matches(e, { operator, client, text })));
  const clients = $derived(distinct(entries, "client"));

  async function load() {
    loading = true;
    error = "";
    try {
      let all: AuditEntry[] = [];
      let after = 0;
      for (;;) {
        const page = await api.audit({ after, action, target, limit: PAGE });
        all = all.concat(page);
        if (page.length < PAGE || all.length >= MAX) {
          truncated = page.length === PAGE;
          break;
        }
        after = page[page.length - 1].seq;
      }
      entries = all.reverse();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      loading = false;
    }
  }

  async function poll() {
    if (!live || loading || !entries.length) return;
    try {
      const newer = await api.audit({ after: entries[0].seq, action, target, limit: PAGE });
      entries = prepend(entries, newer);
    } catch {
      /* the status bar shows a lost daemon */
    }
  }

  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    void action;
    void target;
    clearTimeout(timer);
    timer = setTimeout(load, 250);
    return () => clearTimeout(timer);
  });

  function onkeydown(e: KeyboardEvent) {
    if (app.help || app.about) return;
    const k = keyName(e);
    if (k === "f5") {
      load();
      e.preventDefault();
    } else if (k === "/" && !isTyping(e.target)) {
      textInput.focus();
      e.preventDefault();
    }
  }

  onMount(() => {
    const t = setInterval(poll, 4000);
    return () => clearInterval(t);
  });
</script>

<svelte:window {onkeydown} />

<div class="view">
  <div class="toolbar">
    <label class="field">Action
      <input list="audit-actions" bind:value={action} placeholder="any (prefix)" size="16" />
      <datalist id="audit-actions">{#each ACTIONS as a (a)}<option value={a}></option>{/each}</datalist>
    </label>
    <label class="field">Target<input bind:value={target} placeholder="exact id or gallery" size="22" /></label>
    <label class="field">Operator<input bind:value={operator} placeholder="any" size="12" /></label>
    <label class="field">Client
      <select bind:value={client}>
        <option value="">any</option>
        {#each clients as c (c)}<option value={c}>{c}</option>{/each}
      </select>
    </label>
    <label class="field">Text<input bind:this={textInput} bind:value={text} placeholder="source, detail...  ( / )" size="20" /></label>
    <span class="spacer"></span>
    <label class="check small"><input type="checkbox" bind:checked={live} /> Live</label>
    <button onclick={load} disabled={loading} title="F5">{loading ? "Loading..." : "Reload"}</button>
  </div>
  {#if error}<div class="error-box">{error}</div>{/if}
  <div class="content table-wrap">
    <p class="small muted">
      {shown.length} of {entries.length} entries{truncated ? ` (first ${MAX} only; narrow the action or target)` : ""}, newest first. Click a row for its details.
    </p>
    <table>
      <thead><tr><th class="num">Seq</th><th>Time</th><th>Action</th><th>Target</th><th>Operator</th><th>Client</th><th>Source</th><th>Detail</th></tr></thead>
      <tbody>
        {#each shown as e (e.seq)}
          <tr onclick={() => (open = open === e.seq ? null : e.seq)} class="click">
            <td class="num mono">{e.seq}</td>
            <td class="small nowrap">{dateTime(e.time)}</td>
            <td class="mono small">{e.action}</td>
            <td class="mono small">{e.target}</td>
            <td class="small nowrap" title={e.uid != null ? `uid ${e.uid}, pid ${e.pid ?? "-"}` : ""}>{e.operator}</td>
            <td class="small nowrap">{e.client}</td>
            <td class="small ellipsis" title={e.source}>{e.source}</td>
            <td class="small muted ellipsis">{summary(e.detail)}</td>
          </tr>
          {#if open === e.seq}
            <tr><td colspan="8"><pre>{JSON.stringify(e, null, 2)}</pre></td></tr>
          {/if}
        {/each}
      </tbody>
    </table>
  </div>
</div>

<style>
  .click {
    cursor: pointer;
  }
  .nowrap {
    white-space: nowrap;
  }
  .ellipsis {
    max-width: 260px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  pre {
    margin: 0;
    background: var(--panel-2);
    padding: 8px;
    border-radius: var(--radius);
    font-family: var(--mono);
    font-size: 12px;
    white-space: pre-wrap;
  }
  p {
    margin: 0 0 8px;
  }
</style>
