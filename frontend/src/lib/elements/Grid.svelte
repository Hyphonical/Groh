<script>
  let { children, columns = 3, gap = 8 } = $props();
</script>

<div
  class="grid"
  style:grid-template-columns={`repeat(${columns}, 1fr)`}
  style:gap={`${gap}px`}
>
  {@render children()}
</div>

<style>
  .grid {
    display: grid;
    min-width: 0;
  }
</style>
