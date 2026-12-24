<!--
  The catalog: the cluster's templates, with the kind each generates, its
  version, whether the controller accepted it and whether the operators it
  needs are installed. A template whose operator is missing is greyed out
  with the missing CRD and its install hint. Templates that provide the same
  contract, its flavours, are grouped under the contract. Below, the kinds
  whose template was deleted, with their instance counts. Live: changes
  arrive over the websocket without a reload. With a template in the
  address, as the command palette opens it, that row is selected and
  scrolled into view. A filter narrows the rows by name, kind or group; `/`
  focuses it.
-->
<script lang="ts">
  import { EmptyState, Status, type StatusKind } from "@appbahn/design";
  import { tick } from "svelte";
  import { watch, type Catalog, type TemplateStatus } from "../lib/api";
  import {
    currentNamespace,
    projectAddress,
    rememberNamespace,
  } from "../lib/namespace.svelte";
  import { link, param } from "../lib/router.svelte";
  import { titleOf, usable } from "../lib/templates.svelte";

  let catalog: Catalog | undefined = $state();
  let query = $state("");
  let filterInput: HTMLInputElement | undefined = $state();

  /** The namespace new instances go to: the address's, or the one the
   * person worked in last. */
  const namespace = $derived(param("namespace") || currentNamespace());

  $effect(() => {
    const ns = param("namespace");
    if (ns) rememberNamespace(ns);
  });
  const chosen = $derived(param("template"));
  const listed = $derived(
    catalog?.templates.some((t) => t.name === chosen) ?? false,
  );

  // Brings the chosen row into view once it shows.
  $effect(() => {
    if (!chosen || !listed) return;
    const name = chosen;
    void tick().then(() =>
      document
        .querySelector(`tr[data-template="${CSS.escape(name)}"]`)
        ?.scrollIntoView({ block: "center" }),
    );
  });

  $effect(() =>
    watch({
      onCatalog: (c) => {
        catalog = c;
      },
    }),
  );

  const signal: Record<TemplateStatus, StatusKind> = {
    accepted: "ready",
    rejected: "error",
    pending: "pending",
  };

  /** The form of a new instance of the template, in the namespace the
   * catalog was opened for. */
  function create(name: string): string {
    const query = new URLSearchParams({ template: name, namespace });
    return `/create?${query.toString()}`;
  }

  function manifest(name: string): string {
    return `/api/templates/${encodeURIComponent(name)}/manifest`;
  }

  /** Whether an install hint is a link rather than a snippet. */
  function isLink(hint: string): boolean {
    return /^https?:\/\/\S+$/.test(hint.trim());
  }

  const orphans = $derived(catalog?.orphans ?? []);
  /** The group most templates generate kinds in, which the rows leave
   * out. */
  const usualGroup = $derived.by(() => {
    const counts: Record<string, number> = {};
    for (const t of catalog?.templates ?? []) {
      counts[t.group] = (counts[t.group] ?? 0) + 1;
    }
    return Object.entries(counts).sort((a, b) => b[1] - a[1])[0]?.[0] ?? "";
  });
  const troubles = $derived(
    (catalog?.templates ?? []).filter((t) => !usable(t)).length,
  );

  type Entry = Catalog["templates"][number];

  /** Whether a template needs attention: rejected, or its operator is
   * missing. */
  function troubled(t: Entry): boolean {
    return t.status === "rejected" || t.requirements === "missing";
  }

  /** Whether a template holds every word of the filter in its name, kind
   * or group, case ignored. */
  function matches(t: Entry, words: string[]): boolean {
    const text = `${t.name} ${t.kind} ${t.group}`.toLowerCase();
    return words.every((w) => text.includes(w));
  }

  const words = $derived(
    query
      .trim()
      .toLowerCase()
      .split(/\s+/)
      .filter((w) => w !== ""),
  );

  /**
   * The templates the filter keeps, in groups: first those that are no
   * contract's flavours, then, by contract, the templates of each contract
   * that several provide. Within a group, those that need attention come
   * first.
   */
  const groups = $derived.by(() => {
    const templates = catalog?.templates ?? [];
    const shared = (contract: string) =>
      templates.filter((t) => t.provides?.includes(contract)).length > 1;
    const contractOf = (t: Entry) => (t.provides ?? []).find(shared) ?? "";
    const kept = templates.filter((t) => matches(t, words));
    return kept
      .map(contractOf)
      .filter((c, i, all) => all.indexOf(c) === i)
      .sort((a, b) => a.localeCompare(b))
      .map((contract) => ({
        contract,
        entries: kept
          .filter((t) => contractOf(t) === contract)
          .map((t, i) => ({ t, i }))
          .sort(
            (a, b) =>
              Number(troubled(b.t)) - Number(troubled(a.t)) || a.i - b.i,
          )
          .map(({ t }) => t),
        provided: templates.filter((t) => contractOf(t) === contract).length,
      }));
  });

  /** `/` focuses the filter, unless the focus is in a field. */
  function slash(event: KeyboardEvent) {
    if (
      event.key !== "/" ||
      event.defaultPrevented ||
      event.metaKey ||
      event.ctrlKey ||
      event.altKey ||
      !filterInput
    ) {
      return;
    }
    const target = event.target;
    if (
      target instanceof HTMLElement &&
      (target.isContentEditable ||
        ["INPUT", "SELECT", "TEXTAREA"].includes(target.tagName))
    ) {
      return;
    }
    event.preventDefault();
    filterInput.focus();
  }

  /** Escape in the filter empties it. */
  function filterKeys(event: KeyboardEvent) {
    if (event.key === "Escape" && query !== "") {
      event.preventDefault();
      query = "";
    }
  }
</script>

<svelte:window onkeydown={slash} />

{#snippet row(t: Entry)}
  <tr
    data-template={t.name}
    data-requirements={t.requirements}
    class:unavailable={t.requirements === "missing"}
    aria-current={t.name === chosen ? "true" : undefined}
  >
    <td>
      <div class="name-cell">
        <span class="title">{titleOf(t)}</span>
        <span class="mono name">{t.name}</span>
        {#if t.description}
          <span class="description text-secondary">{t.description}</span>
        {/if}
      </div>
    </td>
    <td class="identity">
      <span class="kind mono">{t.kind}</span>
      <span class="group text-secondary" class:usual={t.group === usualGroup}>
        {t.group}
      </span>
    </td>
    <td class="mono version">{t.templateVersion}</td>
    <td class="count" data-instances={t.instances}>{t.instances}</td>
    <td class="operator">
      {#if t.status !== "accepted"}
        <span class="state">
          <Status status={signal[t.status]} />
          {#if t.status === "pending"}
            <span class="text-secondary">The controller is checking it</span>
          {/if}
        </span>
        {#if t.message}
          <span class="message text-secondary">{t.message}</span>
        {/if}
      {:else if t.requirements === "missing"}
        <span class="state">
          <Status status="error" />
          <span class="word">Needs its operator</span>
        </span>
        <span class="message text-secondary">
          {t.requirementsMessage}
        </span>
        {#if t.installHint}
          {#if isLink(t.installHint)}
            <a
              class="hint"
              href={t.installHint.trim()}
              target="_blank"
              rel="noopener"
            >
              How to install
            </a>
          {:else}
            <pre class="hint code-block"><code>{t.installHint}</code></pre>
          {/if}
        {/if}
      {:else if t.requirements === "met"}
        <span class="state">
          <Status status="ready" />
          <span class="text-secondary">
            {t.requiredCRDs?.length
              ? "Operator installed"
              : "Needs no operator"}
          </span>
        </span>
      {:else}
        <span class="state">
          <Status status="pending" />
          <span class="text-secondary">Checking its operator</span>
        </span>
      {/if}
    </td>
    <td class="actions">
      {#if t.status === "accepted" && t.requirements !== "missing"}
        <a
          class="button secondary"
          href={create(t.name)}
          use:link
          aria-label={`Create a ${t.kind} from ${t.name}`}
        >
          Create
        </a>
      {/if}
      <a class="quiet" href={manifest(t.name)} target="_blank" rel="noopener">
        YAML<span class="visually-hidden">
          of {t.name} (opens in a new tab)
        </span>
      </a>
    </td>
  </tr>
{/snippet}

<nav class="crumbs" aria-label="Breadcrumb">
  <a href={projectAddress(namespace)} use:link>{namespace}</a>
  <span aria-hidden="true">/</span>
  <span aria-current="page">Platform templates</span>
</nav>
<header class="page-head">
  <h1>Templates</h1>
  <p class="text-secondary">
    {#if catalog && !catalog.denied}
      <span>
        {catalog.templates.length}
        {catalog.templates.length === 1 ? "template" : "templates"} in this cluster
      </span>
      {#if troubles > 0}
        <span>· {troubles} cannot be used until fixed</span>
      {/if}
    {:else}
      Templates in this cluster
    {/if}
  </p>
</header>

{#if !catalog}
  <p class="text-secondary" aria-live="polite">Loading templates</p>
{:else if catalog.denied}
  <EmptyState title="No access to templates">
    Your account lacks the permission
    <code>{catalog.denied.permission}</code>. Ask your platform team for a role
    that grants it.
  </EmptyState>
{:else if catalog.templates.length === 0}
  <EmptyState title="No templates yet">
    Templates show here as soon as the platform team applies them.
  </EmptyState>
{:else}
  <div class="filter">
    <label class="visually-hidden" for="catalog-filter">Filter templates</label>
    <input
      id="catalog-filter"
      type="search"
      placeholder="Filter by name, kind or group"
      autocomplete="off"
      spellcheck="false"
      aria-keyshortcuts="/"
      aria-controls="catalog-templates"
      bind:value={query}
      bind:this={filterInput}
      onkeydown={filterKeys}
    />
    <kbd aria-hidden="true">/</kbd>
  </div>
  <table id="catalog-templates">
    <thead>
      <tr>
        <th scope="col">Template</th>
        <th scope="col">Kind</th>
        <th scope="col">Version</th>
        <th scope="col">Instances</th>
        <th scope="col">State</th>
        <th scope="col"><span class="visually-hidden">Actions</span></th>
      </tr>
    </thead>
    {#each groups as g (g.contract)}
      <tbody data-contract={g.contract || undefined}>
        {#if g.contract}
          <tr class="flavours">
            <th scope="rowgroup" colspan="6">
              Flavours of <code>{g.contract}</code>
              <span class="text-secondary">
                {g.provided} templates provide it
              </span>
            </th>
          </tr>
        {/if}
        {#each g.entries as t (t.name)}
          {@render row(t)}
        {/each}
      </tbody>
    {/each}
  </table>
  <p class="text-secondary" aria-live="polite">
    {#if groups.length === 0}
      No template matches “{query.trim()}”
    {/if}
  </p>
{/if}

{#if catalog && !catalog.denied && orphans.length > 0}
  <section class="orphans" aria-labelledby="orphans-title">
    <h2 id="orphans-title">Orphaned kinds</h2>
    <p class="text-secondary">
      The templates of these kinds were deleted. Their CRDs and instances stay
      as they are, and nothing reconciles them, until the template is applied
      again.
    </p>
    <table>
      <thead>
        <tr>
          <th scope="col">Kind</th>
          <th scope="col">Template</th>
          <th scope="col">Instances</th>
        </tr>
      </thead>
      <tbody>
        {#each orphans as o (o.crdName)}
          <tr data-orphan={o.crdName}>
            <td>
              <span class="kind">{o.kind}</span>
              <span class="group text-secondary">{o.group}</span>
            </td>
            <td class="mono">{o.template}</td>
            <td class="mono count">
              {o.instances}
              {o.instances === 1 ? "instance" : "instances"}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </section>
{/if}

<style>
  .crumbs {
    display: flex;
    gap: var(--space-1);
    margin-bottom: var(--space-2);
    font-size: var(--text-sm);
    color: var(--text-tertiary);
  }

  .crumbs a {
    color: var(--text-secondary);
    text-decoration: none;
  }

  .crumbs a:hover {
    color: var(--accent-text);
    text-decoration: underline;
  }

  .filter {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    max-width: 24rem;
    margin-bottom: var(--space-2);
  }

  .filter kbd {
    padding: 0 calc(var(--space-1) / 2);
    border: 1px solid var(--border-control);
    border-radius: var(--radius-input);
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  tr[aria-current="true"] {
    background: var(--bg-raised);
  }

  tr[aria-current="true"] .title {
    color: var(--accent-text);
  }

  .name-cell {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .name-cell .title {
    font-weight: 600;
  }

  .name-cell .name {
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .description {
    font-size: var(--text-sm);
  }

  .flavours th {
    padding-top: var(--space-3);
    font-weight: 500;
    text-align: left;
  }

  /* A contract id keeps its case. */
  .flavours code,
  .flavours .text-secondary {
    text-transform: none;
    letter-spacing: normal;
  }

  .flavours .text-secondary {
    margin-left: var(--space-1);
    font-size: var(--text-sm);
    font-weight: 400;
  }

  .kind {
    display: block;
    font-weight: 500;
  }

  .unavailable .name,
  .unavailable .title,
  .unavailable .identity,
  .unavailable .version {
    color: var(--text-secondary);
  }

  .unavailable .kind {
    font-weight: 400;
  }

  /* Short phrases such as "None needed" stay on one line; long template
     names may wrap rather than widen the table. */
  .word {
    white-space: nowrap;
  }

  .word {
    display: block;
    font-size: var(--text-sm);
    font-weight: 500;
  }

  .hint {
    display: block;
    margin-top: var(--space-1);
    font-size: var(--text-sm);
  }

  /* An install hint wraps rather than scrolls. */
  pre.hint {
    max-width: 60ch;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .group.usual {
    display: none;
  }

  .state {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
  }

  .count {
    font-variant-numeric: tabular-nums;
  }

  .orphans {
    margin-top: var(--space-4);
  }

  .orphans h2 {
    margin-bottom: var(--space-1);
    font-size: var(--text-lg);
  }

  .orphans p {
    margin-bottom: var(--space-2);
  }

  .group,
  .message {
    display: block;
    font-size: var(--text-sm);
    overflow-wrap: break-word;
  }

  .message {
    margin-top: var(--space-1);
  }

  .actions {
    text-align: right;
    white-space: nowrap;
  }

  .actions > * + * {
    margin-left: var(--space-2);
  }

  /* The manifest: available on every row, so it stays quiet. */
  .quiet {
    color: var(--text-secondary);
    font-size: var(--text-sm);
    text-decoration: none;
  }

  .quiet:hover,
  .quiet:focus-visible {
    color: var(--accent-text);
  }

  @media (max-width: 640px) {
    thead {
      display: none;
    }

    tr {
      display: grid;
      grid-template-columns: 1fr auto;
      padding: var(--space-1) 0;
      border-bottom: 1px solid var(--border);
    }

    td {
      padding: var(--space-1) 0;
      border-bottom: none;
    }

    .name {
      white-space: normal;
      overflow-wrap: anywhere;
    }

    .name,
    .state,
    .operator,
    .actions,
    .flavours th {
      grid-column: 1 / -1;
    }

    .actions {
      text-align: left;
    }
  }
</style>
