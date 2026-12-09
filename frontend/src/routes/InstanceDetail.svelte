<!--
  One instance: its kind, template and version, its conditions with their
  reasons and messages, its outputs, and the objects it rendered. A secret
  output stays masked until a click reads it from the API server as the
  person; one who may not read its Secret sees the permission it takes.
-->
<script lang="ts">
  import { Button } from "@appbahn/design";
  import { revealSecret, type Instance } from "../lib/api";
  import { age } from "../lib/age";
  import InstanceState from "./InstanceState.svelte";

  let {
    instance,
    namespace,
    now,
  }: { instance: Instance; namespace: string; now: number } = $props();

  /** The secret values revealed, by output name. */
  let revealed: Record<string, string> = $state({});
  /** Why a reveal failed, by output name. */
  let failed: Record<string, string> = $state({});

  async function toggle(name: string): Promise<void> {
    if (name in revealed) {
      delete revealed[name];
      return;
    }
    const secret = instance.bindingSecret;
    if (!secret) return;
    try {
      revealed[name] = await revealSecret(namespace, secret, name);
      delete failed[name];
    } catch (e) {
      failed[name] = e instanceof Error ? e.message : String(e);
    }
  }
</script>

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
    <p class="text-secondary missing" data-missing-permission>
      Revealing a secret value takes <span class="mono">
        {instance.reveal.permission}
      </span>, which you do not have.
    </p>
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
