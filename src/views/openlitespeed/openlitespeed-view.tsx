import { useState } from "react";
import { queryOptions, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Copy, Download, ExternalLink, FolderOpen, KeyRound, LoaderCircle, RefreshCw, SquareTerminal, TriangleAlert } from "lucide-react";
import { toast } from "sonner";
import { RemoveCard } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { commands, type Overview } from "@/lib/bindings";
import { errorText, keys, tell } from "@/lib/queries";
import { formatBytes, useServers } from "@/lib/servers";
import { useTaskRunning, useTasks } from "@/lib/tasks";
import { ServerPage } from "@/views/server/server-page";

/** OpenLiteSpeed: Linux only, so it runs in Essenv's own WSL distribution (installed from here). */
export function OpenLiteSpeedView({ overview, onOpenWsl }: { overview: Overview; onOpenWsl: () => void }) {
  const status = useQuery({ queryKey: keys.openLiteSpeedStatus, queryFn: () => commands.openlitespeedStatus() });
  const wslMissing = status.data && !status.data.wsl;
  return (
    <ServerPage
      runtime="OpenLiteSpeed"
      overview={overview}
      configName="httpd_config.conf"
      sitesFile="httpd_config.conf (essenv-* blocks)"
      banner={
        wslMissing ? (
          <div className="flex items-center justify-between gap-4 rounded-lg border border-warning/40 bg-muted/40 p-3 text-sm">
            <span className="flex items-center gap-2">
              <TriangleAlert className="size-4 shrink-0 text-warning" />
              OpenLiteSpeed runs in WSL, which is not installed.
            </span>
            <Button size="sm" variant="outline" onClick={onOpenWsl}>
              Open the WSL page
            </Button>
          </div>
        ) : null
      }
      installTab={{
        label: "Distribution",
        missing: "OpenLiteSpeed is not installed. Install it on the Distribution tab.",
        content: <DistributionTab />,
      }}
    />
  );
}

/**
 * The WebAdmin password of a new install. Rust gives it once, so it stays in the cache until its card is
 * closed, also when the user was on another page as the install ended.
 */
const newPassword = (qc: QueryClient) =>
  queryOptions({
    queryKey: keys.openLiteSpeedPassword,
    queryFn: async () => (await commands.openlitespeedTakePassword()) ?? qc.getQueryData<string | null>(keys.openLiteSpeedPassword) ?? null,
    staleTime: Infinity,
    gcTime: Infinity,
  });

function DistributionTab() {
  const qc = useQueryClient();
  const tasks = useTasks();
  const status = useQuery({ queryKey: keys.openLiteSpeedStatus, queryFn: () => commands.openlitespeedStatus() });
  const installed = !!status.data?.version;
  const php = useQuery({ queryKey: keys.openLiteSpeedPhp, queryFn: () => commands.openlitespeedPhpVersion(), enabled: installed, staleTime: Infinity });
  const running = useServers().data?.openlitespeed?.state === "Running";
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("openlitespeed") || acting;
  const [resetting, setResetting] = useState(false);
  const password = useQuery({ ...newPassword(qc), enabled: installed }).data;
  const setPassword = (value: string | null) => qc.setQueryData<string | null>(keys.openLiteSpeedPassword, value);
  const s = status.data;

  const install = async () => {
    setBusy(true);
    try {
      await tasks.run("Install OpenLiteSpeed in WSL", commands.openlitespeedInstall, { scope: "openlitespeed" });
      await qc.fetchQuery({ ...newPassword(qc), staleTime: 0 });
      toast.success("OpenLiteSpeed installed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const act = async (what: () => Promise<unknown>, done: string) => {
    setBusy(true);
    try {
      await what();
      toast.success(done);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  if (!s) return null;
  if (!installed)
    return (
      <div className="flex max-w-3xl flex-col gap-4">
        <p className="text-sm text-muted-foreground">
          OpenLiteSpeed has no Windows build. Essenv creates its own WSL distribution, <span className="font-mono">{s.distro}</span>,
          from Ubuntu 24.04's official WSL image (about 350 MB), and installs OpenLiteSpeed and lsphp 8.4 from LiteSpeed's
          repository in it. Your other distributions are not touched; removing OpenLiteSpeed deletes only this one.
        </p>
        <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="text-sm">OpenLiteSpeed is not installed</span>
            <span className="text-xs text-muted-foreground">
              {s.wsl ? "Downloads Ubuntu, then installs the packages inside it (a few minutes)." : "Install WSL on the WSL page first."}
            </span>
          </div>
          <Button disabled={busy || !s.wsl} onClick={install}>
            {busy ? <LoaderCircle className="animate-spin" /> : <Download />} Install
          </Button>
        </Card>
      </div>
    );

  const rows: [string, string][] = [
    ["Distribution", s.distro],
    ["OpenLiteSpeed", s.version ?? ""],
    ["lsphp", php.data ?? (php.isPending ? "…" : "–")],
    ["Disk", s.disk_bytes == null ? "–" : formatBytes(s.disk_bytes)],
  ];

  return (
    <div className="flex max-w-3xl flex-col gap-4">
      <p className="text-sm text-muted-foreground">
        OpenLiteSpeed runs in Essenv's WSL distribution. Start keeps the distribution running while Essenv is open; its
        ports reach Windows on localhost.
      </p>
      {password && <PasswordCard password={password} onClose={() => setPassword(null)} />}
      <Card className="gap-0 py-0">
        {rows.map(([k, v]) => (
          <div key={k} className="flex h-10 items-center justify-between gap-4 border-b px-4 text-sm last:border-b-0">
            <span className="text-muted-foreground">{k}</span>
            <span className="truncate font-mono">{v}</span>
          </div>
        ))}
      </Card>
      <div className="flex flex-wrap gap-2">
        <Button
          variant="outline"
          disabled={busy || running}
          title={running ? "Stop OpenLiteSpeed first" : undefined}
          onClick={() => act(() => tasks.run("Update OpenLiteSpeed", commands.openlitespeedUpdate, { scope: "openlitespeed" }), "OpenLiteSpeed is up to date")}
        >
          <RefreshCw /> Update
        </Button>
        <Button variant="outline" onClick={() => tell(commands.wslOpenTerminal(s.distro), "Terminal opened")}>
          <SquareTerminal /> Open terminal
        </Button>
        <Button variant="outline" onClick={() => tell(commands.wslOpenFiles(s.distro), "Files opened")}>
          <FolderOpen /> Open files
        </Button>
      </div>

      <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-sm">WebAdmin console</span>
          <span className="text-xs text-muted-foreground">
            https://localhost:{s.webadmin_port}, user <span className="font-mono">admin</span>. The password is shown once; set a new one if you lost it.
          </span>
        </div>
        <div className="flex shrink-0 gap-2">
          <Button
            variant="outline"
            disabled={busy || resetting}
            onClick={async () => {
              setResetting(true);
              try {
                setPassword(await commands.openlitespeedResetPassword());
              } catch (e) {
                toast.error(errorText(e));
              } finally {
                setResetting(false);
              }
            }}
          >
            {resetting ? <LoaderCircle className="animate-spin" /> : <KeyRound />} New password
          </Button>
          <Button variant="outline" disabled={!running} title={running ? undefined : "Start OpenLiteSpeed first"} onClick={() => openUrl(`https://localhost:${s.webadmin_port}`)}>
            <ExternalLink /> Open
          </Button>
        </div>
      </Card>

      <RemoveCard
        name="OpenLiteSpeed"
        help={`Deletes the ${s.distro} WSL distribution and everything in it.`}
        confirm={`This stops OpenLiteSpeed and unregisters ${s.distro}: OpenLiteSpeed, lsphp, its config and logs are deleted. Your site folders on Windows stay.`}
        busy={busy}
        onRemove={() => act(() => commands.openlitespeedRemove(), "OpenLiteSpeed removed")}
      />
    </div>
  );
}

function PasswordCard({ password, onClose }: { password: string; onClose: () => void }) {
  return (
    <Card className="flex-row items-center justify-between gap-4 border-warning/40 px-4 py-3">
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className="text-sm">WebAdmin password for admin</span>
        <span className="truncate font-mono text-lg">{password}</span>
        <span className="text-xs text-muted-foreground">Save it now: Essenv does not keep it.</span>
      </div>
      <div className="flex shrink-0 gap-2">
        <Button
          variant="outline"
          onClick={() => {
            navigator.clipboard.writeText(password);
            toast.success("Password copied");
          }}
        >
          <Copy /> Copy
        </Button>
        <Button variant="outline" onClick={onClose}>
          Done
        </Button>
      </div>
    </Card>
  );
}
