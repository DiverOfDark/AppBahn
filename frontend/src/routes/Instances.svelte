<!--
  A namespace, followed live over the websocket: its project page, or, with
  a kind and a name in the address, one instance's view. A new instance's
  form, and an instance's form to edit it, open in a panel over the page
  they were opened from: the project page for a new one, the instance's
  view to edit one. Closing the panel goes back to that page.
-->
<script lang="ts">
  import { EmptyState } from "@appbahn/design";
  import { watch, type Instances, type Panel } from "../lib/api";
  import {
    currentNamespace,
    learnNamespaces,
    projectAddress,
    rememberNamespace,
  } from "../lib/namespace.svelte";
  import { placeOf, rememberEnvironment } from "../lib/projects.svelte";
  import { link, navigate, param } from "../lib/router.svelte";
  import Create from "./Create.svelte";
  import FormPanel from "./FormPanel.svelte";
  import InstanceDetail from "./InstanceDetail.svelte";
  import Project from "./Project.svelte";

  let { form }: { form?: "create" | "edit" } = $props();

  const namespace = $derived(param("namespace") || currentNamespace());
  /** The instance edited, found by its template and name, when its form is
   * open; else the one in the address. */
  const editing = $derived(form === "edit" ? param("name") : "");
  const kind = $derived(form ? "" : param("kind"));
  const name = $derived(form ? editing : param("name"));

  let data: Instances | undefined = $state();
  /** The open instance's tree and events. */
  let panel: Panel | undefined = $state();
  let now = $state(Date.now());

  $effect.pre(() => {
    // A new namespace starts afresh.
    void namespace;
    data = undefined;
  });

  // The namespace viewed is the one the other screens open next, and, for
  // an environment, orphaned or not, the one its project opens next.
  $effect(() => rememberNamespace(namespace));
  const place = $derived(placeOf(namespace));
  $effect(() => {
    if (place) rememberEnvironment(place.project.name, namespace);
  });

  $effect(() => {
    if (data) learnNamespaces([data.namespace, ...data.namespaces]);
  });

  /** The instance whose view shows, by its kind's CRD name. */
  const selected = $derived(
    data?.instances.find((i) =>
      editing
        ? i.template === param("template") && i.name === editing
        : i.crd === kind && i.name === name,
    ),
  );
  const crd = $derived(editing ? (selected?.crd ?? "") : kind);

  /** On the project page, the instance of this namespace selected on its
   * canvas, whose view the sidebar shows, as `<kind>/<name>`: a string,
   * so another tab of it opens no new watch. */
  const docked = $derived.by(() => {
    if (form || kind || name) return "";
    const parts = param("select").split("/");
    return parts.length === 2 && parts[0] && parts[1] ? parts.join("/") : "";
  });

  $effect(() => {
    // Follows the namespace in the address, and the instance open in it.
    const ns = namespace;
    const open =
      crd && name
        ? { kind: crd, name }
        : docked
          ? { kind: docked.split("/")[0], name: docked.split("/")[1] }
          : undefined;
    panel = undefined;
    return watch({
      namespace: ns,
      instance: open,
      onInstances: (i, partial) => {
        // Each watch starts with the namespace's own instances alone: the
        // list it already shows says more, and stays until the next
        // complete one.
        if (i.namespace !== ns || (partial && data?.namespace === ns)) return;
        data = i;
      },
      onPanel: (p) => {
        if (
          open &&
          p.namespace === ns &&
          p.kind === open.kind &&
          p.name === open.name
        ) {
          panel = p.panel;
        }
      },
    });
  });

  $effect(() => {
    const timer = setInterval(() => {
      now = Date.now();
    }, 10_000);
    return () => clearInterval(timer);
  });

  /** Where closing the form goes: the page it opened over. */
  const behind = $derived(
    editing && selected
      ? `/instances?${new URLSearchParams({ namespace, kind: selected.crd, name: selected.name }).toString()}`
      : projectAddress(namespace),
  );

  const viewing = $derived(!!(kind && name) || !!editing);
</script>

{#if viewing}
  <nav class="crumbs" aria-label="Breadcrumb">
    <a href={projectAddress(namespace)} use:link>{namespace}</a>
    <span aria-hidden="true">/</span>
    <span aria-current="page" class="mono">{name}</span>
  </nav>
  {#if !data}
    <p class="text-secondary" aria-live="polite">Loading instance</p>
  {:else if selected}
    <!-- A view of its own per instance: nothing revealed in one shows in
         another. -->
    {#key `${namespace}/${selected.crd}/${selected.name}`}
      <div inert={!!form}>
        <InstanceDetail
          instance={selected}
          instances={data.instances}
          {namespace}
          {panel}
          {now}
        />
      </div>
    {/key}
  {:else}
    <EmptyState title="No such instance">
      There is no {kind || "instance"} named <code>{name}</code> in {namespace}
      that your account may read.
    </EmptyState>
  {/if}
{:else}
  <div class="project-page" inert={!!form}>
    <Project {namespace} {place} {data} {now} {panel} />
  </div>
{/if}

{#if form}
  <FormPanel onclose={() => navigate(behind)}>
    {#key param("template") + param("namespace") + param("name")}
      <Create edit={form === "edit"} />
    {/key}
  </FormPanel>
{/if}

<style>
  /* The project page fills the main area, which its canvas scrolls in. */
  .project-page {
    height: 100%;
  }
</style>
