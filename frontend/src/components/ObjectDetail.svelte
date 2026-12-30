<!--
  One object of an instance's tree, in the project page's sidebar: its
  kind, name and health, then tabs. Summary, for a kind Kubernetes builds
  in, such as a Deployment, a Service or a pod: what the live object says
  about itself, as facts and tables, the tab such an object opens on
  unless it has logs. Manifest: the live object, read from
  the API server as the person, a Secret's values masked, as YAML in
  colour whose blocks fold. Rendered and
  live, for an object the instance rendered: what AppBahn applied beside
  what the object holds now, line by line, or the two one after the other
  when they differ too much to compare that way. Events: what Kubernetes
  reported about it. Logs, for a pod: its logs, the tab it opens on. A
  person who may not read it sees the API server's refusal.
-->
<script lang="ts">
  import { IconButton, Status } from "@appbahn/design";
  import ArrowLeft from "@lucide/svelte/icons/arrow-left";
  import { untrack } from "svelte";
  import RotateCw from "@lucide/svelte/icons/rotate-cw";
  import { readObject, type ObjectManifest, type Panel } from "../lib/api";
  import { yaml } from "../lib/form";
  import { signal, words } from "../lib/health";
  import { kindIcon } from "../lib/kinds";
  import { lineDiff } from "../lib/linediff";
  import { link, param } from "../lib/router.svelte";
  import { sidebarAddress } from "../lib/selection.svelte";
  import { summarize, summarized } from "../lib/summary";
  import InstanceEvents from "../routes/InstanceEvents.svelte";
  import InstanceLogs from "../routes/InstanceLogs.svelte";
  import ObjectSummary from "./ObjectSummary.svelte";
  import YamlView from "./YamlView.svelte";

  let {
    namespace,
    instance,
    of,
    panel,
    now,
  }: {
    namespace: string;
    /** The instance whose tree it is: its kind's CRD name and its name. */
    instance: { crd: string; name: string };
    /** The object: its kind, its API group and its name. */
    of: { kind: string; group: string; name: string };
    /** The instance's panel; undefined until it comes. */
    panel: Panel | undefined;
    now: number;
  } = $props();

  const select = $derived(`${instance.crd}/${instance.name}`);
  const ref = $derived(
    `${of.group ? `${of.kind}.${of.group}` : of.kind}/${of.name}`,
  );
  /** The object as the tree lists it. */
  const listed = $derived(
    panel?.objects.find(
      (o) => o.kind === of.kind && o.group === of.group && o.name === of.name,
    ),
  );
  const logs = $derived(of.kind === "Pod" && !!listed?.containers?.length);
  const rendered = $derived(!!listed?.manifest);

  /** Whether its kind is one Kubernetes builds in, which has a summary. */
  const summed = $derived(summarized(of.group, of.kind));

  const tabs = $derived([
    ...(logs ? [{ id: "logs", title: "Logs" }] : []),
    ...(summed ? [{ id: "summary", title: "Summary" }] : []),
    { id: "manifest", title: "Manifest" },
    ...(rendered ? [{ id: "diff", title: "Rendered and live" }] : []),
    { id: "events", title: "Events" },
  ]);
  const tab = $derived(
    tabs.some((t) => t.id === param("tab")) ? param("tab") : tabs[0].id,
  );

  function tabAddress(id: string): string {
    return sidebarAddress(namespace, {
      select,
      object: ref,
      tab: id === tabs[0].id ? undefined : id,
    });
  }

  let manifest: ObjectManifest | undefined = $state.raw();
  let failed = $state("");
  let reading = $state(false);
  /** Counts the reads asked for: Read again asks for one more. */
  let reads = $state(0);
  /** The blocks of the manifest the person folded, for the object they
   * folded them in: reading it again keeps them. */
  let folds: { of: string; paths: string[] } = $state({ of: "", paths: [] });

  // Read once it opens, and again when asked; a string as what it
  // follows, so a live update of the page reads nothing again.
  $effect(() => {
    void ref;
    void reads;
    const { group, kind, name } = untrack(() => of);
    manifest = undefined;
    failed = "";
    reading = true;
    let gone = false;
    readObject(namespace, group, kind, name)
      .then((m) => {
        if (!gone) manifest = m;
      })
      .catch((e: unknown) => {
        if (!gone) failed = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (!gone) reading = false;
      });
    return () => {
      gone = true;
    };
  });

  /** What AppBahn applied and the live object, and their line diff, none
   * when they differ too much to compare. */
  const compared = $derived.by(() => {
    if (!manifest?.applied) return undefined;
    const applied = yaml(manifest.applied);
    const live = yaml(manifest.live);
    return { applied, live, diff: lineDiff(applied, live) };
  });
  const diff = $derived(compared?.diff);
  const added = $derived(diff?.filter((l) => l.kind !== "same").length ?? 0);

  /** Its events alone, and its pod alone, for the tabs that show them. */
  const own = $derived(
    panel
      ? {
          ...panel,
          events: panel.events.filter(
            (e) => e.kind === of.kind && e.name === of.name,
          ),
          objects: panel.objects.filter(
            (o) => o.kind === of.kind && o.name === of.name,
          ),
        }
      : undefined,
  );

  /** When the live object says it was created. */
  function createdAt(live: unknown): string | undefined {
    const metadata = (live as { metadata?: { creationTimestamp?: unknown } })
      ?.metadata;
    return typeof metadata?.creationTimestamp === "string"
      ? metadata.creationTimestamp
      : undefined;
  }

  const Icon = $derived(kindIcon(of.kind));
  const health = $derived(listed?.health ?? undefined);
</script>

<div class="detail" data-object-detail={ref}>
  <a class="back" href={sidebarAddress(namespace, { select })} use:link>
    <ArrowLeft size={16} strokeWidth={1.5} aria-hidden="true" />
    {instance.name}
  </a>
  <header class="head">
    <span class="tile" aria-hidden="true">
      <Icon size={24} strokeWidth={1.5} />
    </span>
    <div class="who">
      <p class="kind text-secondary">
        {of.kind}{#if of.group}<span class="group">· {of.group}</span>{/if}
      </p>
      <h2 class="title" tabindex="-1" data-sidebar-title>{of.name}</h2>
      {#if health}
        <p class="state">
          <Status status={signal[health]} />
          {#if listed?.status && listed.status.toLowerCase() !== words[health].toLowerCase()}
            <span class="text-secondary">{listed.status}</span>
          {/if}
        </p>
      {/if}
    </div>
  </header>

  <nav class="tabs" aria-label="Object">
    {#each tabs as t (t.id)}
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

  {#if tab === "logs"}
    {#if own}
      <InstanceLogs panel={own} {namespace} />
    {:else}
      <p class="text-secondary" aria-live="polite">Loading its pod</p>
    {/if}
  {:else if tab === "events"}
    {#if own}
      <InstanceEvents panel={own} {now} />
    {:else}
      <p class="text-secondary" aria-live="polite">Loading its events</p>
    {/if}
  {:else}
    <div class="read">
      <p class="text-secondary note">
        {#if tab === "diff"}
          What AppBahn applied, the fields its template sets, beside the object
          as it is now: lines marked + the object holds beyond them, set by
          Kubernetes, an operator or a person.
        {:else if tab === "summary"}
          What the object says about itself now, read as you.
        {:else}
          The object as the API server holds it now, read as you.
        {/if}
      </p>
      <IconButton
        label="Read it again"
        icon={RotateCw}
        disabled={reading}
        onclick={() => (reads += 1)}
      />
    </div>
    {#if failed}
      <p class="error" role="alert" data-object-failed>{failed}</p>
    {:else if !manifest}
      <p class="text-secondary" aria-live="polite">Reading it</p>
    {:else if tab === "summary"}
      {@const summary = summarize(of.group, of.kind, manifest.live)}
      {#if summary}
        <ObjectSummary {summary} created={createdAt(manifest.live)} {now} />
      {/if}
    {:else if tab === "diff"}
      {#if !compared}
        <p class="text-secondary">AppBahn has not applied it yet.</p>
      {:else if !diff}
        <p class="text-secondary note" data-diff-too-different>
          Too different to compare line by line; showing both.
        </p>
        <h3 class="part">Applied</h3>
        <YamlView text={compared.applied} data-object-applied />
        <h3 class="part">Live</h3>
        <YamlView text={compared.live} data-object-live />
      {:else}
        <p class="text-secondary note" data-diff-count={added}>
          {added === 1 ? "1 line differs" : `${added} lines differ`}
        </p>
        <pre class="code-block diff" data-object-diff><code
            >{#each diff as l, i (i)}<span class="line {l.kind}"
                ><span class="mark" aria-hidden="true"
                  >{l.kind === "added"
                    ? "+"
                    : l.kind === "gone"
                      ? "−"
                      : " "}</span
                ><span class="visually-hidden"
                  >{l.kind === "added"
                    ? "live only: "
                    : l.kind === "gone"
                      ? "applied only: "
                      : ""}</span
                >{l.text}
</span>{/each}</code
          ></pre>
      {/if}
    {:else}
      <YamlView
        text={yaml(manifest.live)}
        folds={folds.of === ref ? folds.paths : []}
        onfold={(paths) => (folds = { of: ref, paths })}
        data-object-manifest
      />
    {/if}
  {/if}
</div>

<style>
  .detail {
    container: detail / inline-size;
  }

  .back {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    margin-bottom: var(--space-2);
    color: var(--text-secondary);
    font-size: var(--text-sm);
    text-decoration: none;
  }

  .back:hover {
    color: var(--accent-text);
    text-decoration: underline;
  }

  .head {
    display: flex;
    gap: var(--space-2);
    min-width: 0;
  }

  .tile {
    display: flex;
    flex: none;
    align-items: center;
    justify-content: center;
    width: var(--space-6);
    height: var(--space-6);
    border-radius: var(--radius-card);
    background: var(--bg-raised);
    color: var(--text-secondary);
  }

  .who {
    min-width: 0;
  }

  .kind {
    margin: 0;
    font-size: var(--text-sm);
  }

  .group {
    margin-left: 0.25em;
    font-family: var(--font-mono);
  }

  .title {
    font-family: var(--font-mono);
    font-size: var(--text-lg);
    overflow-wrap: anywhere;
  }

  .title:focus {
    outline: none;
  }

  .state {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
    margin: var(--space-1) 0 0;
    font-size: var(--text-sm);
  }

  .tabs {
    margin-bottom: var(--space-3);
  }

  .read {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-2);
    margin-bottom: var(--space-1);
  }

  .note {
    margin: 0 0 var(--space-1);
    font-size: var(--text-sm);
  }

  .error {
    color: var(--status-error);
    overflow-wrap: anywhere;
  }

  .part {
    margin: var(--space-2) 0 var(--space-1);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  pre,
  .detail :global(pre.yaml) {
    max-height: none;
    margin: 0;
    font-size: var(--text-sm);
  }

  .line {
    display: block;
  }

  .line.added {
    background: var(--bg-raised);
  }

  .line.gone {
    color: var(--text-secondary);
  }

  .mark {
    display: inline-block;
    width: var(--space-2);
    color: var(--text-tertiary);
  }

  .added .mark,
  .gone .mark {
    color: var(--text-primary);
    font-weight: 600;
  }
</style>
