import { useCallback, useEffect, useState } from "react";
import { AppSidebar, type ServiceAction } from "@/components/app-sidebar";
import { errorText, useBackendEvents, useOverview } from "@/lib/queries";
import { firstView, useInTray, useKeepsPage } from "@/lib/in-tray";
import { useDataEvents } from "@/lib/refresh";
import { NARROW_QUERY, useMediaQuery } from "@/lib/use-narrow";
import { findModule, GROUPS } from "@/lib/modules";
import { AndroidView } from "@/views/android/android-view";
import { useAndroidStatus } from "@/views/android/status";
import { RustView } from "@/views/rust/rust-view";
import { useRustStatus } from "@/views/rust/status";
import { FlutterView } from "@/views/flutter/flutter-view";
import { GoView } from "@/views/go/go-view";
import { GradleView } from "@/views/gradle/gradle-view";
import { JavaView } from "@/views/java/java-view";
import { KotlinView } from "@/views/kotlin/kotlin-view";
import { NodeView } from "@/views/node/node-view";
import { PhpView } from "@/views/php/php-view";
import { PythonView } from "@/views/python/python-view";
import { NginxView } from "@/views/nginx/nginx-view";
import { ApacheView } from "@/views/apache/apache-view";
import { FrankenPhpView } from "@/views/frankenphp/frankenphp-view";
import { MariaDbView } from "@/views/mariadb/mariadb-view";
import { MySqlView } from "@/views/mysql/mysql-view";
import { PostgreSqlView } from "@/views/postgresql/postgresql-view";
import { MongoDbView } from "@/views/mongodb/mongodb-view";
import { WslView } from "@/views/wsl/wsl-view";
import { OpenLiteSpeedView } from "@/views/openlitespeed/openlitespeed-view";
import { RedisView } from "@/views/redis/redis-view";
import { TypesenseView } from "@/views/typesense/typesense-view";
import { MeilisearchView } from "@/views/meilisearch/meilisearch-view";
import { MINIO, ObjstoreView, RUSTFS } from "@/views/objstore/objstore-view";
import { useWslStatus } from "@/views/wsl/status";
import { useServerAction } from "@/views/server/server-page";
import { isChanging, useServerEvents, useServers } from "@/lib/servers";
import { GroupsView, useGroupEvents } from "@/views/groups/groups-view";
import { SettingsView, useCrashNotice } from "@/views/settings/settings-view";

const first = firstView();

export default function App() {
  useBackendEvents();
  useServerEvents();
  useDataEvents();
  const serverAction = useServerAction();
  // The user's own choice, and a narrow window: a narrow window collapses the sidebar on its own;
  // widening it again restores the user's choice. The toggle works at any width.
  const [userCollapsed, setUserCollapsed] = useState(first.collapsed);
  const narrow = useMediaQuery(NARROW_QUERY);
  const [collapsed, setCollapsed] = useState(narrow || first.collapsed);
  useEffect(() => setCollapsed(narrow || userCollapsed), [narrow, userCollapsed]);
  const [selected, setSelected] = useState(first.page);
  useInTray(selected, userCollapsed);
  useGroupEvents();
  useCrashNotice(useCallback(() => setSelected("settings"), []));
  // Every service in the sidebar is a server Essenv runs.
  const servers = useServers();
  const running = new Set<string>();
  const changing = new Set<string>();
  for (const s of Object.values(servers.data ?? {})) {
    if (s.state === "Running") running.add(s.id);
    if (isChanging(s.state)) changing.add(s.id);
  }
  // How a start or stop went is said here.
  useKeepsPage(changing.size > 0);

  const onAction = (id: string, action: ServiceAction) => serverAction.run(id, findModule(id)?.name ?? id, action);

  // Installed versions and tools come from Rust.
  const overview = useOverview();
  const android = useAndroidStatus();
  const rust = useRustStatus();
  const wsl = useWslStatus();
  const installed = new Set<string>();
  if (overview.data?.installed.Php?.length) installed.add("php");
  if (overview.data?.installed.Node?.length) installed.add("node");
  if (overview.data?.installed.Java?.length) installed.add("java");
  if (overview.data?.installed.Python?.length) installed.add("python");
  if (overview.data?.installed.Kotlin?.length) installed.add("kotlin");
  if (overview.data?.installed.Gradle?.length) installed.add("gradle");
  if (overview.data?.installed.Go?.length) installed.add("go");
  if (overview.data?.installed.Flutter?.length) installed.add("flutter");
  if (overview.data?.installed.Nginx?.length) installed.add("nginx");
  if (overview.data?.installed.Apache?.length) installed.add("apache");
  if (overview.data?.installed.FrankenPHP?.length) installed.add("frankenphp");
  if (overview.data?.installed.OpenLiteSpeed?.length) installed.add("openlitespeed");
  if (overview.data?.installed.MariaDB?.length) installed.add("mariadb");
  if (overview.data?.installed.MySQL?.length) installed.add("mysql");
  if (overview.data?.installed.PostgreSQL?.length) installed.add("postgresql");
  if (overview.data?.installed.MongoDB?.length) installed.add("mongodb");
  if (overview.data?.installed.Redis?.length) installed.add("redis");
  if (overview.data?.installed.Typesense?.length) installed.add("typesense");
  if (overview.data?.installed.Meilisearch?.length) installed.add("meilisearch");
  if (overview.data?.installed.RustFS?.length) installed.add("rustfs");
  if (overview.data?.installed.MinIO?.length) installed.add("minio");
  if (android.data?.installed) installed.add("android");
  if (rust.data?.installed) installed.add("rust");
  if (wsl.data?.installed) installed.add("wsl");

  const mod = findModule(selected);
  const group = GROUPS.find((g) => g.modules.some((x) => x.id === selected));

  return (
    <div className="flex h-screen bg-background text-foreground">
      <AppSidebar
        collapsed={collapsed}
        onToggle={() => {
          const next = !collapsed;
          setCollapsed(next);
          // On a wide window the toggle is the user's lasting choice.
          if (!narrow) setUserCollapsed(next);
        }}
        selected={selected}
        onSelect={setSelected}
        installed={installed}
        running={running}
        changing={changing}
        onAction={onAction}
      />
      <main className="flex min-w-0 flex-1 flex-col">
        <header className="flex h-14 shrink-0 items-center gap-2 border-b px-6">
          {group && <span className="text-sm text-muted-foreground">{group.title} /</span>}
          <h1 className="font-semibold">{mod?.name ?? "Settings"}</h1>
        </header>
        {selected === "groups" ? (
          <GroupsView />
        ) : selected === "settings" ? (
          <SettingsView />
        ) : selected === "android" ? (
          <AndroidView />
        ) : selected === "rust" && overview.data ? (
          <RustView overview={overview.data} />
        ) : selected === "node" && overview.data ? (
          <NodeView overview={overview.data} />
        ) : selected === "java" && overview.data ? (
          <JavaView overview={overview.data} />
        ) : selected === "kotlin" && overview.data ? (
          <KotlinView overview={overview.data} onOpenJava={() => setSelected("java")} />
        ) : selected === "flutter" && overview.data ? (
          <FlutterView
            overview={overview.data}
            onOpenJava={() => setSelected("java")}
            onOpenAndroid={() => setSelected("android")}
          />
        ) : selected === "go" && overview.data ? (
          <GoView overview={overview.data} />
        ) : selected === "gradle" && overview.data ? (
          <GradleView overview={overview.data} onOpenJava={() => setSelected("java")} />
        ) : selected === "php" && overview.data ? (
          <PhpView overview={overview.data} />
        ) : selected === "wsl" ? (
          <WslView />
        ) : selected === "openlitespeed" && overview.data ? (
          <OpenLiteSpeedView overview={overview.data} onOpenWsl={() => setSelected("wsl")} />
        ) : selected === "meilisearch" && overview.data ? (
          <MeilisearchView overview={overview.data} />
        ) : selected === "rustfs" && overview.data ? (
          <ObjstoreView key="rustfs" info={RUSTFS} overview={overview.data} />
        ) : selected === "minio" && overview.data ? (
          <ObjstoreView key="minio" info={MINIO} overview={overview.data} />
        ) : selected === "redis" && overview.data ? (
          <RedisView overview={overview.data} onOpenWsl={() => setSelected("wsl")} />
        ) : selected === "typesense" && overview.data ? (
          <TypesenseView overview={overview.data} onOpenWsl={() => setSelected("wsl")} />
        ) : selected === "mariadb" && overview.data ? (
          <MariaDbView overview={overview.data} />
        ) : selected === "mysql" && overview.data ? (
          <MySqlView overview={overview.data} />
        ) : selected === "postgresql" && overview.data ? (
          <PostgreSqlView overview={overview.data} />
        ) : selected === "mongodb" && overview.data ? (
          <MongoDbView overview={overview.data} />
        ) : selected === "frankenphp" && overview.data ? (
          <FrankenPhpView overview={overview.data} />
        ) : selected === "apache" && overview.data ? (
          <ApacheView overview={overview.data} />
        ) : selected === "nginx" && overview.data ? (
          <NginxView overview={overview.data} />
        ) : selected === "python" && overview.data ? (
          <PythonView overview={overview.data} />
        ) : (
          <div className="flex flex-1 items-center justify-center p-6 text-sm text-muted-foreground">
            {overview.error && errorText(overview.error)}
          </div>
        )}
      </main>
    </div>
  );
}
