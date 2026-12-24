<!--
  A pod's logs, read from the API server as the person: the pods of the
  instance's tree to pick from, a container picker for a pod of several
  containers, init containers included, follow mode, on by default, which
  keeps reading and keeps the newest line in view while the view is at the
  bottom, and off stops reading, and a search that shows only the lines
  with its text, the matches marked. Scrolled up, the view stays where it
  is and offers a jump back to the newest line. A person who may not
  read the logs sees the API server's answer. The kubectl command that
  reads the same lines is shown with them. Lines a program coloured for a
  terminal show in their colours, and emoji in colour.
-->
<script lang="ts">
  import { Button } from "@appbahn/design";
  import { untrack } from "svelte";
  import { SvelteURLSearchParams } from "svelte/reactivity";
  import { marked, segments, type Segment } from "../lib/ansi";
  import { readLogs, type Panel } from "../lib/api";
  import { navigate, param, route } from "../lib/router.svelte";

  let { panel, namespace }: { panel: Panel; namespace: string } = $props();

  /** The lines a read keeps, the newest. */
  const KEEP = 5000;

  const pods = $derived(panel.objects.filter((o) => o.kind === "Pod"));
  const pod = $derived(pods.find((p) => p.name === param("pod")) ?? pods.at(0));
  /** The pod's name: a new panel brings a new `pod` object for the same
   * pod, and only a new name starts a new read. */
  const podName = $derived(pod?.name);
  /** The pod's containers, then its init containers. */
  const containers = $derived(
    pod
      ? [
          ...(pod.containers ?? []).map((name) => ({ name, init: false })),
          ...(pod.initContainers ?? []).map((name) => ({ name, init: true })),
        ]
      : [],
  );

  let picked = $state("");
  const container = $derived(
    containers.some((c) => c.name === picked)
      ? picked
      : (containers.at(0)?.name ?? ""),
  );
  let follow = $state(true);
  let search = $state("");

  /** A line read: its styled runs, and its text as shown. */
  interface Line {
    runs: Segment[];
    text: string;
  }

  function line(raw: string): Line {
    const runs = segments(raw);
    return { runs, text: runs.map((r) => r.text).join("") };
  }

  let lines: Line[] = $state.raw([]);
  let failed = $state("");
  let reading = $state(false);
  let box: HTMLDivElement | undefined = $state();
  /** Whether the view is at its bottom, where following keeps it. */
  let pinned = $state(true);
  /** Counts the reads asked for: turning follow on asks for a new one. */
  let reads = $state(0);
  /** Stops the read under way. */
  let stop: (() => void) | undefined;

  function toggle(event: Event & { currentTarget: HTMLInputElement }): void {
    follow = event.currentTarget.checked;
    // Off stops reading and keeps the lines read; on reads again, and
    // shows the newest line.
    if (follow) {
      reads += 1;
      pinned = true;
    } else stop?.();
  }

  $effect(() => {
    // A new pod or container, or follow turned on, starts a new read.
    const name = podName;
    const at = container;
    void reads;
    const following = untrack(() => follow);
    lines = [];
    failed = "";
    if (!name) return;
    const abort = new AbortController();
    let partial = "";
    reading = true;
    readLogs(
      {
        namespace,
        pod: name,
        container: at || undefined,
        follow: following,
      },
      (text) => {
        const parts = (partial + text).split("\n");
        partial = parts.pop() ?? "";
        if (parts.length > 0)
          lines = [...lines, ...parts.map(line)].slice(-KEEP);
      },
      abort.signal,
    )
      .then(() => {
        if (partial) lines = [...lines, line(partial)].slice(-KEEP);
      })
      .catch((e: unknown) => {
        if (abort.signal.aborted) return;
        failed = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        if (!abort.signal.aborted) reading = false;
      });
    stop = () => {
      abort.abort();
      reading = false;
    };
    return stop;
  });

  /** The lines the search lets through. */
  const shown = $derived.by(() => {
    const needle = search.trim().toLowerCase();
    return needle === ""
      ? lines
      : lines.filter((l) => l.text.toLowerCase().includes(needle));
  });

  /** How close to its bottom, in pixels, the view counts as there. */
  const NEAR = 8;

  function scrolled(): void {
    if (!box) return;
    pinned = box.scrollHeight - box.scrollTop - box.clientHeight <= NEAR;
  }

  function jump(): void {
    pinned = true;
    if (box) box.scrollTop = box.scrollHeight;
  }

  $effect(() => {
    // Following keeps the newest line in view, unless the person scrolled
    // up to read.
    void shown.length;
    if (follow && pinned && box) box.scrollTop = box.scrollHeight;
  });

  /** A run's style without its background, which a match's mark keeps. */
  function foreground(style: string): string {
    return style
      .split(";")
      .filter((d) => !d.startsWith("background-color:"))
      .join(";");
  }

  function pickPod(event: Event): void {
    const query = new SvelteURLSearchParams(route.search);
    query.set("pod", (event.currentTarget as HTMLSelectElement).value);
    picked = "";
    navigate(`${route.path}?${query.toString()}`);
  }

  /** A structured line, as JSON loggers write them: its time, level,
   * message and the rest of its fields. */
  interface Structured {
    time: string;
    level: string;
    message: string;
    rest: string;
  }

  const LEVELS: Record<string, string> = {
    error: "error",
    err: "error",
    fatal: "error",
    panic: "error",
    warn: "warn",
    warning: "warn",
    info: "info",
    debug: "debug",
    trace: "debug",
  };

  function pick(o: Record<string, unknown>, keys: string[]): unknown {
    for (const k of keys) if (k in o) return o[k];
    return undefined;
  }

  /** A line as a structured entry, when it is a JSON object with a
   * message. */
  function structured(line: string): Structured | undefined {
    if (!line.startsWith("{")) return undefined;
    let o: Record<string, unknown>;
    try {
      o = JSON.parse(line) as Record<string, unknown>;
    } catch {
      return undefined;
    }
    if (typeof o !== "object" || o === null) return undefined;
    const fields =
      typeof o.fields === "object" && o.fields !== null
        ? (o.fields as Record<string, unknown>)
        : {};
    const message =
      pick(o, ["msg", "message"]) ?? pick(fields, ["message", "msg"]);
    if (typeof message !== "string") return undefined;
    const time = pick(o, ["timestamp", "time", "ts", "@timestamp"]);
    const level = pick(o, ["level", "lvl", "severity"]);
    const skip = new Set([
      "msg",
      "message",
      "timestamp",
      "time",
      "ts",
      "@timestamp",
      "level",
      "lvl",
      "severity",
      "fields",
    ]);
    const rest = [
      ...Object.entries(o).filter(([k]) => !skip.has(k)),
      ...Object.entries(fields).filter(([k]) => k !== "message" && k !== "msg"),
    ]
      .map(([k, v]) => `${k}=${typeof v === "string" ? v : JSON.stringify(v)}`)
      .join(" ");
    const at = typeof time === "string" ? Date.parse(time) : NaN;
    return {
      time: Number.isNaN(at)
        ? ""
        : new Date(at).toLocaleTimeString([], { hour12: false }),
      level: typeof level === "string" ? level.toLowerCase() : "",
      message,
      rest,
    };
  }

  let copiedCommand = $state(false);
  async function copyCommand(): Promise<void> {
    await navigator.clipboard.writeText(command);
    copiedCommand = true;
    setTimeout(() => (copiedCommand = false), 2000);
  }

  const command = $derived(
    pod
      ? `kubectl logs -n ${namespace} ${pod.name}${container ? ` -c ${container}` : ""} --tail 1000${follow ? " -f" : ""}`
      : "",
  );
</script>

{#if pods.length === 0}
  <p class="text-secondary">
    Its Tree shows no pod{panel.denied?.length ? " that you may see" : ""}:
    there are no logs to read.
  </p>
{:else}
  <div class="controls">
    {#if pods.length > 1}
      <label class="control">
        <span class="control-label">Pod</span>
        <select name="pod" value={pod?.name} onchange={pickPod}>
          {#each pods as p (p.name)}
            <option value={p.name}>{p.name}</option>
          {/each}
        </select>
      </label>
    {/if}
    {#if containers.length > 1}
      <label class="control">
        <span class="control-label">Container</span>
        <select
          name="container"
          value={container}
          onchange={(e) => (picked = e.currentTarget.value)}
        >
          {#each containers as c (c.name)}
            <option value={c.name}>
              {c.init ? `${c.name} (init)` : c.name}
            </option>
          {/each}
        </select>
      </label>
    {/if}
    <label class="control search">
      <span class="visually-hidden">Search</span>
      <input
        type="search"
        name="search"
        placeholder="Search the logs"
        autocomplete="off"
        spellcheck="false"
        bind:value={search}
      />
    </label>
    <label class="follow">
      <input type="checkbox" name="follow" checked={follow} onchange={toggle} />
      Follow
    </label>
    <Button
      variant="ghost"
      onclick={copyCommand}
      title={command}
      data-command={command}
    >
      {copiedCommand ? "Copied" : "Copy kubectl command"}
    </Button>
  </div>
  {#if failed}
    <p class="error refusal" role="alert" data-logs-error>{failed}</p>
  {/if}
  <div
    class="lines code-block mono"
    bind:this={box}
    onscroll={scrolled}
    data-logs={pod?.name}
    data-container={container}
    data-following={follow && reading}
    aria-live="off"
  >
    {#each shown as l, i (i)}
      {@const entry = search.trim() ? undefined : structured(l.text)}
      <div class="line" data-line>
        {#if entry}
          {#if entry.time}<span class="time">{entry.time}</span>{/if}
          {#if entry.level}<span class="level {LEVELS[entry.level] ?? ''}">
              {entry.level}
            </span>{/if}
          <span class="message">{entry.message}</span>
          {#if entry.rest}<span class="rest">{entry.rest}</span>{/if}
        {:else}
          {#each marked(l.runs, search.trim().toLowerCase()) as part, j (j)}
            {#if part.match}<mark style={foreground(part.style) || undefined}>
                {part.text}
              </mark>{:else if part.style}<span style={part.style}>
                {part.text}
              </span>{:else}{part.text}{/if}
          {/each}
        {/if}
      </div>
    {:else}
      <p class="text-secondary empty">
        {#if search.trim() && lines.length > 0}
          No line has “{search.trim()}”.
        {:else if reading}
          Waiting for lines
        {:else}
          No lines.
        {/if}
      </p>
    {/each}
  </div>
  {#if !pinned && shown.length > 0}
    <div class="jump">
      <Button variant="ghost" onclick={jump} data-jump>Jump to newest</Button>
    </div>
  {/if}
{/if}

<style>
  .controls {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: var(--space-2);
    margin-bottom: var(--space-2);
  }

  .control {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    min-width: 0;
    max-width: 100%;
  }

  .search {
    flex: 1 1 12em;
  }

  /* As tall as the fields beside it, so the box lines up with them. */
  .follow {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    height: var(--space-4);
  }

  .refusal {
    margin-bottom: var(--space-2);
  }

  .control-label {
    font-size: var(--text-sm);
    color: var(--text-secondary);
  }

  .time,
  .rest {
    color: var(--text-tertiary);
  }

  .time {
    margin-right: var(--space-1);
  }

  .level {
    display: inline-block;
    min-width: 5ch;
    margin-right: var(--space-1);
    text-transform: uppercase;
    color: var(--text-secondary);
  }

  .level.warn {
    color: var(--status-degraded);
  }

  .level.error {
    color: var(--status-error);
  }

  .message {
    color: var(--text-primary);
  }

  .rest {
    margin-left: var(--space-1);
  }

  .lines {
    /* Colour emoji where the monospace font has none. */
    font-family:
      var(--font-mono), "Apple Color Emoji", "Segoe UI Emoji",
      "Noto Color Emoji", emoji;
    height: max(20rem, calc(100dvh - 22rem));
    overflow: hidden auto;
    padding: var(--space-2);
    white-space: normal;
  }

  .jump {
    display: flex;
    justify-content: flex-end;
    margin-top: var(--space-1);
  }

  .line {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  mark {
    background: var(--accent-muted);
    color: var(--text-primary);
  }

  .empty {
    margin: 0;
  }
</style>
