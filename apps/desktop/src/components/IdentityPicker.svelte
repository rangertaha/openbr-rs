<script lang="ts">
  import { api } from "../lib/api";
  import { errorMessage } from "../lib/format";
  import type { Identity } from "../lib/types";
  import Modal from "./Modal.svelte";

  let { title, action = "Choose", exclude = [], multiple = false, onpick, onclose }: {
    title: string;
    action?: string;
    exclude?: string[];
    multiple?: boolean;
    onpick: (ids: Identity[]) => void;
    onclose: () => void;
  } = $props();

  let q = $state("");
  let items = $state<Identity[]>([]);
  let error = $state("");
  let active = $state(0);
  let chosen = $state<Identity[]>([]);
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function search() {
    try {
      const page = await api.identities(q, "", 30, 0);
      items = page.items.filter((i) => !exclude.includes(i.id));
      active = 0;
      error = "";
    } catch (e) {
      error = errorMessage(e);
    }
  }

  $effect(() => {
    void q;
    clearTimeout(timer);
    timer = setTimeout(search, 150);
    return () => clearTimeout(timer);
  });

  function toggle(i: Identity) {
    if (!multiple) {
      onpick([i]);
      return;
    }
    chosen = chosen.some((c) => c.id === i.id) ? chosen.filter((c) => c.id !== i.id) : [...chosen, i];
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "ArrowDown") {
      active = Math.min(items.length - 1, active + 1);
      e.preventDefault();
    } else if (e.key === "ArrowUp") {
      active = Math.max(0, active - 1);
      e.preventDefault();
    } else if (e.key === "Enter" && items[active]) {
      if (multiple && (e.ctrlKey || e.metaKey) && chosen.length) onpick(chosen);
      else toggle(items[active]);
      e.preventDefault();
    }
  }
</script>

<Modal {title} {onclose}>
  <input placeholder="Search by name, external id or tag" bind:value={q} {onkeydown} aria-label="Search identities" />
  {#if error}<p class="error-box small">{error}</p>{/if}
  <div class="list" role="listbox" aria-multiselectable={multiple}>
    {#each items as i, n (i.id)}
      <button
        role="option"
        aria-selected={chosen.some((c) => c.id === i.id)}
        class={["opt", { active: n === active, chosen: chosen.some((c) => c.id === i.id) }]}
        onclick={() => toggle(i)}
      >
        <span>{i.name}</span>
        <span class="muted small">{i.external_id ?? ""} {i.faces} faces</span>
      </button>
    {:else}
      <p class="muted small">No identities found.</p>
    {/each}
  </div>
  {#snippet footer()}
    <button onclick={onclose}>Cancel</button>
    {#if multiple}
      <button class="primary" disabled={!chosen.length} onclick={() => onpick(chosen)}>{action} ({chosen.length})</button>
    {/if}
  {/snippet}
</Modal>

<style>
  .list {
    display: flex;
    flex-direction: column;
    max-height: 320px;
    overflow: auto;
    gap: 2px;
  }
  .opt {
    display: flex;
    justify-content: space-between;
    border: none;
    text-align: left;
    background: none;
  }
  .opt.active {
    background: var(--panel-2);
  }
  .opt.chosen {
    box-shadow: inset 3px 0 0 var(--accent);
    font-weight: 600;
  }
</style>
