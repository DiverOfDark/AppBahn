<!--
  The AppBahn mark with the wordmark. The mark is never recoloured; the word
  is Geist 700 in text-primary, so it reads in both themes.
-->
<script lang="ts">
  import mark from "./assets/favicon-192.png";

  let { size = 24 }: { size?: number } = $props();
</script>

<span class="logo">
  <img src={mark} width={size} height={size} alt="" />
  <span class="word">AppBahn</span>
</span>

<style>
  .logo {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
  }

  img {
    display: block;
    border-radius: var(--radius-input);
  }

  .word {
    font-family: var(--font-heading);
    font-size: var(--text-md);
    font-weight: 700;
    letter-spacing: -0.01em;
    color: var(--text-primary);
  }
</style>
