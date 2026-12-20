<script lang="ts">
  import { cropUrl } from "../lib/api";

  let { face, size = "", title = "" }: { face: string; size?: "" | "small" | "large"; title?: string } = $props();
  let failed = $state(false);
</script>

{#if failed}
  <div class={`thumb ${size} missing`} {title}>?</div>
{:else}
  <img class={`thumb ${size}`} src={cropUrl(face)} alt="" {title} loading="lazy" onerror={() => (failed = true)} />
{/if}

<style>
  .missing {
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--muted);
  }
</style>
