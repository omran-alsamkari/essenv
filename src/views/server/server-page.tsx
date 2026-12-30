import { useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { LoaderCircle, Play, RotateCw, Square, TriangleAlert } from "lucide-react";
import { toast } from "sonner";
import { ConfigEditor } from "@/components/config-editor";
import type { CodeLanguage } from "@/components/code-editor";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { commands, type Overview, type Runtime, type ServerState, type ServerStatus } from "@/lib/bindings";
import { errorText } from "@/lib/queries";
import { RUNTIME_INFO } from "@/lib/runtimes";
import { isChanging, serverKeys, useServers } from "@/lib/servers";
import { cn } from "@/lib/utils";
import { VersionsTab } from "@/views/runtime/versions-tab";
import type { ExtraTab } from "@/views/runtime/runtime-page";
import { LogsTab } from "./logs-tab";
import { SitesTab } from "./sites-tab";
import { StatsTab } from "./stats-tab";

const SCROLL = "min-h-0 flex-1 overflow-y-auto p-6 [scrollbar-color:var(--border)_transparent] [scrollbar-width:thin]";
const FILL = "flex min-h-0 flex-1 flex-col p-6";

export type ServerAction = "start" | "stop" | "restart";

/** Start / stop / restart a server; shared by the page header and the sidebar buttons. Rust says when
 *  it is starting or stopping (`isChanging`). */
export function useServerAction() {
  const qc = useQueryClient();
  const run = async (id: string, name: string, action: ServerAction) => {
    // Its buttons go off with the click, not only when Rust's answer is here.
    qc.setQueryData<Record<string, ServerStatus>>(serverKeys.all, (old) =>
      old?.[id] && { ...old, [id]: { ...old[id], state: action === "start" ? "Starting" : "Stopping" } },
    );
    try {
      if (action === "start") await commands.startServer(id);
      else if (action === "restart") await commands.restartServer(id);
      else await commands.stopServer(id);
      toast.success(`${name} ${action === "stop" ? "stopped" : action === "start" ? "started" : "restarted"}`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      // Also when Rust refused at once and announced nothing.
      qc.invalidateQueries({ queryKey: serverKeys.all });
    }
  };
  return { run };
}

/**
 * Shared layout for a server (web server, database): a status bar with Start / Stop / Restart, then
 * tabs: Stats, Versions, the server's own tabs (Sites, Modules, ...), Logs and its config file.
 */
export function ServerPage({
  runtime,
  overview,
  configName,
  configLanguage = "conf",
  sitesFile,
  banner,
  extraTabs = [],
  installTab,
  database,
}: {
  /** A database server: Stats also shows its data folder's size, and its ports are not web links. */
  database?: boolean;
  /** Replaces the Versions tab for a server that is not installed from versions (OpenLiteSpeed in WSL). */
  installTab?: { label: string; content: ReactNode; missing: string };
  runtime: Runtime;
  overview: Overview;
  /** The config file's name, used as the tab name ("nginx.conf"). */
  configName: string;
  configLanguage?: CodeLanguage;
  /** Web servers: the file Essenv writes the Sites tab into (adds the Sites tab). */
  sitesFile?: string;
  /** Notice under the tab bar on every tab (e.g. the Visual C++ runtime). Render null to hide. */
  banner?: ReactNode;
  extraTabs?: ExtraTab[];
}) {
  const info = RUNTIME_INFO[runtime];
  const id = runtime.toLowerCase();
  const [tab, setTab] = useState("stats");
  const servers = useServers();
  const status = servers.data?.[id];
  const installed = (overview.installed[runtime]?.length ?? 0) > 0;
  const { run } = useServerAction();
  const running = status?.state === "Running";
  const changing = isChanging(status?.state);

  return (
    <Tabs value={tab} onValueChange={setTab} className="flex min-h-0 flex-1 flex-col gap-0">
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-4 gap-y-2 px-6 pt-4">
        <TabsList className="max-w-full justify-start overflow-x-auto [scrollbar-width:none]">
          <TabsTrigger value="stats">Stats</TabsTrigger>
          <TabsTrigger value="versions">{installTab?.label ?? "Versions"}</TabsTrigger>
          {sitesFile && <TabsTrigger value="sites">Sites</TabsTrigger>}
          {extraTabs.map((t) => (
            <TabsTrigger key={t.value} value={t.value}>
              {t.label}
            </TabsTrigger>
          ))}
          <TabsTrigger value="logs">Logs</TabsTrigger>
          <TabsTrigger value="config">{configName}</TabsTrigger>
        </TabsList>
        <div className="flex items-center gap-3">
          <StateText state={status?.state} version={status?.version ?? null} ports={status?.ports ?? []} />
          {installed && (
            <div className="flex gap-2">
              {running || status?.state === "Stopping" ? (
                <>
                  <Button variant="outline" disabled={changing} onClick={() => run(id, info.name, "restart")}>
                    <RotateCw /> Restart
                  </Button>
                  <Button variant="outline" disabled={changing} onClick={() => run(id, info.name, "stop")}>
                    <Square /> Stop
                  </Button>
                </>
              ) : (
                <Button disabled={changing} onClick={() => run(id, info.name, "start")}>
                  {changing ? <LoaderCircle className="animate-spin" /> : <Play />} Start
                </Button>
              )}
            </div>
          )}
        </div>
      </div>
      {status?.state === "Exited" && (
        <div className="mx-6 mt-4 flex shrink-0 gap-3 rounded-lg border border-status-error-dot/40 bg-status-error-bg p-3 text-sm">
          <TriangleAlert className="mt-0.5 size-4 shrink-0 text-status-error-text" />
          <div className="min-w-0">
            <p className="font-medium">
              {info.name} stopped by itself{status.exit_code !== null && ` (exit code ${status.exit_code})`}. See the Logs tab.
            </p>
            {status.output.length > 0 && (
              <pre className="mt-1 max-h-24 overflow-auto font-mono text-xs whitespace-pre-wrap text-muted-foreground">
                {status.output.slice(-6).join("\n")}
              </pre>
            )}
          </div>
        </div>
      )}
      {banner && <div className="shrink-0 px-6 pt-4 empty:hidden">{banner}</div>}
      {!installed && (
        <p className="mx-6 mt-4 shrink-0 rounded-lg border bg-muted/40 p-3 text-sm text-muted-foreground">
          {installTab?.missing ?? `${info.name} is not installed. Install a version on the Versions tab.`}
        </p>
      )}

      <TabsContent value="stats" className={SCROLL}>
        <StatsTab id={id} name={info.name} database={database} />
      </TabsContent>
      <TabsContent value="versions" className={SCROLL}>
        {installTab?.content ?? (
          <VersionsTab
            runtime={runtime}
            overview={overview}
            uninstallHelp="This version's program files are deleted. Its config, data and logs stay."
          />
        )}
      </TabsContent>
      {sitesFile && (
        <TabsContent value="sites" className={SCROLL}>
          <SitesTab server={id} name={info.name} configFile={sitesFile} running={running} overview={overview} />
        </TabsContent>
      )}
      {extraTabs.map((t) => (
        <TabsContent key={t.value} value={t.value} className={t.fill ? FILL : SCROLL}>
          {t.content}
        </TabsContent>
      ))}
      <TabsContent value="logs" className={FILL}>
        <LogsTab id={id} />
      </TabsContent>
      <TabsContent value="config" className={FILL}>
        {installed ? (
          <ConfigEditor
            queryKey={serverKeys.config(id)}
            load={() => commands.serverConfig(id)}
            save={(text) => commands.saveServerConfig(id, text)}
            language={configLanguage}
            savedMessage={running ? `${configName} saved. Restart ${info.name} to use it.` : `${configName} saved`}
          />
        ) : (
          <p className="py-16 text-center text-sm text-muted-foreground">Install {info.name} first.</p>
        )}
      </TabsContent>
    </Tabs>
  );
}

function StateText({ state, version, ports }: { state?: ServerState; version: string | null; ports: number[] }) {
  const running = state === "Running";
  const [dot, color] = running
    ? ["bg-status-running-dot", "text-status-running-text"]
    : isChanging(state)
      ? ["bg-status-starting-dot", "text-status-starting-text"]
      : state === "Exited"
        ? ["bg-status-error-dot", "text-status-error-text"]
        : ["bg-status-stopped-dot", "text-status-stopped-text"];
  return (
    <span className="flex items-center gap-2 text-sm">
      <span className={cn("size-2 rounded-full", dot)} />
      <span className={color}>
        {running || isChanging(state) ? `${state} ${version ?? ""}` : state === "Exited" ? "Stopped by itself" : "Stopped"}
      </span>
      {running && ports.length > 0 && <span className="font-mono text-xs text-muted-foreground">:{ports.join(", :")}</span>}
    </span>
  );
}
