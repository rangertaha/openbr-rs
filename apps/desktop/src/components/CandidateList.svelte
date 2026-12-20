<script lang="ts">
  import { decisionLabel, percent, score } from "../lib/format";
  import type { Candidate } from "../lib/types";

  let { candidates, onopen, numbered = false }: {
    candidates: Candidate[];
    onopen?: (identityId: string) => void;
    numbered?: boolean;
  } = $props();
</script>

{#if candidates.length === 0}
  <p class="muted small">No candidates: nobody enrolled in this scope.</p>
{:else}
  <table class="cands">
    <thead>
      <tr>
        {#if numbered}<th>#</th>{/if}
        <th>Identity</th>
        <th class="num">Score</th>
        <th class="num">Conf.</th>
        <th>Decision</th>
      </tr>
    </thead>
    <tbody>
      {#each candidates as c, i (c.identity_id)}
        <tr>
          {#if numbered}<td><kbd>{i + 1}</kbd></td>{/if}
          <td>
            {#if onopen}
              <button class="link" onclick={() => onopen(c.identity_id)}>{c.name}</button>
            {:else}
              {c.name}
            {/if}
            {#if c.external_id}<br /><span class="muted small mono">{c.external_id}</span>{/if}
          </td>
          <td class="num mono">{score(c.score)}</td>
          <td class="num">
            <span class="conf"><span style:width={percent(c.confidence)}></span></span>
            {percent(c.confidence)}
          </td>
          <td><span class={`badge ${c.decision}`}>{decisionLabel(c.decision)}</span></td>
        </tr>
      {/each}
    </tbody>
  </table>
{/if}

<style>
  .cands td {
    padding: 4px 6px;
  }
  .cands td.num {
    white-space: nowrap;
  }
  .conf {
    display: inline-block;
    width: 36px;
    height: 5px;
    background: var(--panel-2);
    border-radius: 3px;
    vertical-align: middle;
    overflow: hidden;
  }
  .conf span {
    display: block;
    height: 100%;
    background: var(--accent);
  }
</style>
