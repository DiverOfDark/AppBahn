<!--
  An instance's actions: Edit, which opens its form with its parameters,
  whose Save adds a pending change, the changes to it still pending, which
  open their review, and Delete, which asks first and is sent at once.
  The confirmation names the instance and
  says what deleting it does: to its data, as its `DataProtected`
  condition says, with a warning when nothing keeps it; to its volumes;
  and that it waits while other instances use it or claim it. Each action
  is one request as the person, which the command shown repeats; one the
  person may not take shows disabled, with the permission it takes, in one
  sentence for both. `edit` and `ask` let the command palette run them.
-->
<script lang="ts">
  import { Button } from "@appbahn/design";
  import Ellipsis from "@lucide/svelte/icons/ellipsis";
  import { deleteInstance, type Instance } from "../lib/api";
  import { pending } from "../lib/pending.svelte";
  import { sameInstance } from "../lib/queue";
  import { link, navigate } from "../lib/router.svelte";
  import { sidebarAddress } from "../lib/selection.svelte";

  let {
    instance,
    namespace,
    docked = false,
  }: {
    instance: Instance;
    namespace: string;
    /** Whether the view shows in the project page's sidebar, where its
     * form opens too. */
    docked?: boolean;
  } = $props();

  let dialog: HTMLDialogElement | undefined = $state();
  let menu: HTMLDivElement | undefined = $state();
  const menuId = $derived(`actions-${instance.name}`);
  let deleting = $state(false);
  let refused = $state("");

  const editAddress = $derived(
    docked
      ? sidebarAddress(namespace, {
          select: `${instance.crd}/${instance.name}`,
          edit: "1",
        })
      : `/edit?${new URLSearchParams({
          template: instance.template,
          namespace,
          name: instance.name,
        }).toString()}`,
  );

  /** The changes to it that wait to be applied. */
  const waiting = $derived(
    pending.list.filter(
      (c) =>
        c.state !== "applied" &&
        sameInstance(c, { namespace, crd: instance.crd, name: instance.name }),
    ).length,
  );

  /** Whether deleting keeps the data, as the controller says. */
  const protection = $derived(
    instance.conditions.find((c) => c.type === "DataProtected"),
  );

  const command = $derived(
    `kubectl delete ${instance.crd} ${instance.name} -n ${namespace}`,
  );

  /** Asks whether to delete it, when the person may. */
  export function ask(): void {
    if (!instance.delete?.allowed) return;
    refused = "";
    dialog?.showModal();
  }

  /** Opens its form, when the person may change it. */
  export function edit(): void {
    if (instance.edit?.allowed) navigate(editAddress);
  }

  /** The actions the person may not take, each with its permission. */
  const denied = $derived(
    [
      instance.edit && !instance.edit.allowed
        ? { id: "edit", what: "Changing it", ...instance.edit }
        : undefined,
      instance.delete && !instance.delete.allowed
        ? { id: "delete", what: "deleting it", ...instance.delete }
        : undefined,
    ].filter((d) => d !== undefined),
  );
  const deniedId = $derived(`denied-${instance.name}`);

  async function remove() {
    deleting = true;
    const refusal = await deleteInstance(
      namespace,
      instance.crd,
      instance.name,
    );
    deleting = false;
    if (refusal) {
      refused = refusal.message;
      return;
    }
    dialog?.close();
    navigate(`/instances?${new URLSearchParams({ namespace }).toString()}`);
  }

  /** A consumer as people name it. */
  function consumer(c: {
    kind: string;
    name: string;
    namespace?: string | null;
  }) {
    return c.namespace
      ? `${c.kind} ${c.name} in ${c.namespace}`
      : `${c.kind} ${c.name}`;
  }
</script>

<div class="actions" data-actions>
  {#if instance.edit?.allowed}
    <a class="button secondary" href={editAddress} use:link data-action="edit">
      Edit
    </a>
  {:else}
    <Button
      disabled
      data-action="edit"
      aria-describedby={instance.edit ? deniedId : undefined}
    >
      Edit
    </Button>
  {/if}
  {#if waiting > 0}
    <Button
      variant="ghost"
      aria-haspopup="dialog"
      onclick={() => (pending.open = true)}
      data-instance-pending={waiting}
    >
      {waiting === 1 ? "1 pending change" : `${waiting} pending changes`}
    </Button>
  {/if}
  <button
    type="button"
    class="button secondary more"
    popovertarget={menuId}
    aria-label="More actions"
    data-action="more"
  >
    <Ellipsis size={16} strokeWidth={1.5} aria-hidden="true" />
  </button>
  <div class="menu" id={menuId} popover="auto" bind:this={menu} role="menu">
    <button
      type="button"
      class="item danger"
      role="menuitem"
      disabled={!instance.delete?.allowed}
      onclick={() => {
        menu?.hidePopover();
        ask();
      }}
      data-action="delete"
      aria-describedby={instance.delete && !instance.delete.allowed
        ? deniedId
        : undefined}
    >
      Delete {instance.name}
    </button>
  </div>
</div>
{#if denied.length > 0}
  <!-- One sentence, whether one action is denied or both. -->
  <p class="text-secondary missing" id={deniedId}>
    {#each denied as d, i (d.id)}
      {i === 0 ? d.what.charAt(0).toUpperCase() + d.what.slice(1) : d.what}
      takes
      <span class="mono" data-missing-permission={d.id}>
        {d.permission}
      </span>{i < denied.length - 1 ? " and " : ""}
    {/each}{denied.length > 1
      ? "; you have neither."
      : ", which you do not have."}
  </p>
{/if}

<dialog bind:this={dialog} aria-labelledby="delete-title" data-delete>
  <h2 id="delete-title">
    Delete {instance.kind}
    <span class="mono">{instance.name}</span> in {namespace}?
  </h2>
  <ul class="impact">
    {#if protection}
      <li
        class:warning={protection.status !== "True"}
        data-impact="data"
        data-protected={protection.status}
      >
        {#if protection.status !== "True"}
          <strong>Its data is not kept.</strong>
        {/if}
        {protection.message}
      </li>
    {:else if instance.deletionPolicy}
      <li data-impact="data">
        Its <span class="mono">deletionPolicy</span> is
        <span class="mono">{instance.deletionPolicy}</span>.
      </li>
    {/if}
    {#if instance.volumes.length > 0}
      <li data-impact="volumes">
        Its volumes:
        {#each instance.volumes as v, i (v.claim)}
          <span class="mono">{v.claim}</span>{i < instance.volumes.length - 1
            ? ", "
            : ""}
        {/each}.
      </li>
    {/if}
    {#if instance.usedBy.length > 0}
      <li data-impact="used-by">
        Deleting it waits until nothing uses it. Used by
        {#each instance.usedBy as c, i (consumer(c))}
          <span class="mono">{consumer(c)}</span>{i < instance.usedBy.length - 1
            ? ", "
            : ""}
        {/each}.
      </li>
    {/if}
    {#if instance.claims.length > 0}
      <li data-impact="claims">
        Deleting it waits until no other namespace claims it. Claimed by
        {#each instance.claims as c, i (c.name)}
          <span class="mono">
            {consumer({
              kind: c.kind,
              name: c.consumer,
              namespace: c.namespace,
            })}
          </span>{i < instance.claims.length - 1 ? ", " : ""}
        {/each}.
      </li>
    {/if}
  </ul>
  <p class="text-secondary note">
    Delete sends one request, as you, which this command repeats:
  </p>
  <pre class="code-block" data-command><code>{command}</code></pre>
  {#if refused}
    <p class="error" role="alert" data-refused>{refused}</p>
  {/if}
  <div class="buttons">
    <Button onclick={() => dialog?.close()}>Cancel</Button>
    <Button variant="danger" disabled={deleting} onclick={remove}>
      Delete {instance.name}
    </Button>
  </div>
</dialog>

<style>
  .more {
    width: var(--space-4);
    padding: 0;
    justify-content: center;
    anchor-name: --instance-more;
  }

  .menu {
    position: fixed;
    position-anchor: --instance-more;
    top: anchor(bottom);
    right: anchor(right);
    left: auto;
    margin: var(--space-1) 0 0;
    padding: var(--space-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-overlay);
    box-shadow: var(--shadow-float);
  }

  .item {
    display: block;
    width: 100%;
    padding: var(--space-1) var(--space-2);
    border: none;
    border-radius: var(--radius-input);
    background: none;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .item:hover:not(:disabled) {
    background: var(--bg-raised);
  }

  .item.danger {
    color: var(--status-error);
  }

  .item:disabled {
    color: var(--text-tertiary);
    cursor: not-allowed;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1);
    margin-bottom: var(--space-2);
  }

  .missing,
  .note {
    margin: 0 0 var(--space-2);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  dialog {
    width: min(36rem, calc(100vw - 2 * var(--space-2)));
  }

  h2 {
    margin-bottom: var(--space-2);
    font-size: var(--text-xl);
    overflow-wrap: anywhere;
  }

  .impact {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin: 0 0 var(--space-2);
    padding-left: var(--space-2);
    overflow-wrap: anywhere;
  }

  .warning {
    padding-left: var(--space-1);
    border-left: 2px solid var(--status-degraded);
  }

  pre,
  .error {
    margin-bottom: var(--space-2);
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-1);
  }
</style>
