<script lang="ts">
  import { app } from '../lib/store.svelte';
  import LogPane from './LogPane.svelte';
</script>

<div class="grid" data-count={app.panes.length}>
  {#each app.panes as id (id)}
    <LogPane containerId={id} />
  {/each}
</div>

<style>
  .grid {
    display: grid;
    gap: 10px;
    padding: 10px;
    flex: 1;
    min-height: 0;
    grid-template-columns: repeat(auto-fit, minmax(440px, 1fr));
    grid-auto-rows: minmax(0, 1fr);
  }

  @media (max-width: 780px) {
    .grid {
      grid-template-columns: 1fr;
      grid-auto-rows: minmax(260px, 1fr);
      overflow-y: auto;
    }
  }
</style>
