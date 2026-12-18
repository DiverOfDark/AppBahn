<script lang="ts">
  import { Button, IconButton, Logo } from "@appbahn/design";
  import { currentTheme, setTheme, type Theme } from "@appbahn/design/theme";
  import Moon from "@lucide/svelte/icons/moon";
  import Sun from "@lucide/svelte/icons/sun";
  import { me, type Me } from "./lib/api";
  import { link, route } from "./lib/router.svelte";
  import Catalog from "./routes/Catalog.svelte";
  import Instances from "./routes/Instances.svelte";
  import SignedOut from "./routes/SignedOut.svelte";

  const signedOut = location.pathname === "/signed-out";
  const page = $derived(route.path === "/instances" ? "instances" : "catalog");

  let theme: Theme = $state(currentTheme());
  let user: Me | undefined = $state();

  if (!signedOut) {
    void me().then((m) => {
      user = m;
    });
  }

  function toggleTheme() {
    theme = theme === "dark" ? "light" : "dark";
    setTheme("appbahn-theme", theme);
  }
</script>

{#if signedOut}
  <SignedOut />
{:else}
  <div class="shell">
    <header class="topbar">
      <a class="home" href="/" use:link><Logo /></a>
      <div class="tools">
        {#if user}
          <span class="user text-secondary" title={user.username}>
            {user.name}
          </span>
        {/if}
        <IconButton
          label={theme === "dark"
            ? "Switch to light theme"
            : "Switch to dark theme"}
          icon={theme === "dark" ? Sun : Moon}
          onclick={toggleTheme}
        />
        <form action="/auth/logout" method="post">
          <Button variant="ghost" type="submit">Sign out</Button>
        </form>
      </div>
    </header>

    <nav class="sidebar" aria-label="Platform">
      <p class="label">Platform</p>
      <a
        class="item"
        href="/"
        use:link
        aria-current={page === "catalog" ? "page" : undefined}
      >
        Catalog
      </a>
      <a
        class="item"
        href="/instances"
        use:link
        aria-current={page === "instances" ? "page" : undefined}
      >
        Instances
      </a>
    </nav>

    <main>
      {#if page === "instances"}
        <Instances />
      {:else}
        <Catalog />
      {/if}
    </main>
  </div>
{/if}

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
    gap: var(--space-2);
    padding: 0 var(--space-2);
    border-bottom: 1px solid var(--border);
  }

  .home {
    text-decoration: none;
  }

  .tools {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    min-width: 0;
  }

  .user {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sidebar {
    grid-area: side;
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    padding: var(--space-2);
    border-right: 1px solid var(--border);
    background: var(--bg-surface);
  }

  .item {
    padding: var(--space-1);
    border-left: 2px solid transparent;
    border-radius: var(--radius-input);
    color: var(--text-primary);
    text-decoration: none;
  }

  .item[aria-current="page"] {
    border-left-color: var(--accent);
    background: var(--bg-raised);
    color: var(--accent-text);
  }

  main {
    grid-area: main;
    min-width: 0;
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
      flex-direction: row;
      align-items: center;
      border-right: none;
      border-bottom: 1px solid var(--border);
    }

    main {
      padding: var(--space-2);
    }
  }
</style>
