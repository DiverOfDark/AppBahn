<!--
  Shown after signing out, and when signing in failed, with the reason. It
  needs no session, so it is the one page that never redirects.
-->
<script lang="ts">
  import { Button, Logo } from "@appbahn/design";

  const error = new URLSearchParams(location.search).get("error");
</script>

<main class="signed-out">
  <Logo size={32} />
  <section>
    <h1>{error ? "Sign-in failed" : "Signed out"}</h1>
    <p class="text-secondary">
      {error ?? "Your session has ended in this browser."}
    </p>
    <form action="/auth/login" method="get">
      <Button variant="primary" type="submit">Sign in</Button>
    </form>
  </section>
</main>

<style>
  .signed-out {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-4);
    min-height: 100vh;
    padding: var(--space-8) var(--space-2);
  }

  section {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    width: 100%;
    max-width: 440px;
    padding: var(--space-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--bg-surface);
  }

  h1 {
    font-size: var(--text-xl);
  }

  p {
    overflow-wrap: anywhere;
  }
</style>
