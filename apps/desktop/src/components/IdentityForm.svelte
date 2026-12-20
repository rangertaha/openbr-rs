<script lang="ts">
  import { untrack } from "svelte";
  import { api } from "../lib/api";
  import { errorMessage, parseMetadata, parseTags } from "../lib/format";
  import { app } from "../lib/stores.svelte";
  import type { Identity } from "../lib/types";
  import Modal from "./Modal.svelte";

  let { identity = null, onsaved, onclose }: {
    identity?: Identity | null;
    onsaved: (i: Identity) => void;
    onclose: () => void;
  } = $props();

  const start = untrack(() => identity);
  let name = $state(start?.name ?? "");
  let externalId = $state(start?.external_id ?? "");
  let tags = $state(start?.tags.join(", ") ?? "");
  let metadata = $state(start && Object.keys(start.metadata ?? {}).length ? JSON.stringify(start.metadata, null, 2) : "");
  let galleries = $state<string[]>(app.settings?.gallery && !start ? [app.settings.gallery] : []);
  let error = $state("");
  let saving = $state(false);

  async function save(e: Event) {
    e.preventDefault();
    const meta = parseMetadata(metadata);
    if (!meta.ok) {
      error = meta.error;
      return;
    }
    if (!name.trim()) {
      error = "a name is required";
      return;
    }
    saving = true;
    try {
      const saved = identity
        ? await api.identityUpdate(identity.id, {
            name: name.trim(),
            external_id: externalId.trim(),
            tags: parseTags(tags),
            metadata: meta.value,
          })
        : await api.identityCreate({
            name: name.trim(),
            external_id: externalId.trim() || null,
            tags: parseTags(tags),
            metadata: meta.value,
            galleries,
          });
      onsaved(saved);
    } catch (err) {
      error = errorMessage(err);
    } finally {
      saving = false;
    }
  }
</script>

<Modal title={identity ? `Edit ${identity.name}` : "New identity"} {onclose}>
  <form id="identity-form" class="stack" onsubmit={save}>
    <label class="field">Name<input bind:value={name} required /></label>
    <label class="field">External id (unique, optional)<input bind:value={externalId} placeholder="E-1001" /></label>
    <label class="field">Tags, comma separated<input bind:value={tags} placeholder="staff, night shift" /></label>
    {#if !identity && app.galleries.length}
      <fieldset>
        <legend class="small muted">Galleries</legend>
        {#each app.galleries as g (g.id)}
          <label class="check"><input type="checkbox" value={g.name} bind:group={galleries} /> {g.name}</label>
        {/each}
      </fieldset>
    {/if}
    <label class="field">Metadata (JSON object)<textarea rows="4" bind:value={metadata} placeholder={'{"department": "facilities"}'}></textarea></label>
    {#if error}<p class="error-box small">{error}</p>{/if}
  </form>
  {#snippet footer()}
    <button onclick={onclose}>Cancel</button>
    <button class="primary" type="submit" form="identity-form" disabled={saving}>{identity ? "Save" : "Create"}</button>
  {/snippet}
</Modal>

<style>
  fieldset {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
  }
  p {
    margin: 0;
  }
</style>
