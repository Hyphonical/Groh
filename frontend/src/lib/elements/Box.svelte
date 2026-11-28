<script>
  let { children } = $props();
</script>

<div class="box frame">
  {@render children()}
</div>
<style>
  .box {
    background: var(--background);
    padding: 0.9rem 1rem;
    display: flex;
    flex-direction: column;
    gap: 0.65rem;
    box-sizing: border-box;
    width: 100%;
    max-width: 100%;
  }
</style>
