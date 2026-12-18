<!--
  One instance: its kind, template and version; the resources it uses,
  each with its readiness and, when the person may read it, a link to its
  own view; the grants that share it and the claims on it; the workloads it
  rendered; its conditions with their reasons and messages, its outputs,
  its volumes, those it rendered and those the objects it rendered own,
  and the objects it rendered. Each of the sections before the conditions,
  and the volumes, shows only when it has rows or a permission to name. A
  secret output stays masked until a click reads it from the API server as
  the person; one who may not read its Secret, the claims, a kind of
  workload or the volumes sees the permission it takes.
-->
<script lang="ts">
  import { Button, Status } from "@appbahn/design";
  import { revealSecret, type Dependency, type Instance } from "../lib/api";
  import { age } from "../lib/age";
  import { signal, words } from "../lib/health";
  import { link } from "../lib/router.svelte";
  import InstanceState from "./InstanceState.svelte";
  import InstanceWorkloads from "./InstanceWorkloads.svelte";

  let {
    instance,
    namespace,
    now,
  }: { instance: Instance; namespace: string; now: number } = $props();

  /** The secret values revealed, by output name. */
  let revealed: Record<string, string> = $state({});
  /** Why a reveal failed, by output name. */
  let failed: Record<string, string> = $state({});

  const shared = $derived(
    instance.grants.length > 0 ||
      instance.claims.length > 0 ||
      !!instance.grantsDenied ||
      !!instance.claimsDenied,
  );

  /** The instance this view shows: a reveal answered for another is
   * dropped. */
  const shown = $derived(`${namespace}/${instance.crd}/${instance.name}`);

  /** A slot as the instance names it: the slot, or the entry of a list. */
  function slotName(d: Dependency): string {
    return d.entry ? `${d.slot}.${d.entry}` : d.slot;
  }

  /** The view of a resource the instance uses. */
  function view(d: Dependency): string | undefined {
    if (!d.readable || !d.crd) return undefined;
    const query = new URLSearchParams({
      namespace: d.namespace ?? namespace,
      kind: d.crd,
      name: d.name,
    });
    return `/instances?${query.toString()}`;
  }

  async function toggle(name: string): Promise<void> {
    if (name in revealed) {
      delete revealed[name];
      return;
    }
    const secret = instance.bindingSecret;
    if (!secret) return;
    const asked = shown;
    try {
      const value = await revealSecret(namespace, secret, name);
      if (asked !== shown) return;
      revealed[name] = value;
      delete failed[name];
    } catch (e) {
      if (asked !== shown) return;
      failed[name] = e instanceof Error ? e.message : String(e);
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

<header class="head" data-instance={instance.name} data-state={instance.state}>
  <h1>{instance.name}</h1>
  <p class="text-secondary">{instance.kind} in {namespace}</p>
  <InstanceState state={instance.state} />
</header>

<dl class="facts">
  <div>
    <dt class="label">Template</dt>
    <dd class="mono">{instance.template || "–"}</dd>
  </div>
  <div>
    <dt class="label">Version</dt>
    <dd class="mono">{instance.templateVersion || "–"}</dd>
  </div>
  <div>
    <dt class="label">Age</dt>
    <dd>{age(instance.created, now)}</dd>
  </div>
  <div>
    <dt class="label">Generation</dt>
    <dd class="mono">
      {instance.observedGeneration ?? "–"} of {instance.generation ?? "–"}
    </dd>
  </div>
</dl>

{#if instance.dependencies.length > 0}
  <section class="section" data-section="uses">
    <h2>Uses</h2>
    <table class="uses">
      <thead>
        <tr>
          <th scope="col">Slot</th>
          <th scope="col">Kind</th>
          <th scope="col">Name</th>
          <th scope="col">Namespace</th>
          <th scope="col">Ready</th>
        </tr>
      </thead>
      <tbody>
        {#each instance.dependencies as d (`${d.slot}/${d.entry ?? ""}`)}
          {@const href = view(d)}
          <tr
            data-dependency={slotName(d)}
            data-kind={d.kind}
            data-name={d.name}
            data-ready={d.ready}
          >
            <td class="mono key" data-label="Slot">{slotName(d)}</td>
            <td class="kind" data-label="Kind">{d.kind}</td>
            <td class="mono" data-label="Name">
              {#if href}
                <a {href} use:link>{d.name}</a>
              {:else}
                {d.name}
              {/if}
            </td>
            <td class="mono" data-label="Namespace">{d.namespace ?? "–"}</td>
            <td data-label="Ready">
              <span class="cell-status">
                <Status status={d.ready ? "ready" : "pending"} />
                {#if !d.ready && !instance.templateVersion}
                  <span class="text-secondary note" data-waits>
                    The first render waits for it
                  </span>
                {/if}
              </span>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </section>
{/if}

{#if shared}
  <section class="section" data-section="shared">
    <h2>Shared with</h2>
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
            <tr data-grant={g.name} data-namespaces={g.namespaces.join(" ")}>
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
      {@render missing("grants", "Seeing its grants", instance.grantsDenied)}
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
      {@render missing("claims", "Seeing its claims", instance.claimsDenied)}
    {/if}
  </section>
{/if}

{#if instance.workloads.length > 0 || instance.workloadsDenied?.length}
  <section class="section" data-section="workloads">
    <h2>Workloads</h2>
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

<h2>Conditions</h2>
{#if instance.conditions.length === 0}
  <p class="text-secondary">The controller has not reported on it yet.</p>
{:else}
  <ul class="conditions">
    {#each instance.conditions as c (c.type)}
      <li data-condition={c.type} data-status={c.status}>
        <div class="title">
          <span class="type">{c.type}</span>
          <span class="value mono">{c.status}</span>
          <span class="reason mono">{c.reason}</span>
        </div>
        {#if c.message}
          <p class="message text-secondary">{c.message}</p>
        {/if}
        <p class="since text-secondary">
          {c.status} for {age(c.lastTransitionTime, now)}
        </p>
      </li>
    {/each}
  </ul>
{/if}

<h2>Outputs</h2>
{#if instance.outputs.length === 0}
  <p class="text-secondary">It has written no outputs.</p>
{:else}
  {#if instance.bindingSecret}
    <p class="text-secondary binding">
      In the Secret <span class="mono">{instance.bindingSecret}</span>
    </p>
  {/if}
  {#if instance.reveal && !instance.reveal.allowed}
    {@render missing(
      "",
      "Revealing a secret value",
      instance.reveal.permission,
    )}
  {/if}
  <table class="outputs">
    <thead>
      <tr>
        <th scope="col">Key</th>
        <th scope="col">Value</th>
      </tr>
    </thead>
    <tbody>
      {#each instance.outputs as o (o.name)}
        <tr data-output={o.name} data-secret={o.secret}>
          <td class="mono key" data-label="Key">{o.name}</td>
          <td data-label="Value">
            <div class="value-cell">
              {#if !o.secret}
                <span class="mono">{o.value ?? ""}</span>
              {:else if o.name in revealed}
                <span class="mono" data-revealed>{revealed[o.name]}</span>
              {:else}
                <span class="mono masked" aria-label="masked">••••••••</span>
              {/if}
              {#if o.secret}
                <Button
                  variant="ghost"
                  disabled={!instance.reveal?.allowed}
                  title={instance.reveal?.allowed
                    ? undefined
                    : `Takes ${instance.reveal?.permission ?? "reading the Secret"}`}
                  onclick={() => toggle(o.name)}
                >
                  {o.name in revealed ? "Hide" : "Reveal"}
                </Button>
              {/if}
            </div>
            {#if failed[o.name]}
              <p class="error" role="alert">{failed[o.name]}</p>
            {/if}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
{/if}

{#if instance.volumes.length > 0 || instance.volumesDenied}
  <section class="section" data-section="volumes">
    <h2>Volumes</h2>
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
                      via {v.via.kind} <span class="mono">{v.via.name}</span>
                    </span>
                  {/if}
                </div>
              </td>
              <td class="mono" data-label="Requested">{v.requested ?? "–"}</td>
              <td class="mono" data-label="Capacity">{v.capacity ?? "–"}</td>
              <td class="mono" data-label="Class">{v.storageClass ?? "–"}</td>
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

<h2>Objects</h2>
{#if instance.objects.length === 0}
  <p class="text-secondary">It has rendered no objects yet.</p>
{:else}
  <table class="objects">
    <thead>
      <tr>
        <th scope="col">Kind</th>
        <th scope="col">Name</th>
        <th scope="col">Manifest</th>
        <th scope="col">Key</th>
      </tr>
    </thead>
    <tbody>
      {#each instance.objects as o (`${o.apiVersion}/${o.kind}/${o.name}`)}
        <tr
          data-object={o.name}
          data-kind={o.kind}
          data-manifest={o.manifest}
          data-key={o.key ?? ""}
        >
          <td class="kind" data-label="Kind">{o.kind}</td>
          <td class="mono" data-label="Name">{o.name}</td>
          <td class="mono" data-label="Manifest">{o.manifest}</td>
          <td class="mono" data-label="Key">{o.key ?? "–"}</td>
        </tr>
      {/each}
    </tbody>
  </table>
{/if}

<style>
  .head {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin-bottom: var(--space-3);
  }

  h1 {
    font-family: var(--font-mono);
    overflow-wrap: anywhere;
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

  h2 {
    margin-bottom: var(--space-2);
  }

  .conditions {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin: 0 0 var(--space-4);
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    padding: var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
  }

  .title {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .type {
    font-weight: 500;
  }

  .value {
    padding: 0 var(--space-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-input);
  }

  .message {
    overflow-wrap: anywhere;
  }

  .since {
    font-size: var(--text-sm);
  }

  .outputs {
    margin-bottom: var(--space-4);
  }

  .claim {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .section {
    margin-bottom: var(--space-4);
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

  .binding,
  .missing {
    margin: 0 0 var(--space-2);
    overflow-wrap: anywhere;
  }

  .value-cell {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .masked {
    color: var(--text-tertiary);
    letter-spacing: 0.1em;
  }

  .error {
    margin: var(--space-1) 0 0;
    font-size: var(--text-sm);
    color: var(--status-error);
  }

  td {
    overflow-wrap: anywhere;
  }

  .kind,
  .key {
    font-weight: 500;
  }

  @media (max-width: 640px) {
    thead {
      display: none;
    }

    tr {
      display: flex;
      flex-direction: column;
      gap: var(--space-1);
      padding: var(--space-2) 0;
      border-bottom: 1px solid var(--border);
    }

    td {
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
