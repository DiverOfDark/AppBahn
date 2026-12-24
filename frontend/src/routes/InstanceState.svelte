<!--
  An instance's state as a status, with the step it is at when it is not
  ready: Rendered, Waiting or Failed.
-->
<script lang="ts">
  import { Status } from "@appbahn/design";
  import type { InstanceState } from "../lib/api";
  import { stateSignal as signal } from "../lib/health";

  let { state }: { state: InstanceState } = $props();

  const step: Record<InstanceState, string> = {
    ready: "",
    rendered: "Rendered",
    waiting: "Waiting for a value",
    failed: "Not rendered",
    pending: "",
  };
</script>

<span class="state">
  <Status status={signal[state]} />
  {#if step[state]}
    <span class="step text-secondary">{step[state]}</span>
  {/if}
</span>

<style>
  .state {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
  }

  .step {
    font-size: var(--text-sm);
  }
</style>
