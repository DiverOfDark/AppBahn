<!--
  A namespace's instances, of every kind: name, kind, the template version
  that rendered it, Ready and age. Live: a new instance appears, and goes
  from Rendered to Ready, without a reload. With a kind and a name in the
  address, one instance's detail with its conditions.
-->
<script lang="ts">
  import { Button, EmptyState } from "@appbahn/design";
  import { watch, type Instances } from "../lib/api";
  import { age } from "../lib/age";
  import { link, navigate, param } from "../lib/router.svelte";
  import InstanceDetail from "./InstanceDetail.svelte";
  import InstanceState from "./InstanceState.svelte";

  const namespace = $derived(param("namespace") || "default");
  const kind = $derived(param("kind"));
  const name = $derived(param("name"));

  let data: Instances | undefined = $state();
  let picked = $derived(namespace);
  let now = $state(Date.now());

  $effect(() => {
    // Follows the namespace in the address; a new one starts afresh.
    const ns = namespace;
    data = undefined;
    return watch({
      namespace: ns,
      onInstances: (i) => {
        if (i.namespace === ns) data = i;
      },
    });
  });

  $effect(() => {
    const timer = setInterval(() => {
      now = Date.now();
    }, 10_000);
    return () => clearInterval(timer);
  });

  const selected = $derived(
    data?.instances.find((i) => i.crd === kind && i.name === name),
  );

  function list(ns: string): string {
    return `/instances?namespace=${encodeURIComponent(ns)}`;
  }

  function detail(crd: string, instance: string): string {
    return `${list(namespace)}&kind=${encodeURIComponent(crd)}&name=${encodeURIComponent(instance)}`;
  }

  function open(event: SubmitEvent) {
    event.preventDefault();
    const ns = picked.trim();
    if (ns !== "") navigate(list(ns));
  }
</script>

{#if kind && name}
  <a class="back" href={list(namespace)} use:link>
    All instances in {namespace}
  </a>
  {#if !data}
    <p class="text-secondary" aria-live="polite">Loading instance</p>
  {:else if selected}
    <!-- A view of its own per instance: nothing revealed in one shows in
         another. -->
    {#key `${namespace}/${selected.crd}/${selected.name}`}
      <InstanceDetail instance={selected} {namespace} {now} />
    {/key}
  {:else}
    <EmptyState title="No such instance">
      There is no {kind} named <code>{name}</code> in {namespace} that your account
      may read.
    </EmptyState>
  {/if}
{:else}
  <header class="head">
    <div>
      <h1>Instances</h1>
      <p class="text-secondary">
        {#if data}
          {data.instances.length}
          {data.instances.length === 1 ? "instance" : "instances"} in {namespace}
        {:else}
          Instances in {namespace}
        {/if}
      </p>
    </div>
    <form class="picker" onsubmit={open}>
      <label class="label" for="namespace">Namespace</label>
      <div class="pick">
        <input
          id="namespace"
          name="namespace"
          list="namespaces"
          autocomplete="off"
          spellcheck="false"
          bind:value={picked}
        />
        <datalist id="namespaces">
          {#each data?.namespaces ?? [] as ns (ns)}
            <option value={ns}></option>
          {/each}
        </datalist>
        <Button type="submit">Open</Button>
      </div>
    </form>
  </header>

  {#if !data}
    <p class="text-secondary" aria-live="polite">Loading instances</p>
  {:else if data.instances.length === 0}
    <EmptyState title="No instances here">
      {#if data.denied?.length}
        Your account lacks <code>{data.denied[0]}</code>{data.denied.length > 1
          ? ` and ${data.denied.length - 1} more`
          : ""}.
      {:else}
        Instances of the catalog's templates in {namespace} show here as soon as they
        are created.
      {/if}
    </EmptyState>
  {:else}
    <table>
      <thead>
        <tr>
          <th scope="col">Name</th>
          <th scope="col">Kind</th>
          <th scope="col">Version</th>
          <th scope="col">Ready</th>
          <th scope="col">Age</th>
        </tr>
      </thead>
      <tbody>
        {#each data.instances as i (`${i.crd}/${i.name}`)}
          <tr data-instance={i.name} data-kind={i.kind} data-state={i.state}>
            <td class="mono name">
              <a href={detail(i.crd, i.name)} use:link>{i.name}</a>
            </td>
            <td class="kind">{i.kind}</td>
            <td class="mono version">{i.templateVersion || "–"}</td>
            <td class="state"><InstanceState state={i.state} /></td>
            <td class="age text-secondary">{age(i.created, now)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
{/if}

<style>
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--space-2);
    margin-bottom: var(--space-3);
  }

  .head > div {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }

  .picker {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    min-width: 0;
  }

  .pick {
    display: flex;
    gap: var(--space-1);
  }

  input {
    width: 16em;
    min-width: 0;
    padding: 6px var(--space-1);
    border: 1px solid var(--border-control);
    border-radius: var(--radius-input);
    background: var(--bg-base);
    color: var(--text-primary);
    font: var(--text-sm) / 1.4 var(--font-mono);
  }

  .back {
    display: inline-block;
    margin-bottom: var(--space-2);
    font-size: var(--text-sm);
  }

  td {
    overflow-wrap: anywhere;
  }

  tbody tr:hover {
    background: var(--bg-surface);
  }

  .kind {
    font-weight: 500;
  }

  @media (max-width: 640px) {
    .head {
      align-items: stretch;
    }

    .picker,
    .pick,
    input {
      width: 100%;
    }

    thead {
      display: none;
    }

    tr {
      display: grid;
      grid-template-columns: 1fr auto;
      gap: 0 var(--space-2);
      padding: var(--space-1) 0;
      border-bottom: 1px solid var(--border);
    }

    td {
      padding: var(--space-1) 0;
      border-bottom: none;
    }

    .name {
      grid-column: 1 / -1;
    }
  }
</style>
