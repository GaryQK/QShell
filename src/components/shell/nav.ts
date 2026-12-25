import { Boxes, CloudCog, FolderOpen, Gauge, SquareTerminal } from "@lucide/vue";
import type { Component } from "vue";
import type { ViewId } from "@/stores/ui";

export const navItems: { id: ViewId; icon: Component }[] = [
  { id: "terminal", icon: SquareTerminal },
  { id: "files", icon: FolderOpen },
  { id: "ops", icon: Gauge },
  { id: "docker", icon: Boxes },
  { id: "sync", icon: CloudCog },
];
