<script lang="ts">
  import { onMount } from "svelte";
  import { api } from "../lib/api";
  import { ago, errorMessage } from "../lib/format";
  import type { Face, Identity } from "../lib/types";
  import Modal from "./Modal.svelte";
  import Thumb from "./Thumb.svelte";

  let { identity, ondone, onclose }: { identity: Identity; ondone: (i: Identity) => void; onclose: () => void } = $props();

  let faces = $state<Face[]>([]);
  let total = $state(0);
  let chosen = $state<string[]>([]);
  let error = $state("");
  let saving = $state(false);

  onMount(async () => {
    try {
      const page = await api.faces(null, true, 120, 0);
      faces = page.items;
      total = page.total;
    } catch (e) {
      error = errorMessage(e);
    }
  });

  function toggle(id: string) {
    chosen = chosen.includes(id) ? chosen.filter((c) => c !== id) : [...chosen, id];
  }

  async function attach() {
    saving = true;
    try {
      ondone(await api.identityAttach(identity.id, chosen));
    } catch (e) {
      error = errorMessage(e);
    } finally {
      saving = false;
    }
  }
</script>

<Modal title={`Attach unlinked faces to ${identity.name}`} {onclose} wide>
  <p class="small muted">{total} unlinked faces{total > faces.length ? `, newest ${faces.length} shown` : ""}. Attaching links them without a review record; use the review queue to confirm a recommended match.</p>
  {#if error}<p class="error-box small">{error}</p>{/if}
  <div class="grid">
    {#each faces as f (f.id)}
      <button class={["pick", { chosen: chosen.includes(f.id) }]} onclick={() => toggle(f.id)} aria-pressed={chosen.includes(f.id)} title={f.source.name}>
        <Thumb face={f.id} />
        <span class="small ellipsis">{f.source.name}</span>
        <span class="small muted">{ago(f.created)}</span>
      </button>
    {:else}
      <p class="muted">No unlinked faces.</p>
    {/each}
  </div>
  {#snippet footer()}
    <button onclick={onclose}>Cancel</button>
    <button class="primary" disabled={!chosen.length || saving} onclick={attach}>Attach {chosen.length}</button>
  {/snippet}
</Modal>

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(96px, 1fr));
    gap: 8px;
  }
  .pick {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    padding: 6px;
    overflow: hidden;
  }
  .pick.chosen {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 2px var(--accent);
  }
  .ellipsis {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  p {
    margin: 0;
  }
</style>
