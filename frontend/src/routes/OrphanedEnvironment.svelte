<!--
  What an orphaned environment's page says above its instances: that the
  project no longer has the environment, that its namespace keeps running,
  and how it comes back; and Delete namespace, which asks first. The
  confirmation lists what the deletion breaks and keeps: the instances of
  other namespaces that use what runs here, and the volumes of the
  instances here, each kept or deleted with the namespace as its
  PersistentVolume's reclaim policy says. It deletes only once the
  environment's name is typed, with one request as the person, which the
  command shown repeats. A person who may not delete the namespace sees
  the button disabled, with the permission it takes; anyone sees it
  disabled until the namespace's instances have come, as the confirmation
  cannot say what the deletion breaks before.
-->
<script lang="ts">
  import { Button } from "@appbahn/design";
  import { deleteEnvironment, type Instances } from "../lib/api";
  import { projectAddress } from "../lib/namespace.svelte";
  import { environmentToOpen, type Place } from "../lib/projects.svelte";
  import { navigate } from "../lib/router.svelte";

  let {
    place,
    namespace,
    data,
  }: {
    place: Place;
    namespace: string;
    /** The namespace's instances; undefined until they come. */
    data: Instances | undefined;
  } = $props();

  const orphaned = $derived(place.orphaned!);
  const project = $derived(place.project.name);

  let dialog: HTMLDialogElement | undefined = $state();
  let typed = $state("");
  let deleting = $state(false);
  let refused = $state("");

  const command = $derived(`kubectl delete namespace ${namespace}`);
  /** Whether the namespace's instances have come: until then the
   * confirmation knows nothing of what the deletion breaks. */
  const loaded = $derived(data !== undefined);
  const why = $derived(
    !orphaned.delete.allowed
      ? "orphaned-denied"
      : !loaded
        ? "orphaned-loading"
        : undefined,
  );
  const instances = $derived(data?.instances ?? []);

  /** The instances of other namespaces that use what runs here, each once,
   * as far as the person sees them. */
  const consumers = $derived(
    [
      ...instances.flatMap((i) =>
        i.usedBy
          .filter((c) => c.namespace && c.namespace !== namespace)
          .map((c) => ({ ...c, uses: i.name })),
      ),
      ...instances.flatMap((i) =>
        i.claims
          .filter((c) => c.namespace !== namespace)
          .map((c) => ({
            kind: c.kind,
            name: c.consumer,
            namespace: c.namespace,
            uses: i.name,
          })),
      ),
    ].filter(
      (c, at, all) =>
        all.findIndex(
          (d) =>
            d.kind === c.kind &&
            d.name === c.name &&
            d.namespace === c.namespace &&
            d.uses === c.uses,
        ) === at,
    ),
  );
  const volumes = $derived(
    instances.flatMap((i) => i.volumes.map((v) => ({ ...v, of: i.name }))),
  );
  /** The permissions the person lacks to see all of them. */
  const unseen = $derived(
    [
      ...instances.flatMap((i) => (i.claimsDenied ? [i.claimsDenied] : [])),
      ...instances.flatMap((i) => (i.volumesDenied ? [i.volumesDenied] : [])),
      ...(data?.denied ?? []),
    ].filter((p, at, all) => all.indexOf(p) === at),
  );

  function ask() {
    if (!orphaned.delete.allowed || !loaded) return;
    typed = "";
    refused = "";
    dialog?.showModal();
  }

  async function remove() {
    if (typed.trim() !== orphaned.name || !loaded) return;
    // The project as it is now: once deleted, the namespace leaves it, and
    // that may show here before the deletion's answer does.
    const from = place.project;
    const gone = namespace;
    deleting = true;
    const refusal = await deleteEnvironment(gone);
    deleting = false;
    if (refusal) {
      refused = refusal.message;
      return;
    }
    dialog?.close();
    // The project no longer keeps the namespace deleted.
    const next = environmentToOpen({
      ...from,
      orphaned: from.orphaned.filter((o) => o.namespace !== gone),
    });
    if (next) navigate(projectAddress(next));
  }

  function fate(retained: boolean | null | undefined): string {
    if (retained === true) return "kept";
    if (retained === false) return "deleted with the namespace";
    return "its volume's policy unknown";
  }
</script>

<section class="orphaned" aria-labelledby="orphaned-title" data-orphaned-notice>
  <h2 id="orphaned-title">Orphaned environment</h2>
  <p>
    <span class="mono">{orphaned.name}</span> is no longer an environment of
    <span class="mono">{project}</span>. Its namespace
    <span class="mono">{namespace}</span> keeps running; add the environment back
    with this namespace to re-attach it.
  </p>
  <div class="actions">
    <Button
      variant="danger"
      disabled={why !== undefined}
      onclick={ask}
      aria-describedby={why}
      data-delete-namespace
    >
      Delete namespace
    </Button>
    {#if !orphaned.delete.allowed}
      <p class="text-secondary missing" id="orphaned-denied">
        Deleting it takes
        <span class="mono" data-missing-permission="delete-namespace">
          {orphaned.delete.permission}
        </span>, which you do not have.
      </p>
    {:else if !loaded}
      <p
        class="text-secondary missing"
        id="orphaned-loading"
        aria-live="polite"
        data-orphaned-loading
      >
        Loading what runs in it, to list what deleting it breaks.
      </p>
    {/if}
  </div>
</section>

<dialog
  bind:this={dialog}
  aria-labelledby="delete-namespace-title"
  data-delete-environment
>
  <h2 id="delete-namespace-title">
    Delete namespace <span class="mono">{namespace}</span>?
  </h2>
  <p class="text-secondary">
    It deletes everything in it, whatever its instances' deletion policies say.
  </p>
  {#if !loaded}
    <p class="text-secondary" aria-live="polite">
      Loading what runs in it, to list what deleting it breaks.
    </p>
  {:else}
    <ul class="impact">
      <li data-impact="consumers">
        {#if consumers.length === 0}
          No instance of another namespace uses what runs here.
        {:else}
          Instances of other namespaces that use what runs here lose it:
          <ul>
            {#each consumers as c (`${c.namespace}/${c.kind}/${c.name}/${c.uses}`)}
              <li data-consumer={`${c.namespace}/${c.name}`}>
                <span class="mono">{c.kind} {c.name}</span> in
                <span class="mono">{c.namespace}</span> uses
                <span class="mono">{c.uses}</span>
              </li>
            {/each}
          </ul>
        {/if}
      </li>
      <li data-impact="volumes">
        {#if volumes.length === 0}
          No instance here has a volume.
        {:else}
          Volumes:
          <ul>
            {#each volumes as v (`${v.of}/${v.claim}`)}
              <li
                data-volume={v.claim}
                data-retained={v.retained === true
                  ? "true"
                  : v.retained === false
                    ? "false"
                    : undefined}
              >
                <span class="mono">{v.claim}</span>
                {#if v.capacity}({v.capacity}){/if} of
                <span class="mono">{v.of}</span>: {fate(v.retained)}
              </li>
            {/each}
          </ul>
        {/if}
      </li>
      {#if unseen.length > 0}
        <li data-impact="unseen">
          There may be more: your account lacks
          {#each unseen as p, i (p)}
            <span class="mono">{p}</span>{i < unseen.length - 1 ? ", " : ""}
          {/each}.
        </li>
      {/if}
    </ul>
  {/if}
  <p class="text-secondary note">
    Delete sends one request, as you, which this command repeats:
  </p>
  <pre class="code-block" data-command><code>{command}</code></pre>
  <label class="confirm">
    <span>
      Type the environment's name, <span class="mono">{orphaned.name}</span>, to
      delete it
    </span>
    <input
      type="text"
      bind:value={typed}
      autocomplete="off"
      spellcheck="false"
      data-confirm-name
    />
  </label>
  {#if refused}
    <p class="error" role="alert" data-refused>{refused}</p>
  {/if}
  <div class="buttons">
    <Button onclick={() => dialog?.close()}>Cancel</Button>
    <Button
      variant="danger"
      disabled={deleting || !loaded || typed.trim() !== orphaned.name}
      onclick={remove}
      data-confirm-delete
    >
      Delete {namespace}
    </Button>
  </div>
</dialog>

<style>
  .orphaned {
    margin-bottom: var(--space-4);
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--border);
    border-left: 3px solid var(--status-degraded);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
    overflow-wrap: anywhere;
  }

  .orphaned h2 {
    margin-bottom: var(--space-1);
    font-family: var(--font-body);
    font-size: var(--text-base);
    font-weight: 600;
    letter-spacing: normal;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1) var(--space-2);
    margin-top: var(--space-2);
  }

  .missing,
  .note {
    margin: 0;
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .note {
    margin-bottom: var(--space-2);
  }

  dialog {
    width: min(36rem, calc(100vw - 2 * var(--space-2)));
    overflow-wrap: anywhere;
  }

  dialog h2 {
    margin-bottom: var(--space-2);
    font-size: var(--text-xl);
  }

  .impact {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin: var(--space-2) 0;
    padding-left: var(--space-2);
  }

  .impact ul {
    margin-top: calc(var(--space-1) / 2);
    padding-left: var(--space-2);
  }

  .confirm {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin-bottom: var(--space-2);
  }

  pre,
  .error {
    margin-bottom: var(--space-2);
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-1);
  }
</style>
