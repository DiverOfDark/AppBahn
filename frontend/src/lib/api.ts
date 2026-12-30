// The UI backend's API. Its types and calls come from the backend's OpenAPI
// document, ./api/openapi.json, through the types generated from it in
// ./api/schema.d.ts: this file declares none of its own. Without a session
// the backend redirects to the identity provider; the app follows by
// sending the browser to sign in.

import createClient from "openapi-fetch";
import type { components, paths } from "./api/schema";
import { projects as known } from "./projects.svelte";
import { templates } from "./templates.svelte";

type Schemas = components["schemas"];

export type Me = Schemas["Me"];
export type Catalog = Schemas["Catalog"];
export type CatalogEntry = Schemas["CatalogEntry"];
export type TemplateStatus = Schemas["TemplateStatus"];
export type Instances = Schemas["Instances"];
export type Instance = Schemas["Instance"];
export type GraphNode = Schemas["CanvasNode"];
export type GraphEdge = Schemas["CanvasEdge"];
export type InstanceState = Schemas["InstanceState"];
export type Dependency = Schemas["Dependency"];
export type Output = Schemas["Output"];
export type Workload = Schemas["Workload"];
export type Health = Schemas["Health"];
export type Form = Schemas["Form"];
export type Changed = Schemas["Changed"];
export type InstanceChange = Schemas["InstanceChange"];
export type Refusal = Schemas["Refusal"];
export type NewInstance = Schemas["NewInstance"];
export type Choices = Schemas["Choices"];
export type Panel = Schemas["Panel"];
export type ObjectManifest = Schemas["ObjectManifest"];
/** An instance's panel, with the instance it is of. */
export type PanelUpdate = Schemas["PanelUpdate"];
export type Search = Schemas["Search"];
export type Projects = Schemas["Projects"];
export type Project = Schemas["Project"];
export type Environment = Schemas["Environment"];
export type OrphanedEnvironment = Schemas["OrphanedEnvironment"];
export type Quotas = Schemas["Quotas"];
export type NodePosition = Schemas["NodePosition"];
export type EnvironmentDiff = Schemas["EnvironmentDiff"];
export type InstanceDiff = Schemas["InstanceDiff"];
export type Filler = Schemas["Filler"];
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

/** The data of an answer of the backend at `path`. Never settles while
 * the browser goes to sign in again, after the session ended; without
 * data, rejects with the backend's message, or else with the status. */
function answered<T>(
  path: string,
  { data, error, response }: { data?: T; error?: unknown; response: Response },
): Promise<NonNullable<T>> {
  if (signedOut(response)) return new Promise(() => {});
  if (!response.ok || !data) {
    const message = typeof error === "string" ? error : "";
    const status = `${path} answered ${response.status}`;
    return Promise.reject(new Error(message || status));
  }
  return Promise.resolve(data);
}

/** The signed-in person; signs in again when the session ended. */
export async function me(): Promise<Me> {
  const { data, response } = await client.GET("/api/me", {
    redirect: "manual",
    headers: { accept: "application/json" },
  });
  return answered("/api/me", { data, response });
}

/** The templates and instances the command palette may find for the
 * person; signs in again when the session ended. */
export async function search(): Promise<Search> {
  const { data, response } = await client.GET("/api/search", {
    redirect: "manual",
    headers: { accept: "application/json" },
  });
  return answered("/api/search", { data, response });
}

/** The projects the person may read, with their environments; signs in
 * again when the session ended. */
export async function projects(): Promise<Projects> {
  const { data, response } = await client.GET("/api/projects", {
    redirect: "manual",
    headers: { accept: "application/json" },
  });
  const answer = await answered("/api/projects", { data, response });
  known.list = answer.projects;
  return answer;
}

/** Deletes the namespace of an orphaned environment as the person, as
 * `kubectl delete namespace` does. Resolves to the API server's refusal,
 * if any. */
export async function deleteEnvironment(
  namespace: string,
): Promise<Refusal | undefined> {
  const { error, response } = await client.DELETE("/api/environments", {
    params: { query: { namespace } },
    redirect: "manual",
  });
  if (signedOut(response)) return new Promise(() => {});
  return response.ok ? undefined : error;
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

/**
 * One object as the API server holds it now, read with the person's own
 * token: its live manifest and, for one AppBahn applied, what it applied.
 * Rejects with the API server's message when they may not read it.
 */
export async function readObject(
  namespace: string,
  group: string,
  kind: string,
  name: string,
): Promise<ObjectManifest> {
  const answer = await client.GET("/api/object", {
    params: { query: { namespace, group, kind, name } },
    redirect: "manual",
    cache: "no-store",
  });
  return answered("/api/object", answer);
}

/** A template's form, for a new instance in `namespace`, or for the
 * instance `instance` there. Rejects with the backend's message when there
 * is none the person may see. */
export async function form(
  template: string,
  namespace: string,
  instance?: string,
): Promise<Form> {
  const answer = await client.GET("/api/templates/{name}/form", {
    params: {
      path: { name: template },
      query: instance ? { namespace, instance } : { namespace },
    },
    redirect: "manual",
  });
  return answered("the form", answer);
}

/** Creates an instance as the person: `object` as `kubectl create -f`
 * sends it. Resolves to the instance, or to the API server's refusal with
 * the fields it names. */
export async function createInstance(
  object: NewInstance,
): Promise<{ created?: Changed; refusal?: Refusal }> {
  const { data, error, response } = await client.POST("/api/instances", {
    body: object,
    redirect: "manual",
  });
  if (signedOut(response)) return new Promise(() => {});
  if (data) return { created: data };
  return { refusal: error };
}

/** Changes an instance's parameters as the person: `change` as
 * `kubectl patch --type merge` sends it. Resolves to the instance, or to
 * the API server's refusal with the fields it names. */
export async function changeInstance(
  change: InstanceChange,
): Promise<{ changed?: Changed; refusal?: Refusal }> {
  const { data, error, response } = await client.PATCH("/api/instances", {
    body: change,
    redirect: "manual",
  });
  if (signedOut(response)) return new Promise(() => {});
  if (data) return { changed: data };
  return { refusal: error };
}

/** Deletes an instance as the person, as `kubectl delete` does. Resolves
 * to the API server's refusal, if any. */
export async function deleteInstance(
  namespace: string,
  crd: string,
  name: string,
): Promise<Refusal | undefined> {
  const { error, response } = await client.DELETE("/api/instances", {
    params: { query: { namespace, crd, name } },
    redirect: "manual",
  });
  if (signedOut(response)) return new Promise(() => {});
  return response.ok ? undefined : error;
}

/** How the environment of `namespace` differs from the one of `other`, or
 * without it from the next of its project. Rejects with the backend's
 * message when no project the person may read has both. */
export async function environmentDiff(
  namespace: string,
  other?: string,
): Promise<EnvironmentDiff> {
  const answer = await client.GET("/api/diff", {
    params: { query: other ? { namespace, with: other } : { namespace } },
    redirect: "manual",
  });
  return answered("/api/diff", answer);
}

/** Saves where the person placed nodes of a namespace's canvas, as them:
 * the namespace's layout ConfigMap, patched. Resolves to the API server's
 * refusal, if any. */
export async function saveLayout(
  namespace: string,
  positions: Record<string, NodePosition>,
): Promise<Refusal | undefined> {
  const { error, response } = await client.PUT("/api/layout", {
    body: { namespace, positions },
    redirect: "manual",
  });
  if (signedOut(response)) return new Promise(() => {});
  return response.ok ? undefined : error;
}

/**
 * Reads a container's logs from the API server with the person's own
 * token: its last thousand lines and, with `follow`, each new one, passing
 * each piece of text to `onText` as it comes, until `signal` aborts or the
 * stream ends. Rejects with the API server's message when they may not.
 */
export async function readLogs(
  query: {
    namespace: string;
    pod: string;
    container?: string;
    follow: boolean;
  },
  onText: (text: string) => void,
  signal: AbortSignal,
): Promise<void> {
  const answer = await client.GET("/api/logs", {
    params: { query },
    parseAs: "stream",
    redirect: "manual",
    cache: "no-store",
    signal,
  });
  const data = await answered("/api/logs", answer);
  const reader = data.pipeThrough(new TextDecoderStream()).getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    onText(value);
  }
}

/** The websocket's close code for an ended session. */
const SESSION_ENDED = 4401;

/**
 * Follows the catalog and the projects, with a namespace its instances,
 * with an instance its resource panel, and with `diff` the namespace's diff
 * with another environment, over the websocket: each handler
 * gets its data on connecting and after every change. Reconnects with backoff, and
 * signs in again when the session ended. Returns the function that stops
 * following.
 */
export function watch(handlers: {
  onCatalog?: (catalog: Catalog) => void;
  /** With `onInstances`, the namespace whose instances to follow. */
  namespace?: string;
  /** `partial` with only the namespace's own instances, which a new
   * connection sends first: the complete list follows. */
  onInstances?: (instances: Instances, partial: boolean) => void;
  /** With a namespace and `onPanel`, the instance whose panel to follow:
   * its kind's CRD name and its name. */
  instance?: { kind: string; name: string };
  onPanel?: (update: PanelUpdate) => void;
  /** With a namespace and `onDiff`, the namespace of the environment whose
   * diff with it to follow; empty for the next of its project. */
  diff?: string;
  onDiff?: (diff: EnvironmentDiff) => void;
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
      if (handlers.instance) {
        url.searchParams.set("kind", handlers.instance.kind);
        url.searchParams.set("name", handlers.instance.name);
      }
      if (handlers.diff !== undefined) {
        url.searchParams.set("diff", handlers.diff);
      }
    }
    socket = new WebSocket(url);
    socket.onopen = () => {
      delay = 500;
    };
    socket.onmessage = (event: MessageEvent<string>) => {
      const message = JSON.parse(event.data) as Update;
      switch (message.type) {
        case "catalog":
          templates.catalog = message.catalog;
          handlers.onCatalog?.(message.catalog);
          break;
        case "projects":
          known.list = message.projects.projects;
          break;
        case "instances":
          handlers.onInstances?.(message.instances, message.partial);
          break;
        case "panel":
          handlers.onPanel?.(message);
          break;
        case "diff":
          handlers.onDiff?.(message.diff);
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
