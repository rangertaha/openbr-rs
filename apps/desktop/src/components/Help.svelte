<script lang="ts">
  import Modal from "./Modal.svelte";
  import { app } from "../lib/stores.svelte";

  const groups: [string, [string, string][]][] = [
    ["Everywhere", [["Ctrl+1 ... Ctrl+7", "switch view"], ["Ctrl+,", "settings"], ["? or F1", "this list"], ["Esc", "close a dialog"]]],
    ["Recognize", [["Ctrl+O", "open a photo or video"], ["Ctrl+L", "stream URL"], ["Esc", "cancel the running job"], ["J / K", "next / previous face or track"]]],
    ["Identities", [["/", "search"], ["N", "new identity"], ["J / K", "move"], ["Enter", "open"], ["E", "edit"], ["Delete", "delete"]]],
    ["Review", [["J / K", "next / previous face"], ["C or 1-9", "confirm the top or the numbered candidate"], ["R", "reject the top candidate"], ["A", "assign to someone else"], ["S", "skip"], ["Tab", "pending / unlinked"], ["F5", "reload"]]],
    ["Lists", [["/", "filter"], ["N", "new"], ["F5", "reload"]]],
  ];
</script>

<Modal title="Keyboard shortcuts" onclose={() => (app.help = false)} wide>
  <div class="grid">
    {#each groups as [name, keys] (name)}
      <section>
        <h3>{name}</h3>
        <table>
          <tbody>
            {#each keys as [k, what] (k)}
              <tr><td class="k"><kbd>{k}</kbd></td><td>{what}</td></tr>
            {/each}
          </tbody>
        </table>
      </section>
    {/each}
  </div>
</Modal>

<style>
  .grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 16px;
  }
  td {
    border: none;
    padding: 3px 6px;
  }
  .k {
    white-space: nowrap;
    width: 1%;
  }
</style>
