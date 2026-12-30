// The icon of a Kubernetes kind, in the tree a node unfolds on the canvas:
// one for each kind of the core and the workload groups the tree shows
// most, and one for any other.
import Box from "@lucide/svelte/icons/box";
import Clock from "@lucide/svelte/icons/clock";
import Copy from "@lucide/svelte/icons/copy";
import Database from "@lucide/svelte/icons/database";
import FileText from "@lucide/svelte/icons/file-text";
import Globe from "@lucide/svelte/icons/globe";
import HardDrive from "@lucide/svelte/icons/hard-drive";
import KeyRound from "@lucide/svelte/icons/key-round";
import Layers from "@lucide/svelte/icons/layers";
import Network from "@lucide/svelte/icons/network";
import Play from "@lucide/svelte/icons/play";
import Server from "@lucide/svelte/icons/server";
import Shapes from "@lucide/svelte/icons/shapes";

const icons: Record<string, typeof Box> = {
  Pod: Box,
  Deployment: Layers,
  ReplicaSet: Copy,
  StatefulSet: Database,
  DaemonSet: Server,
  Job: Play,
  CronJob: Clock,
  Service: Network,
  Ingress: Globe,
  ConfigMap: FileText,
  Secret: KeyRound,
  PersistentVolumeClaim: HardDrive,
};

/** The icon of the kind `kind`. */
export function kindIcon(kind: string): typeof Box {
  return icons[kind] ?? Shapes;
}
