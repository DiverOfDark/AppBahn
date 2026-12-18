<!--
  The catalog: the cluster's templates, with the kind each generates, its
  version, whether the controller accepted it and whether the operators it
  needs are installed. A template whose operator is missing is greyed out
  with the missing CRD and its install hint. Templates that provide the same
  contract, its flavours, are grouped under the contract. Below, the kinds
  whose template was deleted, with their instance counts. Live: changes
  arrive over the websocket without a reload.
-->
<script lang="ts">
  import { EmptyState, Status, type StatusKind } from "@appbahn/design";
  import { watch, type Catalog, type TemplateStatus } from "../lib/api";

  let catalog: Catalog | undefined = $state();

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

  function manifest(name: string): string {
    return `/api/templates/${encodeURIComponent(name)}/manifest`;
  }

  /** Whether an install hint is a link rather than a snippet. */
  function isLink(hint: string): boolean {
    return /^https?:\/\/\S+$/.test(hint.trim());
  }

  const orphans = $derived(catalog?.orphans ?? []);

  type Entry = Catalog["templates"][number];

  /**
   * The templates in groups: first those that are no contract's flavours,
   * then, by contract, the templates of each contract that several provide.
   */
  const groups = $derived.by(() => {
    const templates = catalog?.templates ?? [];
    const shared = (contract: string) =>
      templates.filter((t) => t.provides?.includes(contract)).length > 1;
    const contractOf = (t: Entry) => (t.provides ?? []).find(shared) ?? "";
    return templates
      .map(contractOf)
      .filter((c, i, all) => all.indexOf(c) === i)
      .sort((a, b) => a.localeCompare(b))
      .map((contract) => ({
        contract,
        entries: templates.filter((t) => contractOf(t) === contract),
      }));
  });
</script>

{#snippet row(t: Entry)}
  <tr
    data-template={t.name}
    data-requirements={t.requirements}
    class:unavailable={t.requirements === "missing"}
  >
    <td class="mono name">{t.name}</td>
    <td class="identity">
      <span class="kind">{t.kind}</span>
      <span class="group text-secondary">{t.group}</span>
    </td>
    <td class="mono version">{t.templateVersion}</td>
    <td class="state">
      <Status status={signal[t.status]} />
      {#if t.message}
        <span class="message text-secondary">{t.message}</span>
      {/if}
    </td>
    <td class="operator">
      {#if t.requirements === "missing"}
        <span class="word">Missing</span>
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
            <pre class="hint"><code>{t.installHint}</code></pre>
          {/if}
        {/if}
      {:else if t.requirements === "met"}
        <span class="word">
          {t.requiredCRDs?.length ? "Installed" : "None needed"}
        </span>
      {:else}
        <span class="word text-secondary">Checking</span>
      {/if}
    </td>
    <td class="actions">
      <a href={manifest(t.name)} target="_blank" rel="noopener">YAML</a>
    </td>
  </tr>
{/snippet}

<header class="head">
  <h1>Catalog</h1>
  <p class="text-secondary">
    {#if catalog && !catalog.denied}
      {catalog.templates.length}
      {catalog.templates.length === 1 ? "template" : "templates"} in this cluster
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
  <table>
    <thead>
      <tr>
        <th scope="col">Template</th>
        <th scope="col">Kind</th>
        <th scope="col">Version</th>
        <th scope="col">Accepted</th>
        <th scope="col">Operator</th>
        <th scope="col"><span class="hidden">Manifest</span></th>
      </tr>
    </thead>
    {#each groups as g (g.contract)}
      <tbody data-contract={g.contract || undefined}>
        {#if g.contract}
          <tr class="flavours">
            <th scope="rowgroup" colspan="6">
              Flavours of <code>{g.contract}</code>
              <span class="text-secondary">
                {g.entries.length} templates provide it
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
  .head {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin-bottom: var(--space-3);
  }

  tbody tr[data-template]:hover {
    background: var(--bg-surface);
  }

  .flavours th {
    padding-top: var(--space-3);
    font-weight: 500;
    text-align: left;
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
  .unavailable .identity,
  .unavailable .version {
    color: var(--text-secondary);
  }

  .unavailable .kind {
    font-weight: 400;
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

  pre.hint {
    max-width: 40ch;
    padding: var(--space-1) var(--space-2);
    overflow-x: auto;
    border: 1px solid var(--border);
    background: var(--bg-surface);
    white-space: pre;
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
  }

  .hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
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
