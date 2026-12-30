import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Copy, Download, Eye, EyeOff, FolderOpen, KeyRound, LoaderCircle, RefreshCw, SquareTerminal, Trash2, TriangleAlert } from "lucide-react";
import { toast } from "sonner";
import { RemoveCard } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type Overview } from "@/lib/bindings";
import { useKeepsPage } from "@/lib/in-tray";
import { errorText, keys, tell, useRemoteVersions } from "@/lib/queries";
import { lineOf } from "@/lib/runtimes";
import { formatBytes, useServers } from "@/lib/servers";
import { useTaskRunning, useTasks } from "@/lib/tasks";
import { TypedConfirmDialog } from "@/views/database/parts";
import { ServerPage } from "@/views/server/server-page";
import { KeysTab } from "./keys-tab";

const useStatus = () => useQuery({ queryKey: keys.redisStatus, queryFn: () => commands.redisStatus() });

/** Redis: the official Linux build, in Essenv's own WSL distribution `Essenv-Redis`. */
export function RedisView({ overview, onOpenWsl }: { overview: Overview; onOpenWsl: () => void }) {
  const status = useStatus();
  const wslMissing = status.data && !status.data.wsl;
  return (
    <ServerPage
      runtime="Redis"
      overview={overview}
      configName="redis.conf"
      database
      banner={
        wslMissing ? (
          <div className="flex items-center justify-between gap-4 rounded-lg border border-warning/40 bg-muted/40 p-3 text-sm">
            <span className="flex items-center gap-2">
              <TriangleAlert className="size-4 shrink-0 text-warning" />
              Redis runs in WSL, which is not installed.
            </span>
            <Button size="sm" variant="outline" onClick={onOpenWsl}>
              Open the WSL page
            </Button>
          </div>
        ) : null
      }
      installTab={{
        label: "Distribution",
        missing: "Redis is not installed. Install it on the Distribution tab.",
        content: <DistributionTab />,
      }}
      extraTabs={[
        { value: "keys", label: "Keys", content: <KeysTab /> },
        { value: "connection", label: "Connection", content: <ConnectionTab /> },
      ]}
    />
  );
}

function DistributionTab() {
  const tasks = useTasks();
  const status = useStatus();
  const remote = useRemoteVersions("Redis");
  const running = useServers().data?.redis?.state === "Running";
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("redis") || acting;
  const [majors, setMajors] = useState(true);
  const [removeData, setRemoveData] = useState(false);
  const s = status.data;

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
  const all = remote.data ?? [];
  const newest = all[0]?.version;
  const shown = majors ? all.filter((v, i) => all.findIndex((w) => lineOf(w.version, 2) === lineOf(v.version, 2)) === i) : all;

  if (!s.version)
    return (
      <div className="flex max-w-3xl flex-col gap-4">
        <p className="text-sm text-muted-foreground">
          Redis has no official Windows build. Essenv creates its own WSL distribution, <span className="font-mono">{s.distro}</span>, from
          Ubuntu 24.04's official WSL image (about 390 MB), and installs the official Redis from Redis's own package repository
          (packages.redis.io) in it. Your other distributions are not touched; removing Redis deletes only this one.
        </p>
        <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="text-sm">Redis is not installed</span>
            <span className="text-xs text-muted-foreground">
              {s.wsl ? `Downloads Ubuntu, then installs Redis ${newest ?? ""} inside it (a few minutes).` : "Install WSL on the WSL page first."}
            </span>
          </div>
          <Button disabled={busy || !s.wsl} onClick={() => act(() => tasks.run("Install Redis in WSL", () => commands.redisInstall(null), { scope: "redis" }), "Redis installed")}>
            {busy ? <LoaderCircle className="animate-spin" /> : <Download />} Install
          </Button>
        </Card>
      </div>
    );

  const change = (version: string) =>
    act(() => tasks.run(`Change Redis to ${version}`, () => commands.redisChangeVersion(version), { scope: "redis" }), `Redis ${version} installed`);

  const rows: [string, string][] = [
    ["Distribution", s.distro],
    ["Redis", s.version],
    ["Port", `127.0.0.1:${s.port}`],
    ["Disk", s.disk_bytes == null ? "–" : formatBytes(s.disk_bytes)],
  ];

  return (
    <div className="flex max-w-3xl flex-col gap-4">
      <p className="text-sm text-muted-foreground">
        The official Redis runs in Essenv's WSL distribution and is reached from Windows on 127.0.0.1. One version is installed at a
        time; changing it keeps redis.conf and the keys (an older version cannot read a newer one's snapshot).
      </p>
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
          disabled={busy || running || !newest || newest === s.version}
          title={running ? "Stop Redis first" : newest === s.version ? "This is the newest version" : undefined}
          onClick={() => newest && change(newest)}
        >
          <RefreshCw /> Update{newest && newest !== s.version ? ` to ${newest}` : ""}
        </Button>
        <Button variant="outline" onClick={() => tell(commands.wslOpenTerminal(s.distro), "Terminal opened")}>
          <SquareTerminal /> Open terminal
        </Button>
        <Button variant="outline" onClick={() => tell(commands.wslOpenFiles(s.distro), "Files opened")}>
          <FolderOpen /> Open files
        </Button>
      </div>

      <div className="flex items-center justify-between gap-4">
        <span className="text-sm font-medium">Versions in Redis's repository</span>
        <div className="flex items-center gap-3">
          <label className="flex items-center gap-2 text-sm">
            <Switch checked={majors} onCheckedChange={setMajors} /> Major versions
          </label>
          <Button size="sm" variant="outline" disabled={remote.isFetching} onClick={() => remote.refetch()}>
            <RefreshCw className={remote.isFetching ? "animate-spin" : undefined} /> Refresh
          </Button>
        </div>
      </div>
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Version</TableHead>
            <TableHead className="w-32">State</TableHead>
            <TableHead className="w-32" />
          </TableRow>
        </TableHeader>
        <TableBody>
          {remote.isPending && (
            <TableRow className="h-12">
              <TableCell colSpan={3} className="text-muted-foreground">
                Loading Redis's package list…
              </TableCell>
            </TableRow>
          )}
          {shown.map((v) => (
            <TableRow key={v.version} className="h-12">
              <TableCell className="font-mono">{v.version}</TableCell>
              <TableCell className="text-muted-foreground">{v.version === s.version ? "Installed" : ""}</TableCell>
              <TableCell className="text-right">
                {v.version !== s.version && (
                  <Button size="sm" variant="outline" className="w-28" disabled={busy || running} title={running ? "Stop Redis first" : undefined} onClick={() => change(v.version)}>
                    Change to
                  </Button>
                )}
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>

      <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-sm">Remove data</span>
          <span className="text-xs text-muted-foreground">Deletes every key in every database (dump.rdb and the AOF files). Redis must be stopped.</span>
        </div>
        <Button size="sm" variant="outline" disabled={busy || running} title={running ? "Stop Redis first" : undefined} onClick={() => setRemoveData(true)}>
          <Trash2 /> Remove data
        </Button>
      </Card>
      <TypedConfirmDialog
        open={removeData}
        title="Remove Redis's data?"
        description="Every key in every database is deleted. redis.conf stays."
        word="redis"
        action="Remove data"
        onClose={() => setRemoveData(false)}
        onConfirm={() => act(() => commands.redisRemoveData("redis"), "Redis's data removed")}
      />

      <RemoveCard
        name="Redis"
        help={`Deletes the ${s.distro} WSL distribution and everything in it.`}
        confirm={`This stops Redis and unregisters ${s.distro}: Redis, redis.conf, its logs and every key are deleted.`}
        busy={busy}
        onRemove={() => act(() => commands.redisRemove(), "Redis removed")}
      />
    </div>
  );
}

function ConnectionTab() {
  const status = useStatus();
  const password = useQuery({ queryKey: keys.redisPassword, queryFn: () => commands.redisPassword(), enabled: !!status.data?.version });
  const [show, setShow] = useState(false);
  const [newPassword, setNewPassword] = useState("");
  useKeepsPage(newPassword !== "");
  const [busy, setBusy] = useState(false);
  const s = status.data;
  if (!s) return null;
  if (!s.version) return <p className="py-16 text-center text-sm text-muted-foreground">Install Redis first.</p>;

  const pw = password.data ?? null;
  const url = `redis://${pw ? `:${encodeURIComponent(pw)}@` : ""}127.0.0.1:${s.port}`;
  const env = [`REDIS_CLIENT=phpredis`, `REDIS_HOST=127.0.0.1`, `REDIS_PORT=${s.port}`, `REDIS_PASSWORD=${pw ?? "null"}`].join("\n");
  const hide = (text: string) => (pw && !show ? text.split(pw).join("••••••••") : text);

  const copy = (text: string, what: string) => {
    navigator.clipboard.writeText(text);
    toast.success(`${what} copied`);
  };
  const setPw = async (value: string | null) => {
    setBusy(true);
    try {
      await commands.redisSetPassword(value);
      setNewPassword("");
      toast.success(value ? "Password set" : "Password removed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex max-w-3xl flex-col gap-4">
      <p className="text-sm text-muted-foreground">
        Redis listens on 127.0.0.1 only. PHP talks to it through the phpredis extension (PHP page, Extensions tab: redis).
      </p>
      <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-sm">Connection URL</span>
          <span className="truncate font-mono text-sm text-muted-foreground">{hide(url)}</span>
        </div>
        <div className="flex shrink-0 gap-2">
          {pw && (
            <Button variant="outline" size="sm" onClick={() => setShow(!show)}>
              {show ? <EyeOff /> : <Eye />} {show ? "Hide" : "Show"}
            </Button>
          )}
          <Button variant="outline" size="sm" onClick={() => copy(url, "URL")}>
            <Copy /> Copy
          </Button>
        </div>
      </Card>
      <Card className="gap-2 px-4 py-3">
        <div className="flex items-center justify-between gap-4">
          <span className="text-sm">Laravel .env</span>
          <Button variant="outline" size="sm" onClick={() => copy(env, "Lines")}>
            <Copy /> Copy
          </Button>
        </div>
        <pre className="rounded-md bg-muted/40 p-3 font-mono text-xs">{hide(env)}</pre>
      </Card>
      <Card className="gap-2 px-4 py-3">
        <div className="flex flex-col gap-0.5">
          <span className="text-sm">Password</span>
          <span className="text-xs text-muted-foreground">
            {pw ? "Set (requirepass in redis.conf)." : "None: anyone on this computer can connect."} Changing it restarts a running Redis.
          </span>
        </div>
        <div className="flex gap-2">
          <Input type="password" placeholder="New password" value={newPassword} onChange={(e) => setNewPassword(e.target.value)} className="font-mono" />
          <Button disabled={busy || !newPassword} onClick={() => setPw(newPassword)}>
            <KeyRound /> Set password
          </Button>
          {pw && (
            <Button variant="outline" disabled={busy} onClick={() => setPw(null)}>
              Remove
            </Button>
          )}
        </div>
      </Card>
      <div>
        <Button
          variant="outline"
          onClick={async () => {
            try {
              await commands.redisOpenShell();
            } catch (e) {
              toast.error(errorText(e));
            }
          }}
        >
          <SquareTerminal /> Open shell
        </Button>
      </div>
    </div>
  );
}
