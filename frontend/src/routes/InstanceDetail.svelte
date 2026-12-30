<!--
  One instance, in the resource panel's tabs, the tab in the address. Edit
  and Delete, above the tabs. Overview: its kind, template, linked to the
  catalog, and version; its outputs; the resources it uses, each with its
  readiness and, when the person may read it, a link to its own view; the
  grants that share it and the claims on it; the workloads it rendered; its
  volumes, those it rendered and those the objects it rendered own; and its
  conditions, those that need attention first and marked, the others
  folded away. Each section between the outputs and the conditions shows
  only when it has rows or a permission to name. The outputs show in the
  order, with the labels, masking, copy buttons and links its template's
  hints give. A masked output stays masked until a click; a secret one is
  read from the API server as the person, to reveal or copy it, and one who
  may not read its Secret, the claims, a kind of workload or the volumes
  sees the permission it takes. Tree: the objects it rendered and what they
  own; Events: what Kubernetes reported about them; Logs: a pod's logs. The
  command palette can copy its outputs, open its logs, edit and delete it.

  An instance that is not ready says why under its name, in words, never
  with its template's expression: only the Kubernetes tab shows one, in a
  condition's message, folded. Activity cuts each change to two lines.

  Docked in the project page's sidebar, it is the same view: its title is
  a level-2 heading, which takes the focus when it opens, the instances it
  links to open in the sidebar too, and Edit opens the form there. Each
  resource it uses has an "Env mapping" link that opens, in the sidebar,
  the variables that read it, as a click on its edge does: the keyboard's
  way to an edge, for a person who may only read it too. It lays itself
  out by its own width, not the window's.
-->
<script lang="ts">
  import { Button, Status, type StatusKind } from "@appbahn/design";
  import {
    revealSecret,
    type Dependency,
    type Instance,
    type Output,
    type Panel,
  } from "../lib/api";
  import { SvelteURLSearchParams } from "svelte/reactivity";
  import { age, ago } from "../lib/age";
  import { conditionSignal, isNote, signal, words } from "../lib/health";
  import Info from "@lucide/svelte/icons/info";
  import { changes } from "../lib/activity";
  import { registerCommands, type Command } from "../lib/palette.svelte";
  import { rememberNamespace } from "../lib/namespace.svelte";
  import { link, navigate, param, route } from "../lib/router.svelte";
  import { sidebarAddress } from "../lib/selection.svelte";
  import InstanceActions from "./InstanceActions.svelte";
  import InstanceEvents from "./InstanceEvents.svelte";
  import InstanceLogs from "./InstanceLogs.svelte";
  import InstanceState from "./InstanceState.svelte";
  import InstanceTree from "./InstanceTree.svelte";
  import InstanceWorkloads from "./InstanceWorkloads.svelte";
  import Clamped from "../components/Clamped.svelte";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import TemplateIcon from "../components/TemplateIcon.svelte";
  import {
    template,
    templateOfKind,
    titleOf,
    words as kindWords,
  } from "../lib/templates.svelte";

  let {
    instance,
    namespace,
    panel,
    now,
    instances = [],
    docked = false,
  }: {
    /** Whether it shows in the project page's sidebar. */
    docked?: boolean;
    /** The namespace's instances, to link those that use this one. */
    instances?: Instance[];
    instance: Instance;
    namespace: string;
    /** Its tree and events; undefined until they come. */
    panel: Panel | undefined;
    now: number;
  } = $props();

  /** The tabs, in the resource panel's order: what a developer reads
   * first, then what Kubernetes made of it. */
  const tabs = [
    { id: "overview", title: "Overview" },
    { id: "logs", title: "Logs" },
    { id: "activity", title: "Activity" },
    { id: "kubernetes", title: "Kubernetes" },
  ];

  /** The tabs' earlier names, which old addresses still carry. */
  const renamed: Record<string, string> = {
    tree: "kubernetes",
    events: "activity",
  };

  const tab = $derived.by(() => {
    const asked = renamed[param("tab")] ?? param("tab");
    return tabs.some((t) => t.id === asked) ? asked : "overview";
  });

  const entry = $derived(template(instance.template));
  /** The level of its sections' headings: one below its title's. */
  const sub = $derived(docked ? "h3" : "h2");

  /** The address it serves at: its first output shown as a link. */
  const address = $derived(
    instance.outputs.find(
      (o) =>
        o.link && !o.masked && !o.secret && /^https?:\/\//.test(o.value ?? ""),
    )?.value ?? undefined,
  );

  /** The address of this view on the tab `id`. */
  function tabAddress(id: string): string {
    const query = new SvelteURLSearchParams(route.search);
    if (id === "overview") query.delete("tab");
    else query.set("tab", id);
    return `${route.path}?${query.toString()}`;
  }

  /** The secret values revealed, by output name. */
  let revealed: Record<string, string> = $state({});
  /** Why a reveal or a copy failed, by output name. */
  let failed: Record<string, string> = $state({});
  /** The outputs just copied, by output name. */
  let copied: Record<string, boolean> = $state({});
  /** What a screen reader hears after a copy. */
  let announced = $state("");
  /** Edit and Delete, for the command palette to run. */
  let actions: ReturnType<typeof InstanceActions> | undefined = $state();

  const shared = $derived(
    instance.grants.length > 0 ||
      instance.claims.length > 0 ||
      !!instance.grantsDenied ||
      !!instance.claimsDenied,
  );

  /** The instance this view shows: a reveal answered for another is
   * dropped. */
  // The namespace viewed is the one the person works in.
  $effect(() => rememberNamespace(namespace));

  const shown = $derived(`${namespace}/${instance.crd}/${instance.name}`);

  /** What a resource is to this one, when its name does not say: the slot
   * it fills, as words, or the list it is an entry of. */
  function slotLabel(d: Dependency): string {
    const slot = d.slot.split(/[.[]/)[0];
    if (d.slot.includes("[")) return `in ${kindWords(slot).toLowerCase()}`;
    return slot === d.name ? "" : `as ${slot}`;
  }

  /** The view of an instance here that uses this one. */
  function consumerView(u: Instance["usedBy"][number]): string | undefined {
    if (u.namespace && u.namespace !== namespace) return undefined;
    const found = instances.find((i) => i.kind === u.kind && i.name === u.name);
    if (!found) return undefined;
    if (docked) {
      return sidebarAddress(namespace, {
        select: `${found.crd}/${found.name}`,
      });
    }
    return `/instances?${new URLSearchParams({ namespace, kind: found.crd, name: found.name }).toString()}`;
  }

  /** Whether it runs pods, so it has logs to show. */
  const runs = $derived(
    instance.workloads.some((w) =>
      [
        "Deployment",
        "StatefulSet",
        "DaemonSet",
        "Job",
        "CronJob",
        "Pod",
      ].includes(w.kind),
    ) || !!panel?.objects.some((o) => o.kind === "Pod"),
  );

  /** What runs, in one line: its replicas, or its workloads' health. */
  const running = $derived.by(() => {
    const healths = instance.workloads.map((w) => w.health).filter((h) => !!h);
    const worst = (["missing", "degraded", "progressing"] as const).find((h) =>
      healths.includes(h),
    );
    const replicas = instance.workloads
      .flatMap((w) => w.facts)
      .find((f) => f.label === "Replicas")?.value;
    return {
      signal: worst ? signal[worst] : ("ready" as StatusKind),
      text: replicas ?? (worst ? words[worst] || worst : "Healthy"),
    };
  });

  /** The template's notes, such as why an app runs one pod. */
  const notes = $derived(instance.conditions.filter(isNote));

  /** A slot as the instance names it: the slot, or the entry of a list. */
  function slotName(d: Dependency): string {
    return d.entry ? `${d.slot}.${d.entry}` : d.slot;
  }

  /** The env mapping of the edge of a slot it fills, in the sidebar. */
  function mapping(d: Dependency): string {
    const edge = `${namespace}/${instance.crd}/${instance.name}>${d.slot}/${d.entry ?? ""}`;
    return sidebarAddress(namespace, { edge });
  }

  /** The view of a resource the instance uses. */
  function view(d: Dependency): string | undefined {
    if (!d.readable || !d.crd) return undefined;
    if (docked && (!d.namespace || d.namespace === namespace)) {
      return sidebarAddress(namespace, { select: `${d.crd}/${d.name}` });
    }
    const query = new URLSearchParams({
      namespace: d.namespace ?? namespace,
      kind: d.crd,
      name: d.name,
    });
    return `/instances?${query.toString()}`;
  }

  /** An output's value: a secret one read from the API server as the
   * person, any other from the instance's status. */
  async function valueOf(o: Output): Promise<string> {
    if (!o.secret) return o.value ?? "";
    const secret = instance.bindingSecret;
    if (!secret) throw new Error("It has no binding Secret yet.");
    return revealSecret(namespace, secret, o.name);
  }

  async function toggle(o: Output): Promise<void> {
    if (o.name in revealed) {
      delete revealed[o.name];
      return;
    }
    const asked = shown;
    try {
      const value = await valueOf(o);
      if (asked !== shown) return;
      revealed[o.name] = value;
      delete failed[o.name];
    } catch (e) {
      if (asked !== shown) return;
      failed[o.name] = e instanceof Error ? e.message : String(e);
    }
  }

  /** Puts an output's value on the clipboard, without showing it. */
  async function copy(o: Output): Promise<void> {
    const asked = shown;
    try {
      await navigator.clipboard.writeText(await valueOf(o));
      if (asked !== shown) return;
      delete failed[o.name];
      copied[o.name] = true;
      announced = `Copied ${o.label || o.name}`;
      setTimeout(() => {
        delete copied[o.name];
        announced = "";
      }, 2000);
    } catch (e) {
      if (asked !== shown) return;
      failed[o.name] = e instanceof Error ? e.message : String(e);
    }
  }

  /** Whether the person may read a secret output's value. */
  const readable = (o: Output): boolean =>
    !o.secret || !!instance.reveal?.allowed;

  /** What a disabled button says it takes. */
  const takes = $derived(
    `Takes ${instance.reveal?.permission ?? "reading the Secret"}`,
  );

  /** Why an output may not be copied, if it may not. */
  function copyBlocked(o: Output): string | undefined {
    if (!readable(o)) return takes;
    if (!o.secret && !o.value) return "It has no value";
    return undefined;
  }

  /** The commands of this view in the command palette, under the
   * instance's name. */
  $effect(() =>
    registerCommands(() => {
      const group = instance.name;
      const outputs = instance.outputs
        .filter((o) => o.copy && (o.secret || !!o.value))
        .map((o): Command => ({
          id: `instance/copy/${o.name}`,
          group,
          label: `Copy ${o.label || o.name}`,
          keywords: [o.name, "output"],
          disabled: readable(o) ? undefined : instance.reveal?.permission,
          run: () => void copy(o),
        }));
      const action = (
        id: string,
        label: string,
        allowed: { allowed: boolean; permission: string },
        run: () => void,
      ): Command => ({
        id: `instance/${id}`,
        group,
        label,
        disabled: allowed.allowed ? undefined : allowed.permission,
        run,
      });
      return [
        ...outputs,
        {
          id: "instance/logs",
          group,
          label: "Open logs",
          keywords: ["pod"],
          run: () => navigate(tabAddress("logs")),
        },
        ...(instance.edit
          ? [action("edit", "Edit", instance.edit, () => actions?.edit())]
          : []),
        ...(instance.delete
          ? [action("delete", "Delete", instance.delete, () => actions?.ask())]
          : []),
      ];
    }),
  );

  type Condition = Instance["conditions"][number];
  interface Rated {
    c: Condition;
    signal: StatusKind;
  }

  /** How urgent a signal is: errors first. */
  const urgency: Partial<Record<StatusKind, number>> = {
    error: 0,
    degraded: 1,
    pending: 2,
  };

  const rated = $derived(
    instance.conditions.map((c): Rated => ({ c, signal: conditionSignal(c) })),
  );
  /** The conditions that are not as they should be, the most urgent
   * first. */
  const attention = $derived(
    rated
      .filter((r) => r.signal !== "ready")
      .sort((a, b) => (urgency[a.signal] ?? 3) - (urgency[b.signal] ?? 3)),
  );
  const fine = $derived(rated.filter((r) => r.signal === "ready"));

  /** What a condition that needs attention says on Overview: why the
   * instance is not ready, for its `Ready`; else its message, unless it
   * holds a template's expression, which only the Kubernetes tab shows. */
  function plain(c: Condition): string {
    if (c.type === "Ready") return instance.why?.detail ?? "";
    return c.message.includes("${") ? "" : c.message;
  }

  /** The first letter of `text` in upper case. */
  function capital(text: string): string {
    return text.charAt(0).toUpperCase() + text.slice(1);
  }

  /** A message longer than this folds after its first line. */
  const LONG = 160;

  /** The address a shown value links to: an http or https URL only. */
  function href(o: Output, value: string): string | undefined {
    if (!o.link) return undefined;
    try {
      const url = new URL(value);
      return url.protocol === "http:" || url.protocol === "https:"
        ? url.href
        : undefined;
    } catch {
      return undefined;
    }
  }
</script>

<!-- What the person may not see, and the permission it takes. -->
{#snippet missing(section: string, what: string, permission: string)}
  <p class="text-secondary missing" data-missing-permission={section}>
    {what} takes
    <span class="mono">
      {permission}
    </span>, which you do not have.
  </p>
{/snippet}

<!-- A condition's message: one that holds a template's expression folds
  away, and opens on a click as code; a long one folds after its first
  line. -->
{#snippet message(text: string)}
  {#if text.includes("${")}
    <details class="long" data-expression>
      <summary>
        <span class="first">The template's expression</span>
        <span class="less">Hide the expression</span>
      </summary>
      <p class="mono">{text}</p>
    </details>
  {:else if text.length > LONG}
    <details class="long">
      <summary>
        <span class="first">{text.split("\n")[0]}</span>
        <span class="less">Less</span>
      </summary>
      <p>{text}</p>
    </details>
  {:else}
    <span>{text}</span>
  {/if}
{/snippet}

{#snippet conditionTable(rows: Rated[])}
  <table>
    <colgroup>
      <col class="col-type" />
      <col class="col-status" />
      <col class="col-reason" />
      <col />
      <col class="col-since" />
    </colgroup>
    <thead>
      <tr>
        <th scope="col">Type</th>
        <th scope="col">Status</th>
        <th scope="col">Reason</th>
        <th scope="col">Message</th>
        <th scope="col">Since</th>
      </tr>
    </thead>
    <tbody>
      {#each rows as r (r.c.type)}
        <tr
          data-condition={r.c.type}
          data-status={r.c.status}
          data-signal={r.signal}
        >
          <td class="key" data-label="Type">{r.c.type}</td>
          <td data-label="Status">
            <span class="cell-status">
              <Status status={r.signal} />
              <span class="mono text-secondary note">{r.c.status}</span>
            </span>
          </td>
          <td class="mono" data-label="Reason">
            {#if r.c.reason !== r.c.type}{r.c.reason}{/if}
          </td>
          <td class="message" data-label="Message">
            {@render message(r.c.message)}
          </td>
          <td class="text-secondary" data-label="Since">
            {age(r.c.lastTransitionTime, now)}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
{/snippet}

<div class="detail">
  <div class="top">
    <header
      class="identity"
      data-instance={instance.name}
      data-state={instance.state}
    >
      <TemplateIcon icon={entry?.icon} size={40} />
      <div class="who">
        <div class="title-row">
          <svelte:element
            this={docked ? "h2" : "h1"}
            class="title"
            tabindex={docked ? -1 : undefined}
            data-sidebar-title={docked ? "" : undefined}
          >
            {instance.name}
          </svelte:element>
          <div role="status" aria-live="polite" aria-atomic="true">
            <InstanceState state={instance.state} />
          </div>
        </div>
        {#if instance.why}
          <p
            class="why"
            data-why={instance.why.source}
            data-failed={instance.why.failed}
          >
            <span class="why-short">{capital(instance.why.short)}.</span>
            <span class="text-secondary">{instance.why.detail}</span>
          </p>
        {/if}
        {#if address}
          <a
            class="address"
            href={address}
            target="_blank"
            rel="noopener noreferrer"
          >
            {address.replace(/^https?:\/\//, "").replace(/\/$/, "")}
          </a>
        {/if}
        <p class="text-secondary about">
          <span>{titleOf(entry, instance.kind)}</span>
          {#each instance.columns as c, n (n)}
            <span data-cell={c.name}>{c.name} {c.value ?? "–"}</span>
          {/each}
          <span>created {ago(instance.created, now)}</span>
        </p>
      </div>
    </header>
    <div class="top-actions">
      {#if address}
        <a
          class="button secondary"
          href={address}
          target="_blank"
          rel="noopener noreferrer"
          data-open
        >
          <ExternalLink size={16} strokeWidth={1.5} aria-hidden="true" />
          Open
        </a>
      {/if}
      <InstanceActions bind:this={actions} {instance} {namespace} {docked} />
    </div>
  </div>

  <nav class="tabs" aria-label="Resource panel">
    {#each tabs.filter((t) => t.id !== "logs" || runs || tab === "logs") as t (t.id)}
      <a
        href={tabAddress(t.id)}
        use:link
        data-tab={t.id}
        aria-current={tab === t.id ? "page" : undefined}
      >
        {t.title}
      </a>
    {/each}
  </nav>

  {#if tab === "kubernetes"}
    <dl class="facts">
      <div>
        <dt class="label">Kind</dt>
        <dd class="mono">{instance.crd}</dd>
      </div>
      <div>
        <dt class="label">Template</dt>
        <dd class="mono">
          {#if instance.template}
            <a
              href={`/platform?${new URLSearchParams({ template: instance.template }).toString()}`}
              use:link
            >
              {instance.template}
            </a>
            {instance.templateVersion}
          {:else}
            –
          {/if}
        </dd>
      </div>
      <div>
        <dt class="label">Generation</dt>
        <dd class="mono">
          {instance.observedGeneration ?? "–"} of {instance.generation ?? "–"}
        </dd>
      </div>
      {#if instance.bindingSecret}
        <div>
          <dt class="label">Binding Secret</dt>
          <dd class="mono">{instance.bindingSecret}</dd>
        </div>
      {/if}
    </dl>
    {#if instance.workloads.length > 0 || instance.workloadsDenied?.length}
      <section class="section" data-section="workloads">
        <svelte:element this={sub}>Workloads</svelte:element>
        {#if instance.workloadsDenied?.length}
          {@render missing(
            "workloads",
            "Seeing all of its workloads",
            instance.workloadsDenied.join(", "),
          )}
        {/if}
        {#if instance.workloads.length > 0}
          <InstanceWorkloads workloads={instance.workloads} />
        {/if}
      </section>
    {/if}
    <section class="section" data-section="objects">
      <svelte:element this={sub}>Objects</svelte:element>
      {#if panel}
        <InstanceTree {panel} />
      {:else}
        <p class="text-secondary" aria-live="polite">Loading its objects</p>
      {/if}
    </section>
    {#if instance.volumes.length > 0 || instance.volumesDenied}
      <section class="section" data-section="volumes">
        <svelte:element this={sub}>Volumes</svelte:element>
        {#if instance.volumesDenied}
          {@render missing(
            "volumes",
            "Seeing all of its volumes, and their phase,",
            instance.volumesDenied,
          )}
        {/if}
        {#if instance.volumes.length > 0}
          <table class="volumes">
            <thead>
              <tr>
                <th scope="col">Claim</th>
                <th scope="col">Requested</th>
                <th scope="col">Capacity</th>
                <th scope="col">StorageClass</th>
                <th scope="col">Access modes</th>
                <th scope="col">Phase</th>
                <th scope="col">Volume</th>
              </tr>
            </thead>
            <tbody>
              {#each instance.volumes as v (v.claim)}
                <tr
                  data-volume={v.claim}
                  data-health={v.health ?? ""}
                  data-phase={v.phase ?? ""}
                  data-via={v.via ? `${v.via.kind}/${v.via.name}` : undefined}
                >
                  <td data-label="Claim">
                    <div class="claim">
                      <span class="mono key">{v.claim}</span>
                      {#if v.via}
                        <span class="text-secondary note via">
                          via {v.via.kind}
                          <span class="mono">{v.via.name}</span>
                        </span>
                      {/if}
                    </div>
                  </td>
                  <td class="mono" data-label="Requested">
                    {v.requested ?? "–"}
                  </td>
                  <td class="mono" data-label="Capacity">
                    {v.capacity ?? "–"}
                  </td>
                  <td class="mono" data-label="Class">
                    {v.storageClass ?? "–"}
                  </td>
                  <td class="mono" data-label="Access">
                    {v.accessModes.join(", ") || "–"}
                  </td>
                  <td data-label="Phase">
                    {#if v.health}
                      <span class="cell-status">
                        <Status status={signal[v.health]} />
                        <span class="text-secondary note phase">
                          {v.phase ?? words[v.health]}
                        </span>
                      </span>
                    {:else}
                      –
                    {/if}
                  </td>
                  <td class="mono" data-label="Volume">{v.volume ?? "–"}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      </section>
    {/if}
    <section class="section" data-section="conditions">
      <svelte:element this={sub}>Conditions</svelte:element>
      {#if instance.conditions.length === 0}
        <p class="text-secondary">The controller has not reported on it yet.</p>
      {:else}
        <div class="conditions">
          {#if attention.length > 0}
            {@render conditionTable(attention)}
          {/if}
          {#if fine.length > 0}
            <details data-conditions-ok>
              <summary class="text-secondary">
                {fine.length}
                {fine.length === 1 ? "condition" : "conditions"} OK
              </summary>
              {@render conditionTable(fine)}
            </details>
          {/if}
        </div>
      {/if}
    </section>
  {:else if tab === "activity"}
    {@const history = changes([instance])}
    <section class="section" data-section="changes">
      <svelte:element this={sub}>Changes</svelte:element>
      {#if history.length === 0}
        <p class="text-secondary">Nothing has changed yet.</p>
      {:else}
        <ol class="history">
          {#each history as e (e.condition.type)}
            <li class="change {e.signal}" data-change={e.condition.type}>
              <span class="dot" aria-hidden="true"></span>
              <Clamped>
                {#if e.note}
                  {e.said}
                {:else}
                  It {e.said}{#if e.message}:
                    <span class="text-secondary" data-message>
                      {e.message}
                    </span>{/if}
                {/if}
              </Clamped>
              <span class="when text-secondary">
                {ago(e.condition.lastTransitionTime, now)}
              </span>
            </li>
          {/each}
        </ol>
      {/if}
    </section>
    <section class="section" data-section="events">
      <svelte:element this={sub}>Kubernetes events</svelte:element>
      {#if panel}
        <InstanceEvents {panel} {now} />
      {:else}
        <p class="text-secondary" aria-live="polite">Loading its events</p>
      {/if}
    </section>
  {:else if tab === "logs"}
    {#if panel}
      <InstanceLogs {panel} {namespace} />
    {:else}
      <p class="text-secondary" aria-live="polite">Loading its pods</p>
    {/if}
  {:else}
    <div class="overview">
      <div class="col-main">
        {#if notes.length > 0 || attention.length > 0}
          <ul class="notes" data-section="notes">
            {#each attention as r (r.c.type)}
              <li class="alert" data-attention={r.c.type}>
                <Status status={r.signal} />
                <span>
                  <b>{kindWords(r.c.type)}</b>{#if plain(r.c)}: {plain(
                      r.c,
                    )}{/if}
                </span>
              </li>
            {/each}
            {#each notes as c (c.type)}
              <li class="note-item" data-note={c.type}>
                <Info size={16} strokeWidth={1.5} aria-hidden="true" />
                <span>
                  {c.message.charAt(0).toUpperCase() + c.message.slice(1)}
                </span>
              </li>
            {/each}
          </ul>
        {/if}
        <section class="section" data-section="outputs">
          <svelte:element this={sub}>Outputs</svelte:element>
          {#if instance.outputs.length === 0}
            <p class="text-secondary">It has written no outputs.</p>
          {:else}
            {#if instance.reveal && !instance.reveal.allowed}
              {@render missing(
                "reveal",
                "Revealing a secret value",
                instance.reveal.permission,
              )}
            {/if}
            <table class="outputs">
              <colgroup>
                <col class="col-key" />
                <col />
              </colgroup>
              <thead class="visually-hidden">
                <tr>
                  <th scope="col">Key</th>
                  <th scope="col">Value</th>
                </tr>
              </thead>
              <tbody>
                {#each instance.outputs as o (o.name)}
                  {@const value = o.masked ? revealed[o.name] : (o.value ?? "")}
                  {@const visible = !o.masked || o.name in revealed}
                  {@const blocked = copyBlocked(o)}
                  <tr
                    data-output={o.name}
                    data-secret={o.secret}
                    data-masked={o.masked}
                  >
                    <td data-label="Key">
                      <div class="output-key">
                        {#if o.label}
                          <span class="output-label" title={o.name}>
                            {o.label}
                          </span>
                        {:else}
                          <span class="mono key">{o.name}</span>
                        {/if}
                      </div>
                    </td>
                    <td data-label="Value">
                      <div class="value-cell">
                        {#if visible && value}
                          {@const to = href(o, value)}
                          {#if to}
                            <a
                              class="mono"
                              href={to}
                              target="_blank"
                              rel="noopener noreferrer"
                              data-revealed={o.masked ? "" : undefined}
                            >
                              {value}
                            </a>
                          {:else}
                            <span
                              class="mono"
                              class:long={value.length > 60}
                              title={value.length > 60 ? value : undefined}
                              data-revealed={o.masked ? "" : undefined}
                            >
                              {value}
                            </span>
                          {/if}
                        {:else if visible}
                          <span
                            class="none"
                            data-revealed={o.masked ? "" : undefined}
                          >
                            –
                          </span>
                        {:else}
                          <span class="mono masked" data-masked-value>
                            <span aria-hidden="true">••••••••</span>
                            <span class="visually-hidden">hidden</span>
                          </span>
                        {/if}
                        <span class="output-buttons">
                          {#if o.masked}
                            <Button
                              variant="ghost"
                              disabled={!readable(o)}
                              title={readable(o) ? undefined : takes}
                              onclick={() => toggle(o)}
                            >
                              {o.name in revealed ? "Hide" : "Reveal"}
                            </Button>
                          {/if}
                          {#if o.copy && (o.secret || !!o.value)}
                            <Button
                              variant="ghost"
                              disabled={!!blocked}
                              title={blocked}
                              onclick={() => copy(o)}
                            >
                              {copied[o.name] ? "Copied" : "Copy"}
                            </Button>
                          {/if}
                        </span>
                      </div>
                      {#if (o.masked || o.copy) && !readable(o)}
                        <p class="text-secondary note" data-takes>{takes}</p>
                      {/if}
                      {#if failed[o.name]}
                        <p class="error" role="alert">{failed[o.name]}</p>
                      {/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
            <span class="visually-hidden" aria-live="polite">{announced}</span>
          {/if}
        </section>

        {#if shared}
          <section class="section" data-section="shared">
            <svelte:element this={sub}>Shared with</svelte:element>
            {#if instance.grants.length > 0}
              <table class="grants">
                <thead>
                  <tr>
                    <th scope="col">Grant</th>
                    <th scope="col">To</th>
                    <th scope="col">Namespaces</th>
                  </tr>
                </thead>
                <tbody>
                  {#each instance.grants as g (g.name)}
                    <tr
                      data-grant={g.name}
                      data-namespaces={g.namespaces.join(" ")}
                    >
                      <td class="mono key" data-label="Grant">{g.name}</td>
                      <td class="mono" data-label="To">{g.to.join("; ")}</td>
                      <td class="mono" data-label="Admits">
                        {g.namespaces.join(", ") || "–"}
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {:else if instance.grantsDenied}
              {@render missing(
                "grants",
                "Seeing its grants",
                instance.grantsDenied,
              )}
            {/if}
            {#if instance.claims.length > 0}
              <table class="claims">
                <thead>
                  <tr>
                    <th scope="col">Consumer</th>
                    <th scope="col">Namespace</th>
                    <th scope="col">Slot</th>
                    <th scope="col">Ready</th>
                  </tr>
                </thead>
                <tbody>
                  {#each instance.claims as c (c.name)}
                    <tr
                      data-claim={c.name}
                      data-consumer={c.consumer}
                      data-namespace={c.namespace}
                      data-ready={c.ready}
                    >
                      <td data-label="Consumer">
                        <span class="kind">{c.kind}</span>
                        <span class="mono">{c.consumer}</span>
                      </td>
                      <td class="mono" data-label="Namespace">{c.namespace}</td>
                      <td class="mono" data-label="Slot">{c.slot}</td>
                      <td data-label="Ready">
                        <span class="cell-status">
                          <Status status={c.ready ? "ready" : "pending"} />
                          {#if c.message}
                            <span class="text-secondary note">{c.message}</span>
                          {/if}
                        </span>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {:else if instance.claimsDenied}
              {@render missing(
                "claims",
                "Seeing its claims",
                instance.claimsDenied,
              )}
            {/if}
          </section>
        {/if}

        {#if runs}
          <section class="section" data-section="running">
            <svelte:element this={sub}>Running</svelte:element>
            <p class="running">
              <Status status={running.signal} />
              <span>{running.text}</span>
              <a class="quiet" href={tabAddress("kubernetes")} use:link>
                Details
              </a>
            </p>
          </section>
        {/if}
      </div>
      <aside class="col-side">
        {#if instance.dependencies.length > 0}
          <section class="section" data-section="uses">
            <svelte:element this={sub}>Uses</svelte:element>
            <ul class="links">
              {#each instance.dependencies as d (`${d.slot}/${d.entry ?? ""}`)}
                {@const href = view(d)}
                {@const used = templateOfKind(d.kind, d.crd)}
                <li
                  class="link-item"
                  data-dependency={slotName(d)}
                  data-kind={d.kind}
                  data-name={d.name}
                  data-ready={d.ready}
                >
                  <TemplateIcon icon={used?.icon} size={32} />
                  <span class="link-body">
                    <span class="link-top">
                      <span class="link-name" data-cell="name">
                        {#if href}
                          <a {href} use:link>{d.name}</a>
                        {:else}
                          {d.name}
                        {/if}
                      </span>
                      <span class="cell-status" data-cell="ready">
                        <Status status={d.ready ? "ready" : "pending"} />
                        {#if !d.ready && !instance.templateVersion}
                          <span class="text-secondary note" data-waits>
                            The first render waits for it
                          </span>
                        {/if}
                      </span>
                    </span>
                    <span class="link-meta text-secondary">
                      <span data-cell="kind" data-value={d.kind}>
                        {titleOf(used, d.kind)}
                      </span>
                      {#if slotLabel(d)}
                        · {slotLabel(d)}
                      {/if}
                      <span
                        class="visually-hidden"
                        data-cell="slot"
                        data-value={slotName(d)}
                      ></span>
                      {#if d.namespace}
                        · from <span class="mono" data-cell="namespace">
                          {d.namespace}
                        </span>
                      {/if}
                    </span>
                    {#if docked}
                      <a
                        class="mapping"
                        href={mapping(d)}
                        use:link
                        aria-label="Env mapping: {instance.name} uses {d.name} as {slotName(
                          d,
                        )}"
                        data-env-mapping-link={slotName(d)}
                      >
                        Env mapping
                      </a>
                    {/if}
                  </span>
                </li>
              {/each}
            </ul>
          </section>
        {/if}

        {#if instance.usedBy.length > 0}
          <section class="section" data-section="used-by">
            <svelte:element this={sub}>Used by</svelte:element>
            <ul class="links">
              {#each instance.usedBy as u (`${u.namespace ?? ""}/${u.kind}/${u.name}`)}
                <li class="link-item" data-used-by={u.name}>
                  <span class="link-body">
                    <span class="link-name">
                      {#if consumerView(u)}
                        <a href={consumerView(u)} use:link>{u.name}</a>
                      {:else}
                        {u.name}
                      {/if}
                    </span>
                    <span class="link-meta text-secondary">
                      {kindWords(u.kind)}{u.namespace &&
                      u.namespace !== namespace
                        ? ` · in ${u.namespace}`
                        : ""}
                    </span>
                  </span>
                </li>
              {/each}
            </ul>
          </section>
        {/if}
      </aside>
    </div>
  {/if}
</div>

<style>
  /* It lays out by its own width: in the sidebar as narrow as a phone's
     screen, whatever the window's. */
  .detail {
    container: detail / inline-size;
  }

  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .identity {
    display: flex;
    gap: var(--space-2);
    min-width: 0;
  }

  .who {
    min-width: 0;
  }

  .title-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1) var(--space-2);
  }

  .title {
    font-size: var(--text-2xl);
    overflow-wrap: anywhere;
  }

  .title:focus {
    outline: none;
  }

  .about {
    margin-top: var(--space-1);
  }

  /* Why it is not ready, under the name. */
  .why {
    margin: var(--space-1) 0 0;
    overflow-wrap: anywhere;
  }

  .why-short {
    font-weight: 500;
  }

  .top-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: var(--space-1);
  }

  .top-actions :global(.missing) {
    flex-basis: 100%;
  }

  .address {
    display: inline-block;
    margin-top: calc(var(--space-1) / 2);
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .about {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--space-1);
  }

  .about > span + span::before {
    content: "·";
    margin-right: var(--space-1);
    color: var(--text-tertiary);
  }

  .notes {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin: 0 0 var(--space-3);
    padding: 0;
    list-style: none;
  }

  .alert,
  .note-item {
    display: flex;
    gap: var(--space-2);
    align-items: baseline;
    padding: var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .note-item {
    align-items: flex-start;
    color: var(--text-secondary);
  }

  /* A long value, such as an image's digest, shows on one line; its
     title and its Copy button hold all of it. */
  .long {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .value-cell {
    min-width: 0;
  }

  .history {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .change {
    display: grid;
    grid-template-columns: var(--space-2) minmax(0, 1fr) auto;
    gap: var(--space-1);
    align-items: baseline;
    padding: var(--space-1) 0;
    border-top: 1px solid var(--border);
    font-size: var(--text-sm);
  }

  .change:first-child {
    border-top: none;
  }

  .change .dot {
    width: var(--space-1);
    height: var(--space-1);
    border-radius: var(--radius-card);
    background: var(--status-stopped);
  }

  .change.ready .dot {
    background: var(--status-ready);
  }

  .change.pending .dot {
    background: var(--status-pending);
  }

  .change.degraded .dot {
    background: var(--status-degraded);
  }

  .change.error .dot {
    background: var(--status-error);
  }

  .when {
    font-size: var(--text-xs);
    white-space: nowrap;
  }

  .running {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .quiet {
    font-size: var(--text-sm);
    color: var(--text-secondary);
  }

  .links a,
  .link-name a {
    color: var(--text-primary);
    text-decoration: none;
  }

  .links a:hover,
  .links a:focus-visible {
    color: var(--accent-text);
    text-decoration: underline;
  }

  .facts {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(10em, 1fr));
    gap: var(--space-2);
    margin: 0 0 var(--space-4);
  }

  dd {
    margin: var(--space-1) 0 0;
    overflow-wrap: anywhere;
  }

  .detail :is(h2, h3):not(.title) {
    margin-bottom: var(--space-2);
    font-family: var(--font-body);
    font-size: var(--text-md);
    font-weight: 600;
    letter-spacing: normal;
  }

  /* Dense, and the same columns in both tables, so the folded rows line
     up with those above them. */
  .conditions table {
    table-layout: fixed;
  }

  .conditions td {
    padding: var(--space-1) var(--space-2);
  }

  .col-type,
  .col-reason {
    width: 16%;
  }

  .col-status {
    width: 12em;
  }

  .col-since {
    width: 6em;
  }

  .conditions > details {
    margin-top: var(--space-1);
  }

  summary {
    cursor: pointer;
  }

  .conditions > details > summary {
    padding: var(--space-1) 0;
  }

  .first {
    display: inline-block;
    max-width: calc(100% - var(--space-2));
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    vertical-align: bottom;
  }

  .less,
  .long[open] .first {
    display: none;
  }

  .long[open] .less {
    display: inline;
    color: var(--text-secondary);
  }

  .long p {
    margin-top: var(--space-1);
  }

  .output-key {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .output-label {
    font-weight: 500;
  }

  .claim {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .overview {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 22rem;
    gap: var(--space-3);
    align-items: start;
  }

  .col-main,
  .col-side {
    min-width: 0;
  }

  .links {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .link-item {
    display: flex;
    gap: var(--space-2);
    align-items: flex-start;
    padding: var(--space-1) 0;
    border-top: 1px solid var(--border);
  }

  .link-item:first-child {
    border-top: none;
  }

  .link-body {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .link-top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-1);
  }

  .link-name {
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .link-meta {
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }

  .mapping {
    align-self: flex-start;
    font-size: var(--text-xs);
    color: var(--text-secondary);
    text-decoration: none;
  }

  .mapping:hover {
    color: var(--accent-text);
    text-decoration: underline;
  }

  @container detail (max-width: 1100px) {
    .overview {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .section {
    margin-bottom: var(--space-3);
    padding: var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
  }

  .section :global(td),
  .section :global(th) {
    border-color: var(--border);
  }

  .section table + table,
  .section .missing + table,
  .section table + .missing {
    margin-top: var(--space-2);
  }

  .cell-status {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
  }

  .note {
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .missing {
    margin: 0 0 var(--space-2);
    overflow-wrap: anywhere;
  }

  .col-key {
    width: 25%;
  }

  /* The value takes what is left; the buttons keep their place at the end
     of the row however long it is. */
  .value-cell {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--space-1);
  }

  .output-buttons {
    display: flex;
    gap: var(--space-1);
  }

  .value-cell + p,
  .note + .error {
    margin-top: var(--space-1);
  }

  .masked,
  .none {
    color: var(--text-tertiary);
  }

  .masked {
    letter-spacing: 0.1em;
  }

  td {
    overflow-wrap: anywhere;
  }

  .kind,
  .key {
    font-weight: 500;
  }

  @container detail (max-width: 640px) {
    thead {
      display: none;
    }

    .conditions table {
      table-layout: auto;
    }

    colgroup {
      display: none;
    }

    tr {
      display: flex;
      flex-direction: column;
      gap: var(--space-1);
      padding: var(--space-2) 0;
      border-bottom: 1px solid var(--border);
    }

    td,
    .conditions td {
      display: flex;
      gap: var(--space-2);
      padding: 0;
      border-bottom: none;
    }

    td::before {
      flex: 0 0 6em;
      content: attr(data-label);
      font-family: var(--font-body);
      font-size: var(--text-xs);
      font-weight: 400;
      color: var(--text-tertiary);
      text-transform: uppercase;
      letter-spacing: 0.08em;
    }
  }
</style>
