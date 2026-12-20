<script lang="ts">
  import { dismiss, notices } from "../lib/stores.svelte";
</script>

<div class="notices" aria-live="polite">
  {#each notices as n (n.id)}
    <button class={["notice", { error: n.kind === "error" }]} onclick={() => dismiss(n.id)}>{n.text}</button>
  {/each}
</div>

<style>
  .notices {
    position: fixed;
    right: 16px;
    bottom: 40px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    z-index: 60;
    max-width: 420px;
  }
  .notice {
    text-align: left;
    white-space: normal;
    box-shadow: var(--shadow);
    border-left: 4px solid var(--accent);
    padding: 9px 12px;
  }
  .notice.error {
    border-left-color: var(--danger);
    color: var(--danger);
  }
</style>
