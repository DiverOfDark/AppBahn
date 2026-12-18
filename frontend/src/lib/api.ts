// The UI backend's API. Its types and calls come from the backend's OpenAPI
// document, ./api/openapi.json, through the types generated from it in
// ./api/schema.d.ts: this file declares none of its own. Without a session
// the backend redirects to the identity provider; the app follows by
// sending the browser to sign in.

import createClient from "openapi-fetch";
import type { components, paths } from "./api/schema";

type Schemas = components["schemas"];

export type Me = Schemas["Me"];
export type Catalog = Schemas["Catalog"];
export type TemplateStatus = Schemas["TemplateStatus"];
export type Instances = Schemas["Instances"];
export type Instance = Schemas["Instance"];
export type InstanceState = Schemas["InstanceState"];
export type Dependency = Schemas["Dependency"];
export type Workload = Schemas["Workload"];
export type Health = Schemas["Health"];
/** A message of the websocket, told apart by its `type`. */
type Update = Schemas["Update"];

const client = createClient<paths>();

/** Sends the browser to sign in, then back to this page. */
function signIn(): void {
  const back = location.pathname + location.search;
  location.assign(`/auth/login?return=${encodeURIComponent(back)}`);
}

/** Signs in again when the session ended: the answer was the redirect to
 * the identity provider. */
function signedOut(response: Response): boolean {
  if (response.type !== "opaqueredirect") return false;
  signIn();
  return true;
}

/** The signed-in person; signs in again when the session ended. */
export async function me(): Promise<Me> {
  const { data, response } = await client.GET("/api/me", {
    redirect: "manual",
    headers: { accept: "application/json" },
  });
  if (signedOut(response)) return new Promise(() => {});
  if (!response.ok || !data) {
    throw new Error(`/api/me answered ${response.status}`);
  }
  return data;
}

/**
 * One key of a Secret, read from the API server with the person's own
 * token. Rejects with the API server's message when they may not.
 */
export async function revealSecret(
  namespace: string,
  name: string,
  key: string,
): Promise<string> {
  const { data, error, response } = await client.GET("/api/secret", {
    params: { query: { namespace, name, key } },
    parseAs: "text",
    redirect: "manual",
    cache: "no-store",
  });
  if (signedOut(response)) return new Promise(() => {});
  if (!response.ok) {
    const message = typeof error === "string" ? error : "";
    throw new Error(message || `/api/secret answered ${response.status}`);
  }
  // An empty value comes without a body.
  return data ?? "";
}

/** The websocket's close code for an ended session. */
const SESSION_ENDED = 4401;

/**
 * Follows the catalog and, with a namespace, its instances over the
 * websocket: each handler gets its data on connecting and after every
 * change. Reconnects with backoff, and signs in again when the session
 * ended. Returns the function that stops following.
 */
export function watch(handlers: {
  onCatalog?: (catalog: Catalog) => void;
  /** With `onInstances`, the namespace whose instances to follow. */
  namespace?: string;
  onInstances?: (instances: Instances) => void;
}): () => void {
  let socket: WebSocket | undefined;
  let stopped = false;
  let delay = 500;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const connect = () => {
    const url = new URL("/api/watch", location.href);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    url.search = "";
    if (handlers.namespace) {
      url.searchParams.set("namespace", handlers.namespace);
    }
    socket = new WebSocket(url);
    socket.onopen = () => {
      delay = 500;
    };
    socket.onmessage = (event: MessageEvent<string>) => {
      const message = JSON.parse(event.data) as Update;
      switch (message.type) {
        case "catalog":
          handlers.onCatalog?.(message.catalog);
          break;
        case "instances":
          handlers.onInstances?.(message.instances);
          break;
      }
    };
    socket.onclose = (event) => {
      if (stopped) return;
      if (event.code === SESSION_ENDED) {
        signIn();
        return;
      }
      // A refused handshake may mean the session ended: me() signs in again
      // then; otherwise retry.
      void me().then(() => {
        // Stopped while the session was checked: stay closed.
        if (stopped) return;
        timer = setTimeout(connect, delay);
        delay = Math.min(delay * 2, 10_000);
      });
    };
  };

  connect();
  return () => {
    stopped = true;
    clearTimeout(timer);
    socket?.close();
  };
}
