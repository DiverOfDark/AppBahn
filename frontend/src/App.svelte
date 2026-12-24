<script lang="ts">
  import { Button, IconButton, Logo } from "@appbahn/design";
  import { currentTheme, setTheme, type Theme } from "@appbahn/design/theme";
  import Layers from "@lucide/svelte/icons/layers";
  import LogOut from "@lucide/svelte/icons/log-out";
  import Moon from "@lucide/svelte/icons/moon";
  import SearchIcon from "@lucide/svelte/icons/search";
  import Sun from "@lucide/svelte/icons/sun";
  import CommandPalette from "./components/CommandPalette.svelte";
  import NamespaceSwitcher from "./components/NamespaceSwitcher.svelte";
  import NewPicker from "./components/NewPicker.svelte";
  import { me, type Me } from "./lib/api";
  import {
    currentNamespace,
    projectAddress,
    withNamespace,
  } from "./lib/namespace.svelte";
  import { onMac, palette, registerCommands } from "./lib/palette.svelte";
  import { picker } from "./lib/picker.svelte";
  import { link, navigate, param, route } from "./lib/router.svelte";
  import Catalog from "./routes/Catalog.svelte";
  import Instances from "./routes/Instances.svelte";
  import SignedOut from "./routes/SignedOut.svelte";

  const signedOut = location.pathname === "/signed-out";

  // An address of the catalog before it moved to the platform's pages.
  if (
    location.pathname === "/" &&
    new URLSearchParams(location.search).has("template")
  ) {
    history.replaceState(null, "", `/platform${location.search}`);
  }

  const page = $derived(
    route.path === "/platform"
      ? "platform"
      : route.path === "/create"
        ? "create"
        : route.path === "/edit"
          ? "edit"
          : "project",
  );

  let theme: Theme = $state(currentTheme());
  let user: Me | undefined = $state();
  let signOut: HTMLFormElement | undefined = $state();

  if (!signedOut) {
    void me().then((m) => {
      user = m;
    });
  }

  function toggleTheme() {
    theme = theme === "dark" ? "light" : "dark";
    setTheme("appbahn-theme", theme);
  }

  const mac = onMac();
  /** The palette's shortcut, as the search button shows and names it. */
  const shortcut = mac ? "⌘K" : "Ctrl K";

  const homeHref = $derived(projectAddress(currentNamespace()));
  const platformHref = $derived(withNamespace("/platform"));

  const themeLabel = $derived(
    theme === "dark" ? "Switch to light theme" : "Switch to dark theme",
  );

  /** N opens the list of what can be created, outside fields and
   * dialogs, on the pages of a project. */
  function newKey(event: KeyboardEvent) {
    if (
      event.key.toLowerCase() !== "n" ||
      event.metaKey ||
      event.ctrlKey ||
      event.altKey ||
      event.defaultPrevented ||
      page === "platform" ||
      palette.open ||
      picker.open ||
      document.querySelector("dialog[open]")
    ) {
      return;
    }
    const target = event.target;
    if (
      target instanceof HTMLElement &&
      (target.isContentEditable ||
        ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
    ) {
      return;
    }
    event.preventDefault();
    picker.show(param("namespace") || currentNamespace());
  }

  // The top bar's actions, in the command palette too.
  $effect(() =>
    registerCommands(() => [
      {
        id: "new",
        group: "Actions",
        label: "New…",
        detail: currentNamespace(),
        keywords: ["create", "add", "database", "app"],
        run: () => picker.show(currentNamespace()),
      },
      {
        id: "go/project",
        group: "Actions",
        label: "Go to project",
        detail: currentNamespace(),
        keywords: ["home", "instances", "apps"],
        run: () => navigate(projectAddress(currentNamespace())),
      },
      ...(user?.platform
        ? [
            {
              id: "go/platform",
              group: "Actions",
              label: "Go to templates",
              keywords: ["platform", "catalog", "operators"],
              run: () => navigate(withNamespace("/platform")),
            },
          ]
        : []),
      {
        id: "theme",
        group: "Actions",
        label: themeLabel,
        keywords: ["theme", "dark", "light"],
        run: toggleTheme,
      },
      {
        id: "sign-out",
        group: "Actions",
        label: "Sign out",
        keywords: ["log out", "logout"],
        run: () => signOut?.requestSubmit(),
      },
    ]),
  );
</script>

{#if signedOut}
  <SignedOut />
{:else}
  <div class="shell">
    <header class="topbar">
      <div class="bar">
        <div class="where">
          <a class="home" href={homeHref} use:link><Logo /></a>
          <span class="slash" aria-hidden="true">/</span>
          <NamespaceSwitcher />
          {#if page === "platform"}
            <span class="slash" aria-hidden="true">/</span>
            <span class="area">Platform</span>
          {/if}
        </div>
        <div class="tools">
          <span class="search">
            <Button
              variant="ghost"
              aria-label={`Search (${mac ? "⌘K" : "Ctrl+K"})`}
              aria-haspopup="dialog"
              aria-keyshortcuts={mac ? "Meta+K" : "Control+K"}
              onclick={() => (palette.open = true)}
            >
              <SearchIcon size={16} strokeWidth={1.5} aria-hidden="true" />
              <span class="wide">Search</span>
              <kbd class="wide">{shortcut}</kbd>
            </Button>
          </span>
          {#if user?.platform}
            <a
              class="button ghost platform"
              href={platformHref}
              use:link
              aria-current={page === "platform" ? "page" : undefined}
              data-platform-link
            >
              <Layers size={16} strokeWidth={1.5} aria-hidden="true" />
              <span class="wide">Platform</span>
            </a>
          {/if}
          <IconButton
            label={themeLabel}
            icon={theme === "dark" ? Sun : Moon}
            onclick={toggleTheme}
          />
          {#if user}
            <span class="user text-secondary" title={user.username}>
              {user.name}
            </span>
          {/if}
          <form
            class="sign-out"
            action="/auth/logout"
            method="post"
            bind:this={signOut}
          >
            <Button variant="ghost" type="submit" aria-label="Sign out">
              <LogOut size={16} strokeWidth={1.5} aria-hidden="true" />
              <span class="wide">Sign out</span>
            </Button>
          </form>
        </div>
      </div>
    </header>

    <main>
      {#if page === "platform"}
        <Catalog />
      {:else}
        <Instances
          form={page === "create" || page === "edit" ? page : undefined}
        />
      {/if}
    </main>
  </div>
  <CommandPalette />
  <NewPicker />
{/if}

<svelte:window onkeydown={newKey} />

<style>
  .shell {
    display: grid;
    grid-template-rows: 48px 1fr;
    grid-template-columns: minmax(0, 1fr);
    min-height: 100vh;
  }

  .topbar {
    position: sticky;
    top: 0;
    z-index: 1;
    border-bottom: 1px solid var(--border);
    background: var(--bg-base);
  }

  /* The bar's content lines up with the page's. */
  .bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    max-width: 1440px;
    height: 100%;
    margin: 0 auto;
    padding: 0 var(--space-4);
  }

  .where {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    min-width: 0;
  }

  /* A flex box, so the logo is not set on a line of text, whose room for
     descenders would lift it above the bar's other items. */
  .home {
    display: flex;
    flex: none;
    text-decoration: none;
  }

  .slash {
    color: var(--border-strong);
    font-size: var(--text-xl);
    font-weight: 300;
  }

  .area {
    font-weight: 500;
  }

  .tools {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    min-width: 0;
  }

  /* The name gives way first when the bar is narrow. */
  .tools > :not(.user) {
    flex: none;
  }

  .user {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .platform[aria-current="page"] {
    background: var(--bg-raised);
    color: var(--text-primary);
  }

  kbd {
    padding: 0 calc(var(--space-1) / 2);
    border: 1px solid var(--border-control);
    border-radius: var(--radius-input);
    font-size: var(--text-xs);
  }

  main {
    width: 100%;
    max-width: 1440px;
    min-width: 0;
    margin: 0 auto;
    padding: var(--space-4);
  }

  @media (max-width: 960px) {
    .user {
      display: none;
    }
  }

  @media (max-width: 640px) {
    .bar {
      gap: var(--space-1);
      padding: 0 var(--space-1);
    }

    /* The project's name gives way, not the buttons. */
    .tools {
      flex: none;
      gap: 0;
    }

    /* The search button keeps its icon only, as square as the theme
       switch beside it. */
    .wide {
      display: none;
    }

    .search :global(.button),
    .sign-out :global(.button),
    .platform {
      width: var(--space-4);
      padding: 0;
      justify-content: center;
    }

    main {
      padding: var(--space-2);
    }
  }
</style>
