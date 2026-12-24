<!--
  The workloads of an instance, one card each: its kind, name and health,
  the object that owns it when the instance did not render it, and what it
  says about itself, such as its image, its replicas or its URLs with their
  certificates, and what a fact's state says about itself, under it. The backend decides what each kind shows; this view knows
  no kind.
-->
<script lang="ts">
  import { Status } from "@appbahn/design";
  import type { Workload } from "../lib/api";
  import { signal, words } from "../lib/health";

  let { workloads }: { workloads: Workload[] } = $props();
</script>

<ul class="workloads">
  {#each workloads as w (`${w.kind}/${w.name}/${w.via?.kind ?? ""}/${w.via?.name ?? ""}`)}
    <li
      data-workload={`${w.kind}/${w.name}`}
      data-kind={w.kind}
      data-name={w.name}
      data-health={w.health ?? ""}
      data-via={w.via ? `${w.via.kind}/${w.via.name}` : undefined}
    >
      <div class="title">
        <span class="kind">{w.kind}</span>
        <span class="mono name">{w.name}</span>
        {#if w.health}
          <span class="health">
            <Status status={signal[w.health]} />
            {#if words[w.health]}
              <span class="text-secondary note">{words[w.health]}</span>
            {/if}
          </span>
        {/if}
      </div>
      {#if w.via}
        <p class="text-secondary via">
          via {w.via.kind} <span class="mono">{w.via.name}</span>
        </p>
      {/if}
      {#if w.facts.length > 0}
        <dl>
          {#each w.facts as f, i (i)}
            <div data-fact={f.label} data-state={f.state?.health ?? ""}>
              <dt class="label">
                {f.label}{#if f.detail}
                  <span class="detail mono">{f.detail}</span>{/if}
              </dt>
              <dd>
                <span class="mono value">
                  {#if f.href}
                    <a href={f.href} target="_blank" rel="noreferrer">
                      {f.value}
                    </a>
                  {:else}
                    {f.value}
                  {/if}
                </span>
                {#if f.state}
                  <span class="state">
                    <Status status={signal[f.state.health]} />
                    <span class="text-secondary note">{f.state.text}</span>
                  </span>
                {/if}
              </dd>
              {#if f.state?.message}
                <dd class="text-secondary note state-message">
                  {f.state.message}
                </dd>
              {/if}
            </div>
          {/each}
        </dl>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .workloads {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 20em), 1fr));
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    min-width: 0;
    padding: var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
  }

  .title {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1) var(--space-2);
  }

  .kind {
    font-weight: 500;
  }

  .name {
    overflow-wrap: anywhere;
  }

  .via {
    margin: calc(-1 * var(--space-1)) 0 0;
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .health,
  .state {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
  }

  .health {
    margin-left: auto;
  }

  dl {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin: 0;
  }

  dl > div {
    display: flex;
    flex-direction: column;
  }

  dd {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1) var(--space-2);
    margin: 0;
  }

  .value {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .detail {
    margin-left: var(--space-1);
    text-transform: none;
    letter-spacing: normal;
  }

  .note {
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }
</style>
