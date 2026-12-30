<script lang="ts">
  import { Button, IconButton, Logo } from "@appbahn/design";
  import { currentTheme, setTheme, type Theme } from "@appbahn/design/theme";
  import Layers from "@lucide/svelte/icons/layers";
  import Moon from "@lucide/svelte/icons/moon";
  import SearchIcon from "@lucide/svelte/icons/search";
  import Sun from "@lucide/svelte/icons/sun";
  import AccountMenu from "./components/AccountMenu.svelte";
  import CommandPalette from "./components/CommandPalette.svelte";
  import EnvironmentSwitcher from "./components/EnvironmentSwitcher.svelte";
  import NewPicker from "./components/NewPicker.svelte";
  import PendingChanges from "./components/PendingChanges.svelte";
  import ProjectSwitcher from "./components/ProjectSwitcher.svelte";
  import { me, projects as fetchProjects, type Me } from "./lib/api";
  import {
    currentNamespace,
    projectAddress,
    withNamespace,
  } from "./lib/namespace.svelte";
  import { onMac, palette, registerCommands } from "./lib/palette.svelte";
  import { loadPending, pending, waitingCount } from "./lib/pending.svelte";
  import { picker } from "./lib/picker.svelte";
  import { compareAddress, placeOf, projects } from "./lib/projects.svelte";
  import { link, navigate, param, route } from "./lib/router.svelte";
  import { shownVersion } from "./lib/version";
  import { canvasView } from "./lib/canvasView.svelte";
  import { CANVAS_GUIDE } from "./lib/docs";
  import Catalog from "./routes/Catalog.svelte";
  import Diff from "./routes/Diff.svelte";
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
          : route.path === "/diff"
            ? "diff"
            : "project",
  );

  /** Whether the page is a project's canvas, which fills the window
   * below the top bar, edge to edge: the project page, and the form of a
   * new instance over it. */
  const canvasPage = $derived(
    (page === "project" && !param("name")) || page === "create",
  );

  let theme: Theme = $state(currentTheme());
  let user: Me | undefined = $state();
  let signOut: HTMLFormElement | undefined = $state();

  if (!signedOut) {
    void me().then((m) => {
      user = m;
      loadPending(m.username);
    });
    void fetchProjects().catch(() => {});
  }

  /** The namespace the page shows, and where it sits among the projects. */
  const shownNamespace = $derived(
    page === "platform" ? "" : param("namespace") || currentNamespace(),
  );
  const place = $derived(shownNamespace ? placeOf(shownNamespace) : undefined);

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
      // The open environment compared with each other one of its project.
      ...(place?.environment
        ? place.project.environments
            .filter((e) => e.namespace !== shownNamespace)
            .map((e) => ({
              id: `compare/${place.project.name}/${e.name}`,
              group: "Environments",
              label: `Compare ${place.environment?.name} with ${e.name}`,
              detail: place.project.name,
              keywords: ["diff", "compare", "environment", "differ"],
              run: () => navigate(compareAddress(shownNamespace, e.namespace)),
            }))
        : []),
      ...projects.list.flatMap((p) => [
        ...p.environments.map((e) => ({
          id: `environment/${p.name}/${e.name}`,
          group: "Environments",
          label: `Go to ${p.name} ${e.name}`,
          detail: e.namespace,
          keywords: ["environment", "switch", "project"],
          run: () => navigate(projectAddress(e.namespace)),
        })),
        ...p.orphaned.map((o) => ({
          id: `orphaned/${p.name}/${o.namespace}`,
          group: "Environments",
          label: `Go to ${p.name} ${o.name} (orphaned)`,
          detail: o.namespace,
          keywords: ["environment", "orphaned", "project"],
          run: () => navigate(projectAddress(o.namespace)),
        })),
      ]),
      ...(pending.list.length > 0
        ? [
            {
              id: "changes",
              group: "Actions",
              label: "Review pending changes",
              detail: `${waitingCount()} waiting`,
              keywords: ["apply", "changes", "pending", "diff"],
              run: () => (pending.open = true),
            },
          ]
        : []),
      {
        id: "docs",
        group: "Actions",
        label: "Docs",
        detail: "The guide to the canvas, on appbahn.cloud",
        keywords: ["help", "guide", "documentation", "legend"],
        run: () => window.open(CANVAS_GUIDE, "_blank", "noopener"),
      },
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
      <div class="bar" class:full={canvasPage}>
        <div class="where">
          <a class="home" href={homeHref} use:link><Logo /></a>
          <span class="slash" aria-hidden="true">/</span>
          <ProjectSwitcher />
          {#if place}
            <span class="slash" aria-hidden="true">/</span>
            <EnvironmentSwitcher {place} namespace={shownNamespace} />
          {/if}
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
              aria-label="Platform"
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
          <AccountMenu {user} bind:form={signOut} />
        </div>
      </div>
    </header>

    <main
      class:with-changes={pending.list.length > 0}
      class:canvas-page={canvasPage}
    >
      {#if page === "platform"}
        <Catalog />
      {:else if page === "diff"}
        <Diff />
      {:else}
        <Instances
          form={page === "create" || page === "edit" ? page : undefined}
        />
      {/if}
    </main>
    <footer class="foot" data-footer>
      {#if canvasView.shown}
        <p class="credit" data-canvas-credit>
          Canvas by <a
            href="https://svelteflow.dev"
            target="_blank"
            rel="noopener noreferrer"
          >
            Svelte Flow
          </a>
        </p>
      {/if}
      {#if user}
        <p class="version" data-version={user.version} title={user.version}>
          AppBahn <span class="mono">{shownVersion(user.version)}</span>
        </p>
      {/if}
    </footer>
  </div>
  <CommandPalette />
  <NewPicker />
  <PendingChanges />
{/if}

<svelte:window onkeydown={newKey} />

<style>
  .shell {
    display: grid;
    grid-template-rows: 48px 1fr auto;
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

  /* The account's name gives way first when the bar is narrow. */
  .tools > :global(:not(.account)) {
    flex: none;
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

  /* Room below the page for the pending changes' bar. */
  main.with-changes {
    padding-bottom: calc(var(--space-8) + var(--space-4));
  }

  .bar.full {
    max-width: none;
  }

  /* The canvas's page fills the window between the top bar and the
     footer, edge to edge, and scrolls inside, not as a page. */
  main.canvas-page {
    max-width: none;
    height: calc(100dvh - var(--space-6) - var(--space-4));
    padding: 0;
  }

  main.canvas-page.with-changes {
    padding-bottom: calc(var(--space-8) + var(--space-1));
  }

  /* The page's last row, on every page: who the canvas is by, on a page
     with one, and the version of AppBahn this is. */
  .foot {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: var(--space-2);
    box-sizing: border-box;
    height: var(--space-4);
    padding: 0 var(--space-4);
    border-top: 1px solid var(--border);
    color: var(--text-secondary);
    font-size: var(--text-xs);
  }

  .credit,
  .version {
    flex: none;
    margin: 0;
  }

  .version .mono {
    font-family: var(--font-mono);
  }

  .credit a {
    color: var(--text-secondary);
  }

  .credit a:hover {
    color: var(--accent-text);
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
    .platform {
      width: var(--space-4);
      padding: 0;
      justify-content: center;
    }

    main {
      padding: var(--space-2);
    }

    main.canvas-page {
      padding: 0;
    }

    .foot {
      padding: 0 var(--space-1);
    }
  }
</style>
