<!--
  A status: a signal dot and its uppercase word, never colour alone. The word
  comes from the status, so every screen says the same thing for the same
  state. Pending and building pulse, unless motion is reduced.
-->
<script lang="ts" module>
  export type StatusKind =
    "ready" | "degraded" | "error" | "pending" | "stopped" | "building";
</script>

<script lang="ts">
  let { status }: { status: StatusKind } = $props();
</script>

<span class="status {status}">
  <span class="dot" aria-hidden="true"></span>{status.toUpperCase()}
</span>

<style>
  .status {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    font: 500 var(--text-xs) / 1 var(--font-body);
    letter-spacing: 0.08em;
    color: var(--text-primary);
    white-space: nowrap;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: var(--radius-card);
    background: var(--signal);
  }

  .ready {
    --signal: var(--status-ready);
  }

  .degraded {
    --signal: var(--status-degraded);
  }

  .error {
    --signal: var(--status-error);
  }

  .pending {
    --signal: var(--status-pending);
  }

  .building {
    --signal: var(--status-building);
  }

  .stopped .dot {
    background: transparent;
    border: 1.5px solid var(--status-stopped);
  }

  @media (prefers-reduced-motion: no-preference) {
    .pending .dot,
    .building .dot {
      animation: pulse 1.4s ease-in-out infinite;
    }
  }

  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }
</style>
