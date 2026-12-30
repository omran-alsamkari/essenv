// The app's modules, grouped as they appear in the sidebar.
// Each one has its notes in docs/modules.
// Icons: official brand icons from react-icons; lucide only where no official icon exists.
import type { ComponentType } from "react";
import { Gauge, Layers, TextSearch, Zap } from "lucide-react";
import { FaJava } from "react-icons/fa";
import {
  SiAndroid,
  SiApache,
  SiFlutter,
  SiGo,
  SiGradle,
  SiKotlin,
  SiLinux,
  SiMariadb,
  SiMeilisearch,
  SiMinio,
  SiMongodb,
  SiMysql,
  SiNginx,
  SiNodedotjs,
  SiPhp,
  SiPostgresql,
  SiPython,
  SiRedis,
  SiRustfs,
  SiRust,
} from "react-icons/si";

export type ModuleIcon = ComponentType<{ className?: string }>;

/**
 * - `service`: a background process with stop / restart / start buttons
 * - `runtime`: an installed language or tool, no buttons
 * - `group`: starts several services together, no buttons
 */
export type ModuleKind = "service" | "runtime" | "group";

export type Module = { id: string; name: string; icon: ModuleIcon; kind: ModuleKind };

export type ModuleGroup = { title: string; modules: Module[] };

const service = (id: string, name: string, icon: ModuleIcon): Module => ({ id, name, icon, kind: "service" });
const runtime = (id: string, name: string, icon: ModuleIcon): Module => ({ id, name, icon, kind: "runtime" });

export const GROUPS: ModuleGroup[] = [
  { title: "Console", modules: [{ id: "groups", name: "Groups", icon: Layers, kind: "group" }] },
  { title: "Environment", modules: [runtime("wsl", "WSL", SiLinux)] },
  {
    title: "Language & Runtime",
    modules: [
      runtime("android", "Android SDK", SiAndroid),
      runtime("flutter", "Flutter", SiFlutter),
      runtime("go", "Go", SiGo),
      runtime("gradle", "Gradle", SiGradle),
      runtime("java", "Java", FaJava),
      runtime("kotlin", "Kotlin", SiKotlin),
      runtime("node", "Node.js", SiNodedotjs),
      runtime("php", "PHP", SiPhp),
      runtime("python", "Python", SiPython),
      runtime("rust", "Rust", SiRust),
    ],
  },
  {
    title: "Web Server",
    modules: [
      service("apache", "Apache", SiApache),
      service("frankenphp", "FrankenPHP", Zap),
      service("nginx", "Nginx", SiNginx),
      service("openlitespeed", "OpenLiteSpeed", Gauge),
    ],
  },
  {
    title: "Database Server",
    modules: [
      service("mariadb", "MariaDB", SiMariadb),
      service("mongodb", "MongoDB", SiMongodb),
      service("mysql", "MySQL", SiMysql),
      service("postgresql", "PostgreSQL", SiPostgresql),
    ],
  },
  { title: "Cache", modules: [service("redis", "Redis", SiRedis)] },
  {
    title: "Search Engine",
    modules: [service("meilisearch", "Meilisearch", SiMeilisearch), service("typesense", "Typesense", TextSearch)],
  },
  { title: "Object Storage", modules: [service("minio", "MinIO", SiMinio), service("rustfs", "RustFS", SiRustfs)] },
];

export const ALL_MODULES = GROUPS.flatMap((g) => g.modules);

export const findModule = (id: string) => ALL_MODULES.find((x) => x.id === id);

