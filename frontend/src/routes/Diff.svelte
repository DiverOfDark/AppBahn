<!--
  How two environments of a project differ: the instances one has and the
  other does not, and for each both have, the parameters, the template
  version and the slots that differ. The instances that are the same fold
  away below. Live: the page follows the diff over the websocket, so a
  change in either environment shows without a reload. An instance of a
  kind the person may not list in one environment shows as not visible to
  them there, with the permission; a secret shows only as differing.
-->
<script lang="ts">
  import { Button, EmptyState } from "@appbahn/design";
  import ArrowLeftRight from "@lucide/svelte/icons/arrow-left-right";
  import {
    environmentDiff,
    watch,
    type EnvironmentDiff,
    type Filler,
    type InstanceDiff,
  } from "../lib/api";
  import { projectAddress, rememberNamespace } from "../lib/namespace.svelte";
  import {
    compareAddress,
    placeOf,
    rememberEnvironment,
  } from "../lib/projects.svelte";
  import { link, navigate, param } from "../lib/router.svelte";
  import { templateOfKind, titleOf } from "../lib/templates.svelte";

  const namespace = $derived(param("namespace"));
  const asked = $derived(param("with"));

  let diff: EnvironmentDiff | undefined = $state();
  let failed = $state("");

  const place = $derived(placeOf(namespace));
  const environments = $derived(place?.project.environments ?? []);
  /** The namespace compared with: the address's, else the one the backend
   * picked. */
  const other = $derived(asked || diff?.with.namespace || "");

  $effect(() => rememberNamespace(namespace));
  $effect(() => {
    if (place?.environment) rememberEnvironment(place.project.name, namespace);
  });

  $effect(() => {
    const ns = namespace;
    const w = asked;
    diff = undefined;
    failed = "";
    // The websocket's diff is the newer one: it follows every change, and
    // the first answer may arrive after it.
    let followed = false;
    environmentDiff(ns, w || undefined).then(
      (d) => {
        if (!followed && ns === namespace && w === asked) diff = d;
      },
      (e: unknown) => {
        failed = e instanceof Error ? e.message : String(e);
      },
    );
    return watch({
      namespace: ns,
      diff: w,
      onDiff: (d) => {
        if (d.from.namespace === ns && (!w || d.with.namespace === w)) {
          followed = true;
          diff = d;
          failed = "";
        }
      },
    });
  });

  function compare(from: string, to: string): void {
    navigate(compareAddress(from, to));
  }

  /** Picks the environment compared; the other one moves away from it when
   * they would be the same. */
  function pickFrom(event: Event): void {
    const from = (event.currentTarget as HTMLSelectElement).value;
    const to =
      from === other
        ? (environments.find((e) => e.namespace !== from)?.namespace ?? "")
        : other;
    compare(from, to);
  }

  function pickWith(event: Event): void {
    const to = (event.currentTarget as HTMLSelectElement).value;
    const from =
      to === namespace
        ? (environments.find((e) => e.namespace !== to)?.namespace ?? "")
        : namespace;
    compare(from, to);
  }

  const fromName = $derived(diff?.from.environment ?? "");
  const withName = $derived(diff?.with.environment ?? "");

  function view(i: InstanceDiff, ns: string): string {
    return `/instances?${new URLSearchParams({ namespace: ns, kind: i.crd, name: i.name }).toString()}`;
  }

  function kindTitle(kind: string, crd: string): string {
    return titleOf(templateOfKind(kind, crd), kind);
  }

  /** Where an instance is, in words. */
  function where(i: InstanceDiff): string {
    if (i.from === "hidden") return `Not visible to you in ${fromName}`;
    if (i.with === "hidden") return `Not visible to you in ${withName}`;
    if (i.with === "absent") return `Only in ${fromName}`;
    if (i.from === "absent") return `Only in ${withName}`;
    return `In both`;
  }

  function filler(f: Filler | undefined | null): string {
    if (!f) return "";
    return f.namespace
      ? `${f.kind} ${f.name} in ${f.namespace}`
      : `${f.kind} ${f.name}`;
  }

  function slotName(slot: string, entry?: string | null): string {
    return entry ? `${slot} · ${entry}` : slot;
  }

  const differing = $derived(diff?.instances.length ?? 0);
  const same = $derived(diff?.same.length ?? 0);
</script>

<nav class="crumbs" aria-label="Breadcrumb">
  <a href={projectAddress(namespace)} use:link>{namespace}</a>
  <span aria-hidden="true">/</span>
  <span aria-current="page">Compare</span>
</nav>

<header class="head">
  <h1 class="title">
    Compare {place?.project.name ?? "environments"}
  </h1>
  {#if environments.length > 1}
    <div class="pick" data-diff-pick>
      <label class="field">
        <span class="label">Environment</span>
        <select value={namespace} onchange={pickFrom} data-diff-from>
          {#each environments as e (e.namespace)}
            <option value={e.namespace}>{e.name}</option>
          {/each}
        </select>
      </label>
      <Button
        variant="ghost"
        aria-label="Swap the environments"
        disabled={!other}
        onclick={() => compare(other, namespace)}
        data-diff-swap
      >
        <ArrowLeftRight size={16} strokeWidth={1.5} aria-hidden="true" />
      </Button>
      <label class="field">
        <span class="label">Compared with</span>
        <select value={other} onchange={pickWith} data-diff-with>
          {#each environments as e (e.namespace)}
            <option value={e.namespace}>{e.name}</option>
          {/each}
        </select>
      </label>
    </div>
  {/if}
</header>

{#if failed && !diff}
  <EmptyState title="Nothing to compare">
    {failed}.
  </EmptyState>
{:else if !diff}
  <p class="text-secondary" aria-live="polite">Loading the diff</p>
{:else}
  <p class="summary text-secondary" aria-live="polite" data-diff-summary>
    {#if differing === 0}
      {fromName} and {withName} are the same{same > 0
        ? `: ${same} ${same === 1 ? "instance" : "instances"}`
        : ""}.
    {:else}
      {differing}
      {differing === 1 ? "instance differs" : "instances differ"}{same > 0
        ? ` · ${same} the same`
        : ""}
    {/if}
  </p>

  {#each diff.instances as i (`${i.crd}/${i.name}`)}
    <section
      class="instance"
      aria-labelledby={`diff-${i.crd}-${i.name}`}
      data-diff-instance={i.name}
      data-from={i.from}
      data-with={i.with}
    >
      <header class="instance-head">
        <h2 class="name" id={`diff-${i.crd}-${i.name}`}>
          <span class="mono">{i.name}</span>
          <span class="kind text-secondary">{kindTitle(i.kind, i.crd)}</span>
        </h2>
        <p class="where" data-diff-where>
          {where(i)}{#if i.hidden}:
            <span class="text-secondary">
              you lack <code class="permission">{i.hidden}</code>
            </span>{/if}
        </p>
        <p class="links">
          {#if i.from === "present"}
            <a href={view(i, diff.from.namespace)} use:link>
              Open in {fromName}
            </a>
          {/if}
          {#if i.with === "present"}
            <a href={view(i, diff.with.namespace)} use:link>
              Open in {withName}
            </a>
          {/if}
        </p>
      </header>

      {#if i.versions || i.parameters?.length || i.slots?.length}
        <table class="changes">
          <caption class="sr-only">How {i.name} differs</caption>
          <thead>
            <tr>
              <th scope="col">What</th>
              <th scope="col">{fromName}</th>
              <th scope="col">{withName}</th>
            </tr>
          </thead>
          <tbody>
            {#if i.versions}
              <tr data-diff-row="version">
                <th scope="row">Template version</th>
                <td>
                  <span class="env">{fromName}</span><span class="mono">
                    {i.versions.from || "not rendered"}
                  </span>
                </td>
                <td>
                  <span class="env">{withName}</span><span class="mono">
                    {i.versions.with || "not rendered"}
                  </span>
                </td>
              </tr>
            {/if}
            {#each i.parameters ?? [] as p (p.path)}
              <tr data-diff-row={`parameter:${p.path}`}>
                <th scope="row"><span class="mono">{p.path}</span></th>
                {#if p.secret}
                  <td colspan="2" class="secret">
                    Secret: the value differs, and is not shown
                  </td>
                {:else}
                  <td>
                    <span class="env">{fromName}</span>
                    {#if p.from != null}<span class="mono value">
                        {p.from}
                      </span>{:else}<span class="unset">not set</span>{/if}
                  </td>
                  <td>
                    <span class="env">{withName}</span>
                    {#if p.with != null}<span class="mono value">
                        {p.with}
                      </span>{:else}<span class="unset">not set</span>{/if}
                  </td>
                {/if}
              </tr>
            {/each}
            {#each i.slots ?? [] as s (`${s.slot}/${s.entry ?? ""}`)}
              <tr data-diff-row={`slot:${slotName(s.slot, s.entry)}`}>
                <th scope="row">
                  Uses as <span class="mono">{slotName(s.slot, s.entry)}</span>
                </th>
                <td>
                  <span class="env">{fromName}</span>
                  {#if s.from}<span class="value">
                      {filler(s.from)}
                    </span>{:else}<span class="unset">nothing</span>{/if}
                </td>
                <td>
                  <span class="env">{withName}</span>
                  {#if s.with}<span class="value">
                      {filler(s.with)}
                    </span>{:else}<span class="unset">nothing</span>{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
      {#if i.uncompared?.length}
        <p class="uncompared text-secondary">
          Secret parameters, not compared:
          {#each i.uncompared as path, n (path)}{n > 0 ? ", " : ""}<span
              class="mono"
            >
              {path}
            </span>{/each}
        </p>
      {/if}
    </section>
  {/each}

  {#if same > 0}
    <details class="same" data-diff-same>
      <summary>
        {same}
        {same === 1 ? "instance is" : "instances are"} the same in {fromName} and
        {withName}
      </summary>
      <ul>
        {#each diff.same as s (`${s.crd}/${s.name}`)}
          <li data-diff-same-instance={s.name}>
            <span class="mono">{s.name}</span>
            <span class="text-secondary">{kindTitle(s.kind, s.crd)}</span>
            {#if s.uncompared?.length}
              <span class="text-secondary">
                · secret parameters not compared
              </span>
            {/if}
          </li>
        {/each}
      </ul>
    </details>
  {/if}
{/if}

<style>
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--space-2);
    margin-bottom: var(--space-2);
  }

  .title {
    font-size: var(--text-2xl);
    overflow-wrap: anywhere;
  }

  .pick {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: var(--space-1);
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: calc(var(--space-1) / 2);
    font-size: var(--text-sm);
  }

  .label {
    color: var(--text-secondary);
  }

  select {
    min-width: 8rem;
    min-height: 36px;
    padding: 0 var(--space-1);
    border: 1px solid var(--border-control);
    border-radius: var(--radius-input);
    background: var(--bg-base);
    color: var(--text-primary);
    font: inherit;
  }

  .summary {
    margin-bottom: var(--space-4);
  }

  .instance {
    margin-bottom: var(--space-4);
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--bg-raised);
  }

  .instance-head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--space-1) var(--space-2);
    margin-bottom: var(--space-2);
  }

  .name {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--space-1);
    font-family: var(--font-body);
    font-size: var(--text-lg);
    overflow-wrap: anywhere;
  }

  .kind {
    font-size: var(--text-sm);
    font-weight: 400;
  }

  .where {
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .links {
    display: flex;
    gap: var(--space-2);
    margin-left: auto;
    font-size: var(--text-sm);
  }

  .permission {
    overflow-wrap: anywhere;
  }

  .changes {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--text-sm);
    table-layout: fixed;
  }

  .changes th,
  .changes td {
    padding: var(--space-1);
    border-top: 1px solid var(--border);
    text-align: left;
    vertical-align: top;
    overflow-wrap: anywhere;
  }

  .changes thead th {
    border-top: none;
    color: var(--text-secondary);
    font-weight: 600;
  }

  /* A parameter's path is case-sensitive: it shows as written. */
  .changes tbody th {
    font-weight: 500;
    color: var(--text-primary);
    font-size: var(--text-sm);
    letter-spacing: normal;
    text-transform: none;
  }

  .value {
    white-space: pre-wrap;
  }

  .unset {
    color: var(--text-tertiary);
    font-style: italic;
  }

  .secret {
    color: var(--text-secondary);
  }

  /* An environment's name beside its value, for the stacked rows of a
     narrow screen; the columns' heads say it on a wide one. */
  .env {
    display: none;
  }

  .uncompared {
    margin-top: var(--space-1);
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }

  .same summary {
    cursor: pointer;
    color: var(--text-secondary);
  }

  .same ul {
    margin: var(--space-1) 0 0;
    padding-left: var(--space-3);
  }

  .same li {
    padding: calc(var(--space-1) / 2) 0;
    overflow-wrap: anywhere;
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  @media (max-width: 640px) {
    .instance {
      padding: var(--space-2);
    }

    .links {
      margin-left: 0;
    }

    .changes thead {
      position: absolute;
      width: 1px;
      height: 1px;
      overflow: hidden;
      clip-path: inset(50%);
    }

    .changes tr,
    .changes th,
    .changes td {
      display: block;
    }

    .changes tbody th {
      padding-bottom: 0;
    }

    .changes td {
      border-top: none;
      padding-top: calc(var(--space-1) / 2);
      padding-bottom: calc(var(--space-1) / 2);
    }

    .changes tr {
      border-top: 1px solid var(--border);
    }

    .changes tbody th {
      border-top: none;
    }

    .env {
      display: inline-block;
      min-width: 4rem;
      margin-right: var(--space-1);
      color: var(--text-secondary);
    }
  }
</style>
