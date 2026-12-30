<!--
  The top bar's account menu, at its right end: a button with the person's
  name, and under it a menu that says who is signed in, their name and the
  username the API server knows them by, and holds Sign out, a form the
  browser posts. A popover, so it escapes the bar: the button again, Escape
  or a click outside closes it, and Escape gives the button back the
  focus. Opened, its first item takes the focus, and the arrow keys, Home
  and End move between its items. On a phone the button is its icon alone.
-->
<script lang="ts">
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import CircleUser from "@lucide/svelte/icons/circle-user";
  import LogOut from "@lucide/svelte/icons/log-out";
  import type { Me } from "../lib/api";

  let {
    user,
    form = $bindable(),
  }: {
    /** Who is signed in; undefined until the answer comes. */
    user?: Me;
    /** The form that signs out, for what else submits it. */
    form?: HTMLFormElement;
  } = $props();

  let menu: HTMLDivElement;
  let open = $state(false);

  const items = () =>
    Array.from(menu.querySelectorAll<HTMLElement>('[role="menuitem"]'));

  function toggled(event: ToggleEvent) {
    open = event.newState === "open";
    if (open) items()[0]?.focus();
  }

  /** The arrow keys, Home and End move between the menu's items. */
  function keys(event: KeyboardEvent) {
    const all = items();
    const at = all.indexOf(document.activeElement as HTMLElement);
    const to =
      event.key === "ArrowDown"
        ? (at + 1) % all.length
        : event.key === "ArrowUp"
          ? (at - 1 + all.length) % all.length
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? all.length - 1
              : -1;
    if (to < 0) return;
    event.preventDefault();
    all[to]?.focus();
  }
</script>

<button
  type="button"
  class="button ghost account"
  popovertarget="account-menu"
  aria-label={user ? `Account of ${user.name}` : "Account"}
  aria-haspopup="menu"
  aria-expanded={open}
  title={user?.username}
  data-account
>
  <CircleUser size={16} strokeWidth={1.5} aria-hidden="true" />
  {#if user}
    <span class="name">{user.name}</span>
  {/if}
  <span class="chevron">
    <ChevronDown size={14} strokeWidth={1.5} aria-hidden="true" />
  </span>
</button>

<div
  bind:this={menu}
  id="account-menu"
  class="menu"
  popover="auto"
  ontoggle={toggled}
  data-account-menu
>
  {#if user}
    <div class="who" data-account-who>
      <span class="full">{user.name}</span>
      {#if user.username !== user.name}
        <span class="username text-secondary">{user.username}</span>
      {/if}
    </div>
  {/if}
  <form action="/auth/logout" method="post" bind:this={form}>
    <div role="menu" tabindex="-1" aria-label="Account" onkeydown={keys}>
      <button type="submit" class="item" role="menuitem" data-sign-out>
        <LogOut size={16} strokeWidth={1.5} aria-hidden="true" />
        Sign out
      </button>
    </div>
  </form>
</div>

<style>
  .account {
    min-width: 0;
    max-width: 16rem;
    anchor-name: --account;
  }

  .account[aria-expanded="true"] {
    background: var(--bg-raised);
    color: var(--text-primary);
  }

  .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .chevron {
    display: flex;
    flex: none;
    color: var(--text-tertiary);
  }

  .menu {
    position: fixed;
    position-anchor: --account;
    top: anchor(bottom);
    right: anchor(right);
    left: auto;
    box-sizing: border-box;
    width: max-content;
    min-width: 14rem;
    max-width: min(24rem, calc(100vw - 2 * var(--space-1)));
    margin: var(--space-1) 0 0;
    padding: var(--space-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-card);
    background: var(--bg-overlay);
    color: var(--text-primary);
    box-shadow: var(--shadow-float);
  }

  .who {
    display: flex;
    flex-direction: column;
    margin-bottom: var(--space-1);
    padding: var(--space-1) var(--space-1) var(--space-2);
    border-bottom: 1px solid var(--border);
  }

  .full {
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .username {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }

  form {
    margin: 0;
  }

  .item {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    width: 100%;
    min-height: var(--space-4);
    padding: 0 var(--space-1);
    border: none;
    border-radius: var(--radius-input);
    background: none;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .item:hover,
  .item:focus-visible {
    background: var(--bg-raised);
  }

  .item:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }

  @media (max-width: 960px) {
    .name,
    .chevron {
      display: none;
    }

    .account {
      width: var(--space-4);
      padding: 0;
      justify-content: center;
    }
  }

  @media (max-width: 640px) {
    .item {
      min-height: 44px;
    }
  }
</style>
