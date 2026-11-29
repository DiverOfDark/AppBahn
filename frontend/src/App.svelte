<script lang="ts">
  import { EmptyState, IconButton, Logo } from "@appbahn/design";
  import Moon from "@lucide/svelte/icons/moon";
  import Sun from "@lucide/svelte/icons/sun";
  import { currentTheme, setTheme, type Theme } from "./lib/theme";

  let theme: Theme = $state(currentTheme());

  function toggleTheme() {
    theme = theme === "dark" ? "light" : "dark";
    setTheme(theme);
  }
</script>

<div class="shell">
  <header class="topbar">
    <a class="home" href="/"><Logo /></a>
    <IconButton
      label={theme === "dark"
        ? "Switch to light theme"
        : "Switch to dark theme"}
      icon={theme === "dark" ? Sun : Moon}
      onclick={toggleTheme}
    />
  </header>

  <nav class="sidebar" aria-label="Projects">
    <p class="label">Projects</p>
    <p class="none text-secondary">None yet</p>
  </nav>

  <main>
    <EmptyState title="No projects yet">
      A project groups an application's resources across its environments.
    </EmptyState>
  </main>
</div>

<style>
  .shell {
    display: grid;
    grid-template-columns: 232px 1fr;
    grid-template-rows: 48px 1fr;
    grid-template-areas:
      "top top"
      "side main";
    min-height: 100vh;
  }

  .topbar {
    grid-area: top;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 var(--space-2);
    border-bottom: 1px solid var(--border);
  }

  .home {
    text-decoration: none;
  }

  .sidebar {
    grid-area: side;
    padding: var(--space-2);
    border-right: 1px solid var(--border);
    background: var(--bg-surface);
  }

  .none {
    margin-top: var(--space-1);
  }

  main {
    grid-area: main;
    padding: var(--space-4);
  }

  @media (max-width: 640px) {
    .shell {
      grid-template-columns: 1fr;
      grid-template-rows: 48px auto 1fr;
      grid-template-areas:
        "top"
        "side"
        "main";
    }

    .sidebar {
      border-right: none;
      border-bottom: 1px solid var(--border);
    }

    main {
      padding: var(--space-2);
    }
  }
</style>
