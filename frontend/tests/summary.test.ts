// The summary of a built-in Kubernetes object: its facts and tables from
// the live object. Run with `node --test frontend/tests/`.
import assert from "node:assert/strict";
import { test } from "node:test";
import { summarize, summarized, type Summary } from "../src/lib/summary.ts";

const facts = (s: Summary | undefined) =>
  Object.fromEntries((s?.facts ?? []).map((f) => [f.label, f.value]));
const table = (s: Summary | undefined, title: string) =>
  s?.tables.find((t) => t.title === title);

const template = {
  spec: {
    initContainers: [{ name: "migrate", image: "ghcr.io/acme/web:1.2" }],
    containers: [
      {
        name: "app",
        image: "ghcr.io/acme/web:1.2",
        ports: [
          { containerPort: 8080 },
          { containerPort: 53, protocol: "UDP" },
        ],
        resources: {
          requests: { cpu: "100m", memory: "64Mi" },
          limits: { memory: "256Mi" },
        },
      },
    ],
  },
};

test("a Deployment says its replicas, its strategy and its containers", () => {
  const s = summarize("apps", "Deployment", {
    spec: {
      replicas: 3,
      selector: { matchLabels: { app: "web" } },
      strategy: {
        type: "RollingUpdate",
        rollingUpdate: { maxSurge: "25%", maxUnavailable: 0 },
      },
      template,
    },
    status: {
      readyReplicas: 2,
      updatedReplicas: 3,
      availableReplicas: 2,
      conditions: [
        {
          type: "Available",
          status: "True",
          reason: "MinimumReplicasAvailable",
          message: "Deployment has minimum availability.",
        },
      ],
    },
  });
  assert.deepEqual(facts(s), {
    Replicas: "2 of 3 ready",
    "Up to date": "3",
    Available: "2",
    Strategy: "RollingUpdate: surge 25%, unavailable 0",
    Selector: "app=web",
  });
  assert.deepEqual(table(s, "Containers"), {
    title: "Containers",
    columns: ["Name", "Image", "Ports", "Requests", "Limits"],
    mono: [true, true, true, false, false],
    rows: [
      ["migrate (init)", "ghcr.io/acme/web:1.2", "–", "–", "–"],
      [
        "app",
        "ghcr.io/acme/web:1.2",
        "8080, 53/UDP",
        "cpu 100m, memory 64Mi",
        "memory 256Mi",
      ],
    ],
  });
  assert.deepEqual(table(s, "Conditions")?.rows, [
    [
      "Available",
      "True",
      "MinimumReplicasAvailable",
      "Deployment has minimum availability.",
    ],
  ]);
  // One that asks for no replica count runs one; Recreate has no numbers.
  assert.deepEqual(
    facts(
      summarize("apps", "Deployment", {
        spec: { strategy: { type: "Recreate" }, paused: true },
      }),
    ),
    {
      Replicas: "0 of 1 ready",
      "Up to date": "0",
      Available: "0",
      Strategy: "Recreate",
      Paused: "Yes",
    },
  );
});

test("a StatefulSet, a DaemonSet and a ReplicaSet say what they run", () => {
  const set = summarize("apps", "StatefulSet", {
    spec: {
      replicas: 2,
      serviceName: "db",
      podManagementPolicy: "OrderedReady",
      updateStrategy: {
        type: "RollingUpdate",
        rollingUpdate: { partition: 1 },
      },
      selector: {
        matchLabels: { app: "db" },
        matchExpressions: [{ key: "tier", operator: "In", values: ["a", "b"] }],
      },
      template,
      volumeClaimTemplates: [
        {
          metadata: { name: "data" },
          spec: {
            accessModes: ["ReadWriteOnce"],
            storageClassName: "ceph-block",
            resources: { requests: { storage: "10Gi" } },
          },
        },
      ],
    },
    status: { readyReplicas: 2, updatedReplicas: 2 },
  });
  assert.deepEqual(facts(set), {
    Replicas: "2 of 2 ready",
    "Up to date": "2",
    Service: "db",
    "Update strategy": "RollingUpdate: partition 1",
    "Pod management": "OrderedReady",
    Selector: "app=db, tier In (a, b)",
  });
  assert.deepEqual(table(set, "Volume claims")?.rows, [
    ["data", "10Gi", "ReadWriteOnce", "ceph-block"],
  ]);

  const daemon = summarize("apps", "DaemonSet", {
    spec: {
      updateStrategy: { type: "OnDelete" },
      template: { spec: { nodeSelector: { "kubernetes.io/os": "linux" } } },
    },
    status: { desiredNumberScheduled: 5, numberReady: 4, numberAvailable: 4 },
  });
  assert.deepEqual(facts(daemon), {
    Pods: "4 of 5 ready",
    "Up to date": "0",
    Available: "4",
    "Update strategy": "OnDelete",
    "Node selector": "kubernetes.io/os=linux",
  });

  const replicas = summarize("apps", "ReplicaSet", {
    metadata: { ownerReferences: [{ kind: "Deployment", name: "web" }] },
    spec: { replicas: 3, selector: { matchLabels: { app: "web" } } },
    status: { readyReplicas: 3, availableReplicas: 3 },
  });
  assert.deepEqual(facts(replicas), {
    Replicas: "3 of 3 ready",
    Available: "3",
    "Owned by": "Deployment web",
    Selector: "app=web",
  });
});

test("a pod says where it runs and what each container is doing", () => {
  const s = summarize("", "Pod", {
    spec: {
      nodeName: "node-1",
      serviceAccountName: "default",
      volumes: [
        { name: "data", persistentVolumeClaim: { claimName: "web-data" } },
        { name: "config", configMap: { name: "web-config" } },
        { name: "key", secret: { secretName: "web-key" } },
        { name: "tmp", emptyDir: { medium: "Memory" } },
        { name: "token", projected: {} },
      ],
      ...template.spec,
    },
    status: {
      phase: "Running",
      podIP: "10.42.0.7",
      qosClass: "Burstable",
      initContainerStatuses: [
        {
          name: "migrate",
          image: "ghcr.io/acme/web:1.2",
          ready: true,
          restartCount: 0,
          state: { terminated: { reason: "Completed", exitCode: 0 } },
        },
      ],
      containerStatuses: [
        {
          name: "app",
          image: "ghcr.io/acme/web:1.2",
          ready: false,
          restartCount: 4,
          state: { waiting: { reason: "CrashLoopBackOff" } },
        },
        {
          name: "side",
          image: "ghcr.io/acme/side:3",
          ready: true,
          restartCount: 1,
          state: { running: { startedAt: "2026-12-24T00:25:02Z" } },
        },
      ],
    },
  });
  assert.deepEqual(facts(s), {
    Phase: "Running",
    Restarts: "5",
    Node: "node-1",
    "Pod IP": "10.42.0.7",
    "Service account": "default",
    "Quality of service": "Burstable",
  });
  assert.deepEqual(table(s, "Containers")?.rows, [
    [
      "migrate",
      "Terminated: Completed, exit code 0",
      "Yes",
      "0",
      "ghcr.io/acme/web:1.2",
    ],
    ["app", "Waiting: CrashLoopBackOff", "No", "4", "ghcr.io/acme/web:1.2"],
    ["side", "Running", "Yes", "1", "ghcr.io/acme/side:3"],
  ]);
  assert.deepEqual(table(s, "Volumes")?.rows, [
    ["data", "PersistentVolumeClaim web-data"],
    ["config", "ConfigMap web-config"],
    ["key", "Secret web-key"],
    ["tmp", "Empty directory, in memory"],
    ["token", "Projected"],
  ]);
  // A pod no node runs yet lists the containers it asks for.
  const waiting = summarize("", "Pod", {
    spec: template.spec,
    status: { phase: "Pending", reason: "Unschedulable", message: "0/3 nodes" },
  });
  assert.equal(facts(waiting).Why, "Unschedulable: 0/3 nodes");
  assert.equal(facts(waiting).Restarts, undefined);
  assert.equal(table(waiting, "Containers")?.columns[1], "Image");
});

test("a Service and an Ingress say where they send traffic", () => {
  const service = summarize("", "Service", {
    spec: {
      type: "LoadBalancer",
      clusterIPs: ["10.43.0.9"],
      selector: { app: "web" },
      sessionAffinity: "None",
      ports: [
        {
          name: "http",
          port: 80,
          targetPort: 8080,
          protocol: "TCP",
          nodePort: 30080,
        },
        { port: 443, targetPort: "https", protocol: "TCP" },
      ],
    },
    status: { loadBalancer: { ingress: [{ ip: "192.0.2.10" }] } },
  });
  assert.deepEqual(facts(service), {
    Type: "LoadBalancer",
    "Cluster IP": "10.43.0.9",
    "Load balancer": "192.0.2.10",
    Selector: "app=web",
  });
  assert.deepEqual(table(service, "Ports")?.rows, [
    ["http", "80", "8080", "TCP", "30080"],
    ["–", "443", "https", "TCP", "–"],
  ]);

  const ingress = summarize("networking.k8s.io", "Ingress", {
    spec: {
      ingressClassName: "traefik",
      tls: [{ hosts: ["web.example.com"], secretName: "web-tls" }],
      rules: [
        {
          host: "web.example.com",
          http: {
            paths: [
              {
                path: "/",
                pathType: "Prefix",
                backend: { service: { name: "web", port: { number: 80 } } },
              },
              {
                path: "/api",
                pathType: "Exact",
                backend: { service: { name: "api", port: { name: "http" } } },
              },
            ],
          },
        },
      ],
    },
    status: { loadBalancer: { ingress: [{ hostname: "lb.example.com" }] } },
  });
  assert.deepEqual(facts(ingress), {
    Class: "traefik",
    Address: "lb.example.com",
  });
  assert.deepEqual(table(ingress, "Rules")?.rows, [
    ["web.example.com", "/", "Prefix", "web:80"],
    ["web.example.com", "/api", "Exact", "api:http"],
  ]);
  assert.deepEqual(table(ingress, "TLS")?.rows, [
    ["web.example.com", "web-tls"],
  ]);
});

test("a claim, a ConfigMap and a Secret say what they hold, never a Secret's values", () => {
  const claim = summarize("", "PersistentVolumeClaim", {
    spec: {
      accessModes: ["ReadWriteOnce"],
      storageClassName: "ceph-block",
      volumeName: "pvc-1",
      volumeMode: "Filesystem",
      resources: { requests: { storage: "10Gi" } },
    },
    status: { phase: "Bound", capacity: { storage: "10Gi" } },
  });
  assert.deepEqual(facts(claim), {
    Status: "Bound",
    Capacity: "10Gi",
    Requested: "10Gi",
    "Access modes": "ReadWriteOnce",
    "Storage class": "ceph-block",
    Volume: "pvc-1",
    "Volume mode": "Filesystem",
  });

  const config = summarize("", "ConfigMap", {
    data: { "app.conf": "a=1\nb=2\n", empty: "" },
    binaryData: { logo: "AAAA" },
    immutable: true,
  });
  assert.deepEqual(facts(config), { Keys: "3", Immutable: "Yes" });
  assert.deepEqual(table(config, "Keys")?.rows, [
    ["app.conf", "2 lines, 8 characters"],
    ["empty", "0 lines, 0 characters"],
    ["logo", "binary"],
  ]);

  const secret = summarize("", "Secret", {
    type: "kubernetes.io/tls",
    data: { "tls.crt": "••••", "tls.key": "••••" },
  });
  assert.deepEqual(facts(secret), { Type: "kubernetes.io/tls", Keys: "2" });
  assert.deepEqual(table(secret, "Keys")?.rows, [
    ["tls.crt", "hidden"],
    ["tls.key", "hidden"],
  ]);
});

test("a Job and a CronJob say how their runs went and when they run", () => {
  const job = summarize("batch", "Job", {
    spec: { completions: 3, parallelism: 2, backoffLimit: 6, template },
    status: {
      succeeded: 1,
      active: 2,
      startTime: "2026-12-24T00:25:02Z",
    },
  });
  assert.deepEqual(facts(job), {
    Completions: "1 of 3 succeeded",
    Active: "2",
    Failed: "0",
    Parallelism: "2",
    "Retries allowed": "6",
    Started: "2026-12-24T00:25:02Z",
  });
  assert.equal(table(job, "Containers")?.rows.length, 2);
  // A work queue's Job has no target to count against.
  assert.equal(
    facts(
      summarize("batch", "Job", {
        spec: { parallelism: 3 },
        status: { succeeded: 3 },
      }),
    ).Completions,
    "3 succeeded",
  );

  const cron = summarize("batch", "CronJob", {
    spec: {
      schedule: "*/5 * * * *",
      timeZone: "Europe/Berlin",
      concurrencyPolicy: "Forbid",
      jobTemplate: { spec: { template } },
    },
    status: {
      lastScheduleTime: "2026-12-24T00:25:00Z",
      active: [{ name: "tick-1" }],
    },
  });
  assert.deepEqual(facts(cron), {
    Schedule: "*/5 * * * *",
    "Time zone": "Europe/Berlin",
    Suspended: "No",
    Concurrency: "Forbid",
    "Last scheduled": "2026-12-24T00:25:00Z",
    "Running now": "1",
    "Jobs kept": "3 succeeded, 1 failed",
  });
  assert.equal(table(cron, "Containers")?.rows.length, 2);
});

test("only the built-in kinds have a summary", () => {
  for (const [group, kind] of [
    ["apps", "Deployment"],
    ["apps", "StatefulSet"],
    ["apps", "DaemonSet"],
    ["apps", "ReplicaSet"],
    ["", "Pod"],
    ["", "Service"],
    ["networking.k8s.io", "Ingress"],
    ["", "PersistentVolumeClaim"],
    ["", "ConfigMap"],
    ["", "Secret"],
    ["batch", "Job"],
    ["batch", "CronJob"],
  ]) {
    assert.equal(summarized(group, kind), true, `${group}/${kind}`);
  }
  // A custom resource, or a kind of that name in another group, has none.
  assert.equal(summarized("postgresql.cnpg.io", "Cluster"), false);
  assert.equal(summarized("example.com", "Service"), false);
  assert.equal(summarize("example.com", "Service", { spec: {} }), undefined);
  assert.equal(summarize("", "Pod", null), undefined);
});
