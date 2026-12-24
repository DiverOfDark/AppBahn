<!--
  A project's page: one namespace, what runs in it and what that uses.
  Apps come first, each a card with its state, its address, its template's
  columns and short outputs, and the resources it uses; then the resources
  no app here uses, one row each. Beside them, the latest changes of state,
  from the instances' conditions. Live: the page follows the namespace over
  the websocket, so a new instance shows, and goes from Rendered to Ready,
  without a reload. "New" opens the list of what can be created here.
-->
<script lang="ts">
  import { Button, EmptyState, Status } from "@appbahn/design";
  import Plus from "@lucide/svelte/icons/plus";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import TemplateIcon from "../components/TemplateIcon.svelte";
  import { ago } from "../lib/age";
  import { changes } from "../lib/activity";
  import type { Dependency, Instance, Instances, Output } from "../lib/api";
  import { stateSignal } from "../lib/health";
  import { picker } from "../lib/picker.svelte";
  import { link } from "../lib/router.svelte";
  import { isApp, template, titleOf } from "../lib/templates.svelte";
  import InstanceState from "./InstanceState.svelte";

  let {
    namespace,
    data,
    now,
  }: {
    namespace: string;
    /** Its instances; undefined until they come. */
    data: Instances | undefined;
    now: number;
  } = $props();

  const all = $derived(data?.instances ?? []);
  const apps = $derived(all.filter(isApp));

  /** The instances an app here uses, by kind and name. */
  const used = $derived(
    new Set(
      apps.flatMap((a) =>
        a.dependencies
          .filter((d) => !d.namespace || d.namespace === namespace)
          .map((d) => `${d.crd ?? d.kind}/${d.name}`),
      ),
    ),
  );
  const others = $derived(
    all.filter((i) => !isApp(i) && !used.has(`${i.crd}/${i.name}`)),
  );
  const waiting = $derived(all.filter((i) => i.state !== "ready").length);

  /** The view of an instance here. */
  function view(crd: string, name: string, ns = namespace): string {
    return `/instances?${new URLSearchParams({ namespace: ns, kind: crd, name }).toString()}`;
  }

  /** The view of a resource an app uses, when the person may read it. */
  function dependencyView(d: Dependency): string | undefined {
    if (!d.readable || !d.crd) return undefined;
    return view(d.crd, d.name, d.namespace ?? namespace);
  }

  /** The instance a dependency is, when it is here. */
  function found(d: Dependency): Instance | undefined {
    if (d.namespace && d.namespace !== namespace) return undefined;
    return all.find((i) => i.crd === d.crd && i.name === d.name);
  }

  /** The address an instance serves at: its first output shown as a
   * link. */
  function address(i: Instance): string | undefined {
    const o = i.outputs.find(
      (o) =>
        o.link && !o.masked && !o.secret && /^https?:\/\//.test(o.value ?? ""),
    );
    return o?.value ?? undefined;
  }

  /** A short output, as a card shows it: a commit's hash cut to seven, an
   * address without its scheme, a Git URL without `.git`. */
  function short(o: Output): string {
    const value = o.value ?? "";
    if (/^[0-9a-f]{40}$/.test(value)) return value.slice(0, 7);
    return value.replace(/^https?:\/\//, "").replace(/\.git$/, "");
  }

  /** The outputs short enough for a card: plain, set, not the address. */
  function facts(i: Instance): Output[] {
    return i.outputs
      .filter(
        (o) =>
          !o.link &&
          !o.masked &&
          !o.secret &&
          !!o.value &&
          o.value.length <= 64,
      )
      .slice(0, 3);
  }

  /** An address without its scheme, as a card shows it. */
  function host(url: string): string {
    return url.replace(/^https?:\/\//, "").replace(/\/$/, "");
  }

  /** The latest changes of state, newest first, without the templates'
   * notes, which an instance's Activity tab shows. */
  const activity = $derived(
    changes(all, 40)
      .filter((c) => !c.note)
      .slice(0, 8),
  );
</script>

<header class="head">
  <div>
    <h1 class="project">{namespace}</h1>
    <p class="text-secondary summary">
      {#if data}
        {apps.length}
        {apps.length === 1 ? "app" : "apps"} ·
        {all.length - apps.length}
        {all.length - apps.length === 1
          ? "resource"
          : "resources"}{#if waiting > 0}{` · ${waiting} not ready`}{/if}
      {:else}
        Loading
      {/if}
    </p>
  </div>
  <Button
    variant="primary"
    onclick={() => picker.show(namespace)}
    aria-keyshortcuts="N"
    data-new
  >
    <Plus size={16} strokeWidth={1.5} aria-hidden="true" />
    New
  </Button>
</header>

{#if !data}
  <p class="text-secondary" aria-live="polite">Loading instances</p>
{:else if all.length === 0}
  <EmptyState title="Nothing here yet">
    {#if data.denied?.length}
      Your account lacks <code class="permission">{data.denied[0]}</code>{data
        .denied.length > 1
        ? ` and ${data.denied.length - 1} more`
        : ""}.
    {:else}
      Apps, databases and the rest of {namespace} show here as soon as they are created.
      <span class="cta">
        <Button variant="primary" onclick={() => picker.show(namespace)}>
          Create the first one
        </Button>
      </span>
    {/if}
  </EmptyState>
{:else}
  <div class="home">
    <div class="main">
      {#if apps.length > 0}
        <section aria-labelledby="apps-title">
          <h2 class="section-title" id="apps-title">
            Apps <span class="count">{apps.length}</span>
          </h2>
          <div class="apps">
            {#each apps as a (`${a.crd}/${a.name}`)}
              {@const t = template(a.template)}
              {@const url = address(a)}
              <article
                class="app"
                data-instance={a.name}
                data-kind={a.kind}
                data-state={a.state}
              >
                <div class="app-main">
                  <TemplateIcon icon={t?.icon ?? "app"} size={40} />
                  <div class="app-body">
                    <h3 class="app-name">
                      <a href={view(a.crd, a.name)} use:link>{a.name}</a>
                      <InstanceState state={a.state} />
                    </h3>
                    {#if url}
                      <a
                        class="url"
                        href={url}
                        target="_blank"
                        rel="noopener noreferrer"
                      >
                        {host(url)}
                        <ExternalLink
                          size={14}
                          strokeWidth={1.5}
                          aria-hidden="true"
                        />
                      </a>
                    {/if}
                    <ul class="facts">
                      <li>{titleOf(t, a.kind)}</li>

                      {#each a.columns as c, n (n)}
                        <li data-cell={c.name} title={c.name}>
                          {c.value ?? "–"}
                        </li>
                      {/each}
                      {#each facts(a) as o (o.name)}
                        <li class="mono" title={o.label || o.name}>
                          {short(o)}
                        </li>
                      {/each}
                      <li>created {ago(a.created, now)}</li>
                      {#if a.templateVersion}
                        <li class="version" title="Template version">
                          v{a.templateVersion}
                        </li>
                      {/if}
                    </ul>
                  </div>
                </div>
                {#if a.dependencies.length > 0}
                  <div class="uses">
                    <h4 class="uses-title">Uses</h4>
                    <ul class="deps">
                      {#each a.dependencies as d (`${d.slot}/${d.entry ?? ""}`)}
                        {@const target = dependencyView(d)}
                        {@const i = found(d)}
                        {@const dt = i ? template(i.template) : undefined}
                        <li class="dep" data-uses={d.name}>
                          <TemplateIcon icon={dt?.icon} size={32} />
                          <span class="dep-body">
                            {#if target}
                              <a
                                class="dep-name"
                                href={target}
                                use:link
                                title={d.name}
                              >
                                {d.name}
                              </a>
                            {:else}
                              <span class="dep-name">{d.name}</span>
                            {/if}
                            <span class="dep-kind">
                              {titleOf(dt, d.kind)}{d.namespace &&
                              d.namespace !== namespace
                                ? ` · from ${d.namespace}`
                                : ""}
                            </span>
                          </span>
                          <Status
                            status={i
                              ? stateSignal[i.state]
                              : d.ready
                                ? "ready"
                                : "pending"}
                          />
                        </li>
                      {/each}
                    </ul>
                  </div>
                {/if}
              </article>
            {/each}
          </div>
        </section>
      {/if}

      {#if others.length > 0}
        <section aria-labelledby="others-title">
          <h2 class="section-title" id="others-title">
            {apps.length > 0 ? "Not used by an app" : "Resources"}
            <span class="count">{others.length}</span>
          </h2>
          <ul class="rows">
            {#each others as r (`${r.crd}/${r.name}`)}
              {@const t = template(r.template)}
              <li
                class="row"
                data-instance={r.name}
                data-kind={r.kind}
                data-state={r.state}
              >
                <TemplateIcon icon={t?.icon} size={32} />
                <span class="row-body">
                  <a class="row-name" href={view(r.crd, r.name)} use:link>
                    {r.name}
                  </a>
                  <span class="row-facts">
                    <span>{titleOf(t, r.kind)}</span>
                    {#each r.columns as c, n (n)}
                      <span data-cell={c.name} title={c.name}>
                        {c.value ?? "–"}
                      </span>
                    {/each}
                    {#if r.templateVersion}
                      <span class="version" title="Template version">
                        v{r.templateVersion}
                      </span>
                    {/if}
                  </span>
                </span>
                <span class="row-state"><InstanceState state={r.state} /></span>
                <span class="row-age text-secondary">
                  {ago(r.created, now)}
                </span>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
    </div>

    <aside class="activity" aria-labelledby="activity-title">
      <h2 class="section-title" id="activity-title">Activity</h2>
      {#if activity.length === 0}
        <p class="text-secondary">Nothing has changed yet.</p>
      {:else}
        <ol class="events">
          {#each activity as e (`${e.instance.crd}/${e.instance.name}/${e.condition.type}`)}
            <li class="event {e.signal}">
              <span class="dot" aria-hidden="true"></span>
              <p>
                <a href={view(e.instance.crd, e.instance.name)} use:link>
                  {e.instance.name}
                </a>
                {e.said}{#if e.signal !== "ready" && e.condition.message}:
                  <span class="text-secondary">{e.condition.message}</span>{/if}
              </p>
              <span class="when text-secondary">
                {titleOf(template(e.instance.template), e.instance.kind)} ·
                {ago(e.condition.lastTransitionTime, now)}
              </span>
            </li>
          {/each}
        </ol>
      {/if}
    </aside>
  </div>
{/if}

<style>
  /* A permission is one long word: it wraps rather than widen the page. */
  .permission {
    overflow-wrap: anywhere;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--space-2);
    margin-bottom: var(--space-4);
  }

  .project {
    font-size: var(--text-2xl);
    overflow-wrap: anywhere;
  }

  .summary {
    margin-top: var(--space-1);
  }

  .cta {
    display: block;
    margin-top: var(--space-2);
  }

  .home {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 18rem;
    gap: var(--space-4);
    align-items: start;
  }

  .main {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    min-width: 0;
  }

  .section-title {
    display: flex;
    gap: var(--space-1);
    align-items: baseline;
    margin-bottom: var(--space-2);
    font-family: var(--font-body);
    font-size: var(--text-sm);
    font-weight: 600;
    letter-spacing: normal;
    color: var(--text-secondary);
  }

  .count {
    font-weight: 400;
    color: var(--text-tertiary);
  }

  .apps {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .app {
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
  }

  .app-main {
    display: flex;
    gap: var(--space-2);
    padding: var(--space-3);
  }

  .app-body {
    min-width: 0;
  }

  .app-name {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1) var(--space-2);
    font-family: var(--font-body);
    font-size: var(--text-lg);
    font-weight: 600;
    letter-spacing: normal;
  }

  .app-name a,
  .row-name,
  .dep-name {
    color: var(--text-primary);
    text-decoration: none;
    overflow-wrap: anywhere;
  }

  .app-name a:hover,
  .row-name:hover,
  a.dep-name:hover {
    color: var(--accent-text);
    text-decoration: underline;
  }

  .url {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    margin-top: var(--space-1);
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .facts li + li::before,
  .row-facts > span + span::before {
    content: "·";
    margin-right: var(--space-1);
    color: var(--text-tertiary);
  }

  .version {
    color: var(--text-tertiary);
  }

  .facts,
  .row-facts {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--space-1);
    margin: var(--space-1) 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--text-sm);
    color: var(--text-secondary);
  }

  .uses {
    padding: var(--space-2) var(--space-3) var(--space-3);
    border-top: 1px solid var(--border);
  }

  .uses-title {
    margin-bottom: var(--space-1);
    font-family: var(--font-body);
    font-size: var(--text-xs);
    font-weight: 400;
    color: var(--text-tertiary);
  }

  .deps {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(17rem, 1fr));
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .dep {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--bg-base);
  }

  .dep-body,
  .row-body {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .dep-name,
  .row-name {
    font-weight: 600;
  }

  .dep-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    overflow-wrap: normal;
  }

  .dep :global(.status) {
    flex: none;
  }

  .dep-kind {
    font-size: var(--text-xs);
    color: var(--text-tertiary);
  }

  .rows {
    margin: 0;
    padding: 0;
    list-style: none;
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
  }

  .row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-2);
    border-top: 1px solid var(--border);
  }

  .row:first-child {
    border-top: none;
  }

  .row-state {
    flex: none;
  }

  .row-age {
    flex: none;
    width: 3rem;
    text-align: right;
  }

  .activity {
    padding-left: var(--space-4);
    border-left: 1px solid var(--border);
  }

  .events {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .event {
    display: grid;
    grid-template-columns: var(--space-2) minmax(0, 1fr);
    gap: 0 var(--space-1);
    padding: var(--space-1) 0;
    font-size: var(--text-sm);
  }

  .event p {
    overflow-wrap: anywhere;
  }

  .event a {
    font-weight: 600;
    color: var(--text-primary);
    text-decoration: none;
  }

  .dot {
    width: var(--space-1);
    height: var(--space-1);
    margin-top: 6px;
    border-radius: var(--radius-card);
    background: var(--status-stopped);
  }

  .ready .dot {
    background: var(--status-ready);
  }

  .pending .dot {
    background: var(--status-pending);
  }

  .degraded .dot {
    background: var(--status-degraded);
  }

  .error .dot {
    background: var(--status-error);
  }

  .when {
    grid-column: 2;
    font-size: var(--text-xs);
  }

  @media (max-width: 960px) {
    .home {
      grid-template-columns: minmax(0, 1fr);
    }

    .activity {
      padding-left: 0;
      border-left: none;
    }
  }

  @media (max-width: 640px) {
    .app-main {
      padding: var(--space-2);
    }

    .uses {
      padding: var(--space-2);
    }

    .deps {
      grid-template-columns: minmax(0, 1fr);
    }

    .row {
      flex-wrap: wrap;
    }

    .row-age {
      display: none;
    }
  }
</style>
