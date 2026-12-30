<!--
  A project's page: one namespace on its canvas, which fills the page below
  a 48-pixel toolbar. The toolbar names the project, the environment and
  the namespace, counts what runs there by category, as New groups the
  templates, each count's tooltip by template, and its "not ready"
  button steps through the nodes that are not ready, showing each on the
  canvas in turn. On its right, Activity opens the latest changes of state
  in the sidebar, Overview (O) shows the whole map at once, Tidy layout
  lays every node out again once the person confirms, Undo puts back the
  last move made on the page, Legend says what the
  canvas's marks mean, Quota how full the namespace's quotas are and what
  a container gets when it sets no requests or limits, when it has any,
  Compare opens the environment diff, "?" the guide to the canvas on
  appbahn.cloud, and New the list of what can be created here. New is the page's one amber fill, until changes wait: the pending
  changes' Review takes the lamp then, and New turns secondary.
  Live: the page follows the namespace over the websocket, so a new
  instance shows, and goes from Rendered to Ready, without a reload. An
  orphaned environment says so between the toolbar and the canvas.

  The sidebar, docked at the canvas's right, shows what the address
  selects: a node's view, as its own page shows it, an object of its tree,
  its form, or an edge's env mapping; or, with nothing selected, the
  activity once asked for. Back closes it, as does Escape, which gives the
  node back the focus; opened, it takes the focus. A click on empty space
  of the canvas deselects the node and closes its view, but leaves a form
  or an env mapping open.
-->
<script lang="ts">
  import { Button, EmptyState, Status } from "@appbahn/design";
  import ActivityIcon from "@lucide/svelte/icons/activity";
  import CircleHelp from "@lucide/svelte/icons/circle-question-mark";
  import GitCompare from "@lucide/svelte/icons/git-compare";
  import LayoutGrid from "@lucide/svelte/icons/layout-grid";
  import LocateFixed from "@lucide/svelte/icons/locate-fixed";
  import Undo2 from "@lucide/svelte/icons/undo-2";
  import MapIcon from "@lucide/svelte/icons/map";
  import Plus from "@lucide/svelte/icons/plus";
  import { tick } from "svelte";
  import CanvasLegend from "../components/CanvasLegend.svelte";
  import CanvasQuota from "../components/CanvasQuota.svelte";
  import { pending } from "../lib/pending.svelte";
  import DetailSidebar from "../components/DetailSidebar.svelte";
  import EnvMapping from "../components/EnvMapping.svelte";
  import ObjectDetail from "../components/ObjectDetail.svelte";
  import ProjectActivity from "../components/ProjectActivity.svelte";
  import type { Instances, Panel } from "../lib/api";
  import { nodeStatus, notReady } from "../lib/canvas";
  import { canvasActions, canvasView } from "../lib/canvasView.svelte";
  import { CANVAS_GUIDE } from "../lib/docs";
  import { nextOf } from "../lib/extent";
  import { onMac, palette } from "../lib/palette.svelte";
  import { picker } from "../lib/picker.svelte";
  import { compareAddress, type Place } from "../lib/projects.svelte";
  import { link, navigate, param } from "../lib/router.svelte";
  import {
    closeSidebar,
    selectedId,
    selectOf,
    sidebarAddress,
  } from "../lib/selection.svelte";
  import { counts } from "../lib/templates.svelte";
  import { parseObjectRef } from "../lib/tree";
  import Create from "./Create.svelte";
  import InstanceDetail from "./InstanceDetail.svelte";
  import OrphanedEnvironment from "./OrphanedEnvironment.svelte";
  import ProjectCanvas from "./ProjectCanvas.svelte";

  let {
    namespace,
    place,
    data,
    now,
    panel,
  }: {
    namespace: string;
    /** Where the namespace sits among the projects, when it is a project's
     * environment or was one. */
    place?: Place;
    /** Its instances; undefined until they come. */
    data: Instances | undefined;
    now: number;
    /** The panel of the instance selected; undefined until it comes. */
    panel?: Panel;
  } = $props();

  const all = $derived(data?.instances ?? []);
  /** How many instances each category holds, as the toolbar counts
   * them. */
  const groups = $derived(counts(all));
  /** The canvas shows once there is anything to show. */
  const canvas = $derived(!!data && all.length > 0);

  /** The nodes not ready, in reading order, and the one shown last. */
  const waiting = $derived(data ? notReady(data).map((n) => n.id) : []);
  let stepped: string | undefined;

  /** Shows the next node that is not ready, after the one shown last. */
  function step() {
    const id = nextOf(waiting, stepped);
    if (!id) return;
    stepped = id;
    canvasActions.show?.(id);
  }

  let activityOpen = $state(false);

  // ---- What the sidebar shows, as the address says.

  const selected = $derived(selectedId(namespace));
  const selectedNode = $derived(
    selected ? data?.canvas.nodes.find((n) => n.id === selected) : undefined,
  );
  const selectedInstance = $derived(
    selectedNode?.listed && !selectedNode.namespace
      ? data?.instances.find(
          (i) => i.crd === selectedNode.crd && i.name === selectedNode.name,
        )
      : undefined,
  );
  const object = $derived(parseObjectRef(param("object")));
  const editing = $derived(!!param("edit"));
  const edge = $derived(
    param("edge")
      ? data?.canvas.edges.find((e) => e.id === param("edge"))
      : undefined,
  );
  const mode = $derived(
    param("edge")
      ? "edge"
      : selected
        ? "node"
        : activityOpen && canvas
          ? "activity"
          : undefined,
  );

  // A node selected takes the sidebar from the activity.
  $effect(() => {
    if (selected || param("edge")) activityOpen = false;
  });

  /** Closes the sidebar: its form goes back to the instance's view. */
  function close() {
    if (mode === "activity") {
      activityOpen = false;
      document.querySelector<HTMLElement>("[data-activity-toggle]")?.focus();
    } else if (editing && selected) {
      navigate(
        sidebarAddress(namespace, { select: selectOf(selected, namespace) }),
      );
    } else {
      closeSidebar(namespace);
    }
  }

  /** A click on empty space of the canvas deselects the node whose view
   * shows; a form, or an edge's env mapping, stays, with what the person
   * typed into it. */
  function deselect() {
    if (mode === "node" && !editing) navigate(sidebarAddress(namespace));
  }

  function toggleActivity() {
    if (mode === "activity") {
      activityOpen = false;
      return;
    }
    if (mode) navigate(sidebarAddress(namespace));
    activityOpen = true;
  }

  // What the sidebar shows next takes the focus: its title, once drawn;
  // a form puts it on its first field itself.
  const shows = $derived(
    mode === "node" || mode === "edge"
      ? `${param("select")}|${param("edge")}|${param("object")}|${param("edit")}`
      : "",
  );
  /** What shows for that address: the view, the card of a node not
   * listed, or word that nothing is there. The card turns into the view
   * once the instance is listed, its title gone with the focus. */
  const showing = $derived(
    mode === "edge"
      ? edge
        ? "edge"
        : "gone"
      : mode === "node"
        ? selectedInstance
          ? "view"
          : selectedNode
            ? "card"
            : "gone"
        : "",
  );
  /** The address whose title last took the focus. */
  let focusedFor = "";
  $effect(() => {
    void showing;
    const again = shows === focusedFor;
    focusedFor = shows;
    if (!shows || editing) return;
    // The same address showing something else takes the focus back only
    // when it went with what was replaced.
    const lost =
      !document.activeElement || document.activeElement === document.body;
    if (again && !lost) return;
    let tries = 0;
    let frame = 0;
    const focus = () => {
      const title = document.querySelector<HTMLElement>(
        "[data-sidebar] [data-sidebar-title]",
      );
      if (title) title.focus({ preventScroll: true });
      else if (tries++ < 20) frame = requestAnimationFrame(focus);
    };
    void tick().then(focus);
    return () => cancelAnimationFrame(frame);
  });

  /** O shows or leaves the overview, outside fields and dialogs; Escape
   * leaves it, or closes the activity it is in. */
  function key(event: KeyboardEvent) {
    if (
      event.key === "Escape" &&
      mode &&
      !canvasView.overview &&
      !event.defaultPrevented &&
      !palette.open &&
      !picker.open &&
      !document.querySelector("dialog[open]")
    ) {
      // Escape closes the sidebar, from wherever the focus is.
      event.preventDefault();
      close();
      return;
    }
    if (
      !canvas ||
      event.metaKey ||
      event.ctrlKey ||
      event.altKey ||
      event.defaultPrevented ||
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
    if (event.key.toLowerCase() === "o" && !event.shiftKey) {
      event.preventDefault();
      canvasView.overview = !canvasView.overview;
    } else if (event.key === "Escape" && canvasView.overview) {
      event.preventDefault();
      canvasView.overview = false;
    }
  }
</script>

<svelte:window onkeydown={key} />

<div class="page">
  <header class="toolbar" data-toolbar>
    <div class="where">
      <h1 class="project">{place?.project.name ?? namespace}</h1>
      {#if place}
        <p class="environment" data-environment>
          {place.orphaned ? "Orphaned environment" : "Environment"}
          <strong>{place.environment?.name ?? place.orphaned?.name}</strong>
          · namespace <span class="mono">{namespace}</span>
        </p>
      {/if}
      <p class="summary text-secondary" data-summary>
        {#if data}
          <span class="counts" data-counts>
            {#each groups as g (g.id)}
              <span
                class="count"
                data-count={g.id}
                title={g.templates
                  .map((t) => `${t.title} ${t.count}`)
                  .join(" · ")}
              >
                {g.title}
                <strong>{g.count}</strong>
              </span>
            {:else}
              Nothing yet
            {/each}
          </span>
          {#if canvas && waiting.length > 0}
            <button
              type="button"
              class="not-ready"
              data-not-ready
              title="Show the next node that is not ready"
              onclick={step}
            >
              <LocateFixed size={16} strokeWidth={1.5} aria-hidden="true" />
              {waiting.length} not ready
            </button>
          {/if}
        {:else}
          Loading
        {/if}
      </p>
    </div>
    <div class="actions">
      {#if canvas}
        <button
          type="button"
          class="button ghost"
          aria-label="Activity"
          title="Activity"
          aria-expanded={mode === "activity"}
          aria-controls={mode === "activity" ? "project-activity" : undefined}
          data-activity-toggle
          onclick={toggleActivity}
        >
          <ActivityIcon size={16} strokeWidth={1.5} aria-hidden="true" />
          <span class="wide">Activity</span>
        </button>
        <button
          type="button"
          class="button ghost"
          aria-label="Overview"
          aria-pressed={canvasView.overview}
          aria-keyshortcuts="O"
          title="Overview (O)"
          data-overview-toggle
          onclick={() => (canvasView.overview = !canvasView.overview)}
        >
          <MapIcon size={16} strokeWidth={1.5} aria-hidden="true" />
          <span class="wide">Overview</span>
        </button>
        <button
          type="button"
          class="button ghost"
          aria-label="Tidy layout"
          aria-haspopup="dialog"
          title="Tidy layout"
          disabled={canvasView.overview}
          data-tidy
          onclick={() => canvasActions.tidy?.()}
        >
          <LayoutGrid size={16} strokeWidth={1.5} aria-hidden="true" />
          <span class="wide">Tidy layout</span>
        </button>
        <button
          type="button"
          class="button ghost"
          aria-label={canvasView.undo ? `Undo: ${canvasView.undo}` : "Undo"}
          aria-keyshortcuts="Control+Z Meta+Z"
          title={canvasView.undo
            ? `Undo: ${canvasView.undo} (${onMac() ? "⌘Z" : "Ctrl+Z"})`
            : "Undo: no move to put back"}
          disabled={!canvasView.undo || canvasView.overview}
          data-undo
          onclick={() => canvasActions.undo?.()}
        >
          <Undo2 size={16} strokeWidth={1.5} aria-hidden="true" />
          <span class="wide">Undo</span>
        </button>
        <CanvasLegend />
        {#if place?.environment?.quotas && (place.environment.quotas.quotas.length > 0 || place.environment.quotas.limits.length > 0)}
          <CanvasQuota quotas={place.environment.quotas} />
        {/if}
      {/if}
      {#if place?.environment && place.project.environments.length > 1}
        <a
          class="button secondary"
          href={compareAddress(namespace)}
          use:link
          aria-label="Compare"
          data-compare
        >
          <GitCompare size={16} strokeWidth={1.5} aria-hidden="true" />
          <span class="wide">Compare</span>
        </a>
      {/if}
      {#if canvas}
        <a
          class="button ghost help"
          href={CANVAS_GUIDE}
          target="_blank"
          rel="noopener noreferrer"
          aria-label="Guide to the canvas, on appbahn.cloud"
          title="Guide to the canvas"
          data-canvas-guide
        >
          <CircleHelp size={16} strokeWidth={1.5} aria-hidden="true" />
        </a>
      {/if}
      <Button
        variant={pending.list.length > 0 ? "secondary" : "primary"}
        onclick={() => picker.show(namespace)}
        aria-label="New"
        aria-keyshortcuts="N"
        data-new
      >
        <Plus size={16} strokeWidth={1.5} aria-hidden="true" />
        <span class="wide">New</span>
      </Button>
    </div>
  </header>

  {#if place?.orphaned}
    <div class="notice">
      <OrphanedEnvironment {place} {namespace} {data} />
    </div>
  {/if}

  {#if !data}
    <p class="text-secondary loose" aria-live="polite">Loading instances</p>
  {:else if all.length === 0}
    <div class="loose">
      <EmptyState title="Nothing here yet">
        {#if data.denied?.length}
          Your account lacks <code class="permission">
            {data.denied[0]}
          </code>{data.denied.length > 1
            ? ` and ${data.denied.length - 1} more`
            : ""}.
        {:else}
          Apps, databases and the rest of {namespace} show here as soon as they are
          created.
          <span class="cta">
            <Button onclick={() => picker.show(namespace)}>
              Create the first one
            </Button>
          </span>
        {/if}
      </EmptyState>
    </div>
  {:else}
    <div class="work">
      <div class="canvas-column">
        <ProjectCanvas
          {data}
          {selected}
          panel={selectedInstance ? panel : undefined}
          shown={param("object")}
          onempty={deselect}
        />
      </div>
      {#if mode === "activity"}
        <DetailSidebar
          label="Activity"
          closeLabel="Close activity"
          onclose={close}
          id="project-activity"
          data-activity=""
        >
          <h2 class="section-title" id="activity-title">Activity</h2>
          <ProjectActivity instances={all} {namespace} {now} />
        </DetailSidebar>
      {:else if mode === "edge"}
        <DetailSidebar
          label="Env mapping"
          closeLabel="Close details"
          onclose={close}
        >
          {#if edge}
            {#key edge.id}
              <EnvMapping
                {data}
                {edge}
                onclose={() => closeSidebar(namespace)}
              />
            {/key}
          {:else}
            <p class="text-secondary" data-sidebar-title tabindex="-1">
              This edge is not on the canvas any more.
            </p>
          {/if}
        </DetailSidebar>
      {:else if mode === "node"}
        <DetailSidebar
          label={selectedNode ? `Details of ${selectedNode.name}` : "Details"}
          closeLabel={editing ? "Close" : "Close details"}
          onclose={close}
          data-form-panel={editing ? "" : undefined}
          form={editing && !!selectedInstance}
          data-selected={selected}
        >
          {#if selectedInstance}
            {#if editing}
              {#key `${selected}/${param("change")}`}
                <Create
                  edit
                  of={{
                    template: selectedInstance.template,
                    name: selectedInstance.name,
                    change: param("change") || undefined,
                  }}
                  saved={() =>
                    navigate(
                      sidebarAddress(namespace, {
                        select: selectOf(selected ?? "", namespace),
                      }),
                    )}
                />
              {/key}
            {:else if object}
              {#key param("object")}
                <ObjectDetail
                  {namespace}
                  instance={selectedInstance}
                  of={object}
                  {panel}
                  {now}
                />
              {/key}
            {:else}
              {#key selected}
                <InstanceDetail
                  instance={selectedInstance}
                  instances={all}
                  {namespace}
                  {panel}
                  {now}
                  docked
                />
              {/key}
            {/if}
          {:else if selectedNode}
            {@const away = selectedNode.namespace}
            <div class="granted" data-granted={away ?? ""}>
              <h2 class="granted-title" tabindex="-1" data-sidebar-title>
                {selectedNode.name}
              </h2>
              <p class="text-secondary">
                {selectedNode.kind}{#if away}, granted from <span class="mono">
                    {away}
                  </span>{/if}
              </p>
              <p class="granted-state">
                <Status status={nodeStatus(selectedNode, undefined)} />
                {#if away}
                  <span class="text-secondary">
                    {selectedNode.ready ? "claim ready" : "claim not ready"}
                  </span>
                {/if}
              </p>
              {#each data.canvas.edges.filter((e) => e.target === selectedNode.id) as e (e.id)}
                {@const user = data.canvas.nodes.find((n) => n.id === e.source)}
                <p class="text-secondary">
                  {user?.name ?? e.source} uses it as
                  <span class="mono">
                    {e.entry ? `${e.slot} · ${e.entry}` : e.slot}
                  </span>
                </p>
              {/each}
              {#if selectedNode.readable && selectedNode.crd}
                <a
                  class="button secondary"
                  href={`/instances?${new URLSearchParams({
                    namespace: away ?? namespace,
                    kind: selectedNode.crd,
                    name: selectedNode.name,
                  }).toString()}`}
                  use:link
                  data-open-view
                >
                  Open its view{away ? ` in ${away}` : ""}
                </a>
              {/if}
            </div>
          {:else}
            <p class="text-secondary" data-sidebar-title tabindex="-1">
              Nothing named <span class="mono">{param("select")}</span> is on this
              canvas.
            </p>
          {/if}
        </DetailSidebar>
      {/if}
    </div>
  {/if}
</div>

<style>
  /* The page fills what the top bar leaves, and the canvas the rest of
     it. */
  .page {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  .toolbar {
    display: flex;
    flex: none;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    height: var(--space-6);
    padding: 0 var(--space-4);
    border-bottom: 1px solid var(--border);
    background: var(--bg-base);
  }

  .where {
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
    min-width: 0;
    white-space: nowrap;
  }

  .project {
    flex: none;
    max-width: 16rem;
    overflow: hidden;
    font-size: var(--text-lg);
    text-overflow: ellipsis;
  }

  .environment,
  .summary {
    margin: 0;
    font-size: var(--text-sm);
  }

  .environment {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .summary {
    display: flex;
    flex: none;
    align-items: baseline;
    gap: var(--space-1);
  }

  .counts {
    display: flex;
    align-items: baseline;
    white-space: nowrap;
  }

  .count + .count::before {
    content: "·";
    margin: 0 var(--space-1);
    color: var(--text-tertiary);
  }

  .count strong {
    color: var(--text-primary);
    font-weight: 500;
  }

  .mono {
    font-family: var(--font-mono);
  }

  .not-ready {
    display: inline-flex;
    align-self: center;
    align-items: center;
    gap: var(--space-1);
    height: var(--space-4);
    padding: 0 var(--space-1);
    border: 1px solid var(--border-control);
    border-radius: var(--radius-btn);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-weight: 500;
    cursor: pointer;
  }

  .not-ready:hover {
    border-color: var(--accent-text);
    color: var(--accent-text);
  }

  .actions {
    display: flex;
    flex: none;
    align-items: center;
    gap: var(--space-1);
  }

  .help {
    width: var(--space-4);
    padding: 0;
    justify-content: center;
  }

  .button[aria-pressed="true"],
  .button[aria-expanded="true"] {
    background: var(--bg-raised);
    color: var(--text-primary);
  }

  .notice {
    flex: none;
    padding: var(--space-2) var(--space-4) 0;
  }

  .loose {
    padding: var(--space-4);
  }

  /* A permission is one long word: it wraps rather than widen the page. */
  .permission {
    overflow-wrap: anywhere;
  }

  .cta {
    display: block;
    margin-top: var(--space-2);
  }

  .work {
    position: relative;
    display: flex;
    flex: 1;
    min-height: 0;
  }

  .canvas-column {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .granted {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--space-1);
  }

  .granted p {
    margin: 0;
  }

  .granted-title {
    font-size: var(--text-2xl);
    overflow-wrap: anywhere;
  }

  .granted-title:focus,
  [data-sidebar-title]:focus {
    outline: none;
  }

  .granted-state {
    display: flex;
    align-items: center;
    gap: var(--space-1);
  }

  .granted .button {
    margin-top: var(--space-2);
  }

  .section-title {
    font-family: var(--font-body);
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: normal;
    color: var(--text-secondary);
  }

  /* Below 1440 pixels the view's toggles show their icons alone, with
     their names in their tooltips, so the counts keep their room. */
  @media (max-width: 1440px) {
    .actions :global(.ghost .wide),
    .actions :global([data-quota-toggle] .meter) {
      display: none;
    }
  }

  @media (max-width: 1100px) {
    .environment {
      display: none;
    }
  }

  @media (max-width: 640px) {
    .toolbar {
      gap: var(--space-1);
      padding: 0 var(--space-1);
    }

    .where {
      gap: var(--space-1);
    }

    .project {
      flex: 0 1 auto;
      min-width: 0;
    }

    /* The not-ready button stays; the counts give way. */
    .counts {
      display: none;
    }

    .actions {
      gap: 0;
    }

    .wide {
      display: none;
    }

    .actions .button,
    .actions :global(.button) {
      width: var(--space-4);
      padding: 0;
      justify-content: center;
    }

    .notice,
    .loose {
      padding: var(--space-2) var(--space-1) 0;
    }
  }
</style>
