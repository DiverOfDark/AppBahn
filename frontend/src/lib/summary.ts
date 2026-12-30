// What a Kubernetes object of a built-in kind says about itself, for
// people who would rather not read its manifest: a few facts and tables,
// from the live object alone. Plain functions, so their tests run in
// Node.
import { isObject } from "./form.ts";

/** One fact of an object: what it is called and what it says. */
type Fact = { label: string; value: string; mono?: boolean };

/** A table of an object: its parts, such as a pod's containers. */
type FactTable = {
  title: string;
  columns: string[];
  /** Which columns hold names, images and the like, set in mono. */
  mono: boolean[];
  rows: string[][];
};

/** An object's summary. */
export type Summary = { facts: Fact[]; tables: FactTable[] };

type Json = Record<string, unknown>;

/** The object at `path` of `value`, or an empty one. */
function at(value: unknown, ...path: string[]): Json {
  let v = value;
  for (const key of path) v = isObject(v) ? v[key] : undefined;
  return isObject(v) ? v : {};
}

/** The list at `key` of `value`, its objects alone. */
function list(value: unknown, key: string): Json[] {
  const v = isObject(value) ? value[key] : undefined;
  return Array.isArray(v) ? v.filter(isObject) : [];
}

/** The strings of the list at `key` of `value`. */
function strings(value: unknown, key: string): string[] {
  const v = isObject(value) ? value[key] : undefined;
  return Array.isArray(v) ? v.filter((s) => typeof s === "string") : [];
}

/** A scalar as text; "" for anything else. */
function text(v: unknown): string {
  return typeof v === "string" ||
    typeof v === "number" ||
    typeof v === "boolean"
    ? String(v)
    : "";
}

const number = (v: unknown): number => (typeof v === "number" ? v : 0);

/** Labels as `key=value`, in the order given. */
function pairs(v: unknown): string {
  return Object.entries(isObject(v) ? v : {})
    .map(([k, value]) => `${k}=${text(value)}`)
    .join(", ");
}

/** The facts whose value is not empty. */
function said(...facts: (Fact | [string, string] | [string, string, true])[]) {
  return facts
    .map((f): Fact =>
      Array.isArray(f) ? { label: f[0], value: f[1], mono: f[2] } : f,
    )
    .filter((f) => f.value !== "");
}

/** A table, when it has rows. */
function table(
  title: string,
  columns: [string, boolean?][],
  rows: string[][],
): FactTable[] {
  if (rows.length === 0) return [];
  return [
    {
      title,
      columns: columns.map(([name]) => name),
      mono: columns.map(([, mono]) => mono === true),
      rows: rows.map((r) => r.map((cell) => cell || "–")),
    },
  ];
}

/** What a container asks for and may use at most: `cpu 100m, memory
 * 64Mi`. */
function amounts(v: unknown): string {
  return Object.entries(isObject(v) ? v : {})
    .map(([k, value]) => `${k} ${text(value)}`)
    .join(", ");
}

/** The containers of a pod template or a pod, each with its image, ports
 * and what it requests and is limited to. */
function containers(spec: Json): FactTable[] {
  const row = (c: Json, init: boolean) => [
    `${text(c.name)}${init ? " (init)" : ""}`,
    text(c.image),
    list(c, "ports")
      .map((p) => {
        const protocol = text(p.protocol);
        return `${text(p.containerPort)}${protocol && protocol !== "TCP" ? `/${protocol}` : ""}`;
      })
      .join(", "),
    amounts(at(c, "resources").requests),
    amounts(at(c, "resources").limits),
  ];
  return table(
    "Containers",
    [
      ["Name", true],
      ["Image", true],
      ["Ports", true],
      ["Requests"],
      ["Limits"],
    ],
    [
      ...list(spec, "initContainers").map((c) => row(c, true)),
      ...list(spec, "containers").map((c) => row(c, false)),
    ],
  );
}

/** An object's conditions: each with whether it holds, and why. */
function conditions(status: Json): FactTable[] {
  return table(
    "Conditions",
    [["Type"], ["Status"], ["Reason"], ["Message"]],
    list(status, "conditions").map((c) => [
      text(c.type),
      text(c.status),
      text(c.reason),
      text(c.message),
    ]),
  );
}

/** How a selector reads: its labels, then its expressions. */
function selector(v: unknown): string {
  if (!isObject(v)) return "";
  if (!("matchLabels" in v) && !("matchExpressions" in v)) return pairs(v);
  const expressions = list(v, "matchExpressions").map(
    (e) =>
      `${text(e.key)} ${text(e.operator)}${strings(e, "values").length > 0 ? ` (${strings(e, "values").join(", ")})` : ""}`,
  );
  return [pairs(v.matchLabels), ...expressions].filter(Boolean).join(", ");
}

/** `ready` of `wanted`, as "3 of 3 ready". */
const ready = (have: unknown, wanted: unknown) =>
  `${number(have)} of ${number(wanted)} ready`;

/** How a Deployment, or a DaemonSet or StatefulSet, replaces its pods. */
function strategy(v: Json): string {
  const type = text(v.type);
  const rolling = at(v, "rollingUpdate");
  const parts = [
    text(rolling.maxSurge) && `surge ${text(rolling.maxSurge)}`,
    text(rolling.maxUnavailable) &&
      `unavailable ${text(rolling.maxUnavailable)}`,
    text(rolling.partition) && `partition ${text(rolling.partition)}`,
  ].filter(Boolean);
  return parts.length > 0 ? `${type}: ${parts.join(", ")}` : type;
}

/** What a container of a pod is doing. */
function containerState(status: Json): string {
  const state = at(status, "state");
  if (isObject(state.running)) return "Running";
  if (isObject(state.waiting)) {
    return `Waiting${text(state.waiting.reason) ? `: ${text(state.waiting.reason)}` : ""}`;
  }
  if (isObject(state.terminated)) {
    const t = state.terminated;
    return `Terminated: ${text(t.reason) || "exited"}, exit code ${text(t.exitCode)}`;
  }
  return "";
}

/** Where a pod's volume comes from. */
function volumeSource(v: Json): string {
  if (isObject(v.persistentVolumeClaim)) {
    return `PersistentVolumeClaim ${text(v.persistentVolumeClaim.claimName)}`;
  }
  if (isObject(v.configMap)) return `ConfigMap ${text(v.configMap.name)}`;
  if (isObject(v.secret)) return `Secret ${text(v.secret.secretName)}`;
  if (isObject(v.emptyDir)) {
    return text(v.emptyDir.medium) === "Memory"
      ? "Empty directory, in memory"
      : "Empty directory";
  }
  if (isObject(v.projected)) return "Projected";
  if (isObject(v.hostPath)) return `Host path ${text(v.hostPath.path)}`;
  return Object.keys(v).find((k) => k !== "name") ?? "";
}

const kinds: Record<string, (o: Json) => Summary> = {
  "apps/Deployment": (o) => {
    const [spec, status] = [at(o, "spec"), at(o, "status")];
    return {
      facts: said(
        ["Replicas", ready(status.readyReplicas, spec.replicas ?? 1)],
        ["Up to date", text(status.updatedReplicas ?? 0)],
        ["Available", text(status.availableReplicas ?? 0)],
        ["Strategy", strategy(at(spec, "strategy"))],
        ["Selector", selector(spec.selector), true],
        ["Paused", spec.paused === true ? "Yes" : ""],
      ),
      tables: [
        ...containers(at(spec, "template", "spec")),
        ...conditions(status),
      ],
    };
  },
  "apps/StatefulSet": (o) => {
    const [spec, status] = [at(o, "spec"), at(o, "status")];
    return {
      facts: said(
        ["Replicas", ready(status.readyReplicas, spec.replicas ?? 1)],
        ["Up to date", text(status.updatedReplicas ?? 0)],
        ["Service", text(spec.serviceName), true],
        ["Update strategy", strategy(at(spec, "updateStrategy"))],
        ["Pod management", text(spec.podManagementPolicy)],
        ["Selector", selector(spec.selector), true],
      ),
      tables: [
        ...containers(at(spec, "template", "spec")),
        ...table(
          "Volume claims",
          [["Name", true], ["Size"], ["Access modes"], ["Storage class", true]],
          list(spec, "volumeClaimTemplates").map((c) => [
            text(at(c, "metadata").name),
            text(at(c, "spec", "resources", "requests").storage),
            strings(at(c, "spec"), "accessModes").join(", "),
            text(at(c, "spec").storageClassName),
          ]),
        ),
        ...conditions(status),
      ],
    };
  },
  "apps/DaemonSet": (o) => {
    const [spec, status] = [at(o, "spec"), at(o, "status")];
    return {
      facts: said(
        ["Pods", ready(status.numberReady, status.desiredNumberScheduled)],
        ["Up to date", text(status.updatedNumberScheduled ?? 0)],
        ["Available", text(status.numberAvailable ?? 0)],
        ["Update strategy", strategy(at(spec, "updateStrategy"))],
        ["Selector", selector(spec.selector), true],
        [
          "Node selector",
          pairs(at(spec, "template", "spec").nodeSelector),
          true,
        ],
      ),
      tables: [
        ...containers(at(spec, "template", "spec")),
        ...conditions(status),
      ],
    };
  },
  "apps/ReplicaSet": (o) => {
    const [spec, status] = [at(o, "spec"), at(o, "status")];
    const owner = list(at(o, "metadata"), "ownerReferences")[0];
    return {
      facts: said(
        ["Replicas", ready(status.readyReplicas, spec.replicas ?? 1)],
        ["Available", text(status.availableReplicas ?? 0)],
        [
          "Owned by",
          owner ? `${text(owner.kind)} ${text(owner.name)}` : "",
          true,
        ],
        ["Selector", selector(spec.selector), true],
      ),
      tables: [
        ...containers(at(spec, "template", "spec")),
        ...conditions(status),
      ],
    };
  },
  "/Pod": (o) => {
    const [spec, status] = [at(o, "spec"), at(o, "status")];
    const states = [
      ...list(status, "initContainerStatuses"),
      ...list(status, "containerStatuses"),
    ];
    const restarts = states.reduce((n, s) => n + number(s.restartCount), 0);
    return {
      facts: said(
        ["Phase", text(status.phase)],
        [
          "Why",
          [text(status.reason), text(status.message)]
            .filter(Boolean)
            .join(": "),
        ],
        ["Restarts", states.length > 0 ? String(restarts) : ""],
        ["Node", text(spec.nodeName), true],
        ["Pod IP", text(status.podIP), true],
        ["Service account", text(spec.serviceAccountName), true],
        ["Quality of service", text(status.qosClass)],
      ),
      tables: [
        ...table(
          "Containers",
          [["Name", true], ["State"], ["Ready"], ["Restarts"], ["Image", true]],
          states.map((s) => [
            text(s.name),
            containerState(s),
            s.ready === true ? "Yes" : "No",
            text(s.restartCount ?? 0),
            text(s.image),
          ]),
        ),
        ...(states.length === 0 ? containers(spec) : []),
        ...table(
          "Volumes",
          [["Name", true], ["From"]],
          list(spec, "volumes").map((v) => [text(v.name), volumeSource(v)]),
        ),
        ...conditions(status),
      ],
    };
  },
  "/Service": (o) => {
    const [spec, status] = [at(o, "spec"), at(o, "status")];
    const balancer = list(at(status, "loadBalancer"), "ingress")
      .map((i) => text(i.ip) || text(i.hostname))
      .join(", ");
    return {
      facts: said(
        ["Type", text(spec.type)],
        [
          "Cluster IP",
          strings(spec, "clusterIPs").join(", ") || text(spec.clusterIP),
          true,
        ],
        ["External name", text(spec.externalName), true],
        ["External IPs", strings(spec, "externalIPs").join(", "), true],
        ["Load balancer", balancer, true],
        ["Selector", pairs(spec.selector), true],
        [
          "Session affinity",
          text(spec.sessionAffinity) === "None"
            ? ""
            : text(spec.sessionAffinity),
        ],
      ),
      tables: table(
        "Ports",
        [
          ["Name", true],
          ["Port", true],
          ["Target", true],
          ["Protocol"],
          ["Node port", true],
        ],
        list(spec, "ports").map((p) => [
          text(p.name),
          text(p.port),
          text(p.targetPort),
          text(p.protocol),
          text(p.nodePort),
        ]),
      ),
    };
  },
  "networking.k8s.io/Ingress": (o) => {
    const [spec, status] = [at(o, "spec"), at(o, "status")];
    const backend = (b: Json) => {
      const service = at(b, "service");
      const port = at(service, "port");
      return text(service.name)
        ? `${text(service.name)}:${text(port.number) || text(port.name)}`
        : text(at(b, "resource").name);
    };
    return {
      facts: said(
        ["Class", text(spec.ingressClassName), true],
        [
          "Address",
          list(at(status, "loadBalancer"), "ingress")
            .map((i) => text(i.ip) || text(i.hostname))
            .join(", "),
          true,
        ],
        ["Default backend", backend(at(spec, "defaultBackend")), true],
      ),
      tables: [
        ...table(
          "Rules",
          [["Host", true], ["Path", true], ["Path type"], ["Backend", true]],
          list(spec, "rules").flatMap((r) =>
            list(at(r, "http"), "paths").map((p) => [
              text(r.host) || "*",
              text(p.path) || "/",
              text(p.pathType),
              backend(at(p, "backend")),
            ]),
          ),
        ),
        ...table(
          "TLS",
          [
            ["Hosts", true],
            ["Secret", true],
          ],
          list(spec, "tls").map((t) => [
            strings(t, "hosts").join(", "),
            text(t.secretName),
          ]),
        ),
      ],
    };
  },
  "/PersistentVolumeClaim": (o) => {
    const [spec, status] = [at(o, "spec"), at(o, "status")];
    return {
      facts: said(
        ["Status", text(status.phase)],
        ["Capacity", text(at(status, "capacity").storage)],
        ["Requested", text(at(spec, "resources", "requests").storage)],
        ["Access modes", strings(spec, "accessModes").join(", ")],
        ["Storage class", text(spec.storageClassName), true],
        ["Volume", text(spec.volumeName), true],
        ["Volume mode", text(spec.volumeMode)],
      ),
      tables: conditions(status),
    };
  },
  "/ConfigMap": (o) => {
    const data = at(o, "data");
    const size = (value: unknown) => {
      const s = text(value);
      const lines = s === "" ? 0 : s.replace(/\n$/, "").split("\n").length;
      return `${lines} ${lines === 1 ? "line" : "lines"}, ${s.length} ${s.length === 1 ? "character" : "characters"}`;
    };
    return {
      facts: said(
        [
          "Keys",
          String(
            Object.keys(data).length + Object.keys(at(o, "binaryData")).length,
          ),
        ],
        ["Immutable", o.immutable === true ? "Yes" : ""],
      ),
      tables: table(
        "Keys",
        [["Key", true], ["Value"]],
        [
          ...Object.entries(data).map(([k, v]) => [k, size(v)]),
          ...Object.keys(at(o, "binaryData")).map((k) => [k, "binary"]),
        ],
      ),
    };
  },
  "/Secret": (o) => {
    const keys = Object.keys(at(o, "data"));
    return {
      facts: said(
        ["Type", text(o.type), true],
        ["Keys", String(keys.length)],
        ["Immutable", o.immutable === true ? "Yes" : ""],
      ),
      // Its values stay hidden, here as in its manifest.
      tables: table(
        "Keys",
        [["Key", true], ["Value"]],
        keys.map((k) => [k, "hidden"]),
      ),
    };
  },
  "batch/Job": (o) => {
    const [spec, status] = [at(o, "spec"), at(o, "status")];
    return {
      facts: said(
        [
          "Completions",
          // A work queue's Job sets no target: it is done when a pod is.
          typeof spec.completions === "number"
            ? `${number(status.succeeded)} of ${spec.completions} succeeded`
            : `${number(status.succeeded)} succeeded`,
        ],
        ["Active", text(status.active ?? 0)],
        ["Failed", text(status.failed ?? 0)],
        ["Parallelism", text(spec.parallelism)],
        ["Retries allowed", text(spec.backoffLimit)],
        ["Started", text(status.startTime), true],
        ["Completed", text(status.completionTime), true],
      ),
      tables: [
        ...containers(at(spec, "template", "spec")),
        ...conditions(status),
      ],
    };
  },
  "batch/CronJob": (o) => {
    const [spec, status] = [at(o, "spec"), at(o, "status")];
    return {
      facts: said(
        ["Schedule", text(spec.schedule), true],
        ["Time zone", text(spec.timeZone)],
        ["Suspended", spec.suspend === true ? "Yes" : "No"],
        ["Concurrency", text(spec.concurrencyPolicy)],
        ["Last scheduled", text(status.lastScheduleTime), true],
        ["Last succeeded", text(status.lastSuccessfulTime), true],
        ["Running now", String(list(status, "active").length)],
        [
          "Jobs kept",
          `${text(spec.successfulJobsHistoryLimit ?? 3)} succeeded, ${text(spec.failedJobsHistoryLimit ?? 1)} failed`,
        ],
      ),
      tables: containers(at(spec, "jobTemplate", "spec", "template", "spec")),
    };
  },
};

/** Whether an object of `kind` in the API group `group` has a summary. */
export function summarized(group: string, kind: string): boolean {
  return Object.hasOwn(kinds, `${group}/${kind}`);
}

/** The summary of the live object `live` of `kind` in the API group
 * `group`; none for a kind without one. */
export function summarize(
  group: string,
  kind: string,
  live: unknown,
): Summary | undefined {
  return summarized(group, kind) && isObject(live)
    ? kinds[`${group}/${kind}`](live)
    : undefined;
}
