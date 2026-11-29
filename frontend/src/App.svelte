<script>
  import Backdrop from "./lib/Backdrop.svelte";
  import Node from "./lib/Node.svelte";

  let payload = $state({ rows: 0, cols: 0, areas: [], boards: [] });
  let query = $state("");
  let searchInput = $state(null);
  let theme = $state(document.documentElement.dataset.theme === "light" ? "light" : "dark");

  let templateAreas = $derived(
    Array.isArray(payload?.areas) ? payload.areas.map((area) => `"${area}"`).join(" ") : ""
  );
  let templateColumns = $derived(`repeat(${payload?.cols || 1}, 1fr)`);
  let templateRows = $derived(`repeat(${payload?.rows || 1}, 1fr)`);

  function toggleTheme() {
    theme = theme === "light" ? "dark" : "light";
    document.documentElement.dataset.theme = theme;
    try {
      localStorage.setItem("groh-theme", theme);
    } catch {
      // Theme preference is best-effort; the in-memory value still applies.
    }
  }

  function handleKeydown(event) {
    if (
      event.key === "/" &&
      document.activeElement !== searchInput &&
      !(document.activeElement instanceof HTMLInputElement) &&
      !(document.activeElement instanceof HTMLTextAreaElement)
    ) {
      event.preventDefault();
      searchInput?.focus();
    }
  }

  $effect(() => {
    const source = new EventSource("/api/events");
    source.onmessage = (event) => {
      try {
        const next = JSON.parse(event.data);
        if (next && Array.isArray(next.areas) && Array.isArray(next.boards)) {
          payload = next;
        }
      } catch {
        // Drop a malformed SSE frame; the next snapshot replaces it.
      }
    };
    return () => source.close();
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<Backdrop {theme} />

<main>
  <div class="toolbar">
    <input
      bind:this={searchInput}
      type="search"
      class="search frame"
      placeholder="Search..."
      aria-label="Search"
      bind:value={query}
      onkeydown={(event) => {
        if (event.key === "Escape") {
          query = "";
          searchInput?.blur();
        }
      }}
    />
    <div class="toolbar-right">
      <button type="button" class="frame theme-btn" onclick={toggleTheme} aria-label="Switch theme">
        {theme === "light" ? "DARK" : "LIGHT"}
      </button>
      <a class="gh-link frame" href="https://github.com/Hyphonical/Groh" target="_blank" rel="noopener noreferrer" title="Groh on GitHub" aria-label="Groh on GitHub">
        GH <span aria-hidden="true">&#8599;</span>
      </a>
    </div>
  </div>
  <div class="divider frame" role="separator"></div>
  <div
    class="dashboard"
    style:grid-template-areas={templateAreas}
    style:grid-template-columns={templateColumns}
    style:grid-template-rows={templateRows}
  >
    {#each payload.boards as board (board.name)}
      <section
        class="board"
        data-direction={board.direction === "row" ? "row" : "column"}
        style:grid-area={board.name}
        aria-label={board.name}
      >
        {#each board.slots as slot (slot.id)}
          {#if slot.tree}
            <div class="widget">
              <Node node={slot.tree} {query} />
            </div>
          {/if}
        {/each}
      </section>
    {/each}
  </div>
</main>

<style>
  @font-face {
    font-family: "JetBrains Mono";
    src: url("/fonts/JetBrains Mono.woff2") format("woff2");
    font-display: swap;
  }
  main {
    position: relative;
    z-index: 1;
    height: 100dvh;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    padding: 1.5rem 1.5rem 1.5rem;
  }
  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    padding-bottom: 0.75rem;
    flex: none;
  }
  .search {
    background: var(--background);
    color: var(--foreground);
    font-family: inherit;
    font-size: 0.8rem;
    padding: 0.25rem 0.5rem;
    width: min(260px, 100%);
  }
  .search::placeholder {
    color: var(--cyan);
  }
  .search:focus-visible {
    border-color: var(--light-cyan);
  }
  .divider {
    height: 0;
    margin-bottom: 1.75rem;
    flex: none;
  }
  .toolbar-right {
    display: flex;
    align-items: center;
    gap: 0.6rem;
  }
  .gh-link {
    background: var(--background);
    padding: 0.25rem 0.5rem;
    font-size: 0.8rem;
    color: var(--cyan);
    text-decoration: none;
    white-space: nowrap;
  }
  .gh-link:hover,
  .gh-link:focus-visible {
    border-color: var(--light-cyan);
    color: var(--foreground);
  }
  .theme-btn {
    background: var(--background);
    padding: 0.25rem 0.5rem;
    font-size: 0.8rem;
    font-family: inherit;
    color: var(--cyan);
    cursor: pointer;
    white-space: nowrap;
  }
  .theme-btn:hover,
  .theme-btn:focus-visible {
    border-color: var(--light-cyan);
    color: var(--foreground);
  }
  .dashboard {
    flex: 1;
    min-height: 0;
    display: grid;
    gap: 0.85rem;
  }
  .board {
    display: flex;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    gap: 0.85rem;
    box-sizing: border-box;
    padding: 4px;
    scrollbar-gutter: stable;
  }
  .board[data-direction="column"] {
    flex-direction: column;
    overflow-y: auto;
    overflow-x: hidden;
    scrollbar-width: thin;
    scrollbar-color: var(--cyan) var(--background);
    overscroll-behavior: none;
    scroll-behavior: auto;
  }
  .board[data-direction="column"]::-webkit-scrollbar,
  .board[data-direction="row"] .widget::-webkit-scrollbar {
    width: 8px;
    height: 8px;
  }
  .board[data-direction="column"]::-webkit-scrollbar-track,
  .board[data-direction="row"] .widget::-webkit-scrollbar-track {
    background: var(--background);
  }
  .board[data-direction="column"]::-webkit-scrollbar-thumb,
  .board[data-direction="row"] .widget::-webkit-scrollbar-thumb {
    background: var(--cyan);
    border: none;
    border-radius: 0;
  }
  .board[data-direction="column"]::-webkit-scrollbar-thumb:hover,
  .board[data-direction="row"] .widget::-webkit-scrollbar-thumb:hover {
    background: var(--light-cyan);
  }
  .board[data-direction="row"] {
    flex-direction: row;
  }
  .widget {
    min-width: 0;
    min-height: 0;
    width: 100%;
  }
  .board[data-direction="column"] .widget {
    flex: none;
  }
  .board[data-direction="row"] .widget {
    flex: 1 1 0;
    overflow-y: auto;
    overflow-x: hidden;
    scrollbar-width: thin;
    scrollbar-color: var(--cyan) var(--background);
    overscroll-behavior: none;
    scroll-behavior: auto;
  }
</style>
