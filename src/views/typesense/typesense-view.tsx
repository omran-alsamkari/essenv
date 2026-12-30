import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Copy, Download, Eye, EyeOff, FolderOpen, KeyRound, LoaderCircle, RefreshCw, SquareTerminal, Trash2, TriangleAlert } from "lucide-react";
import { toast } from "sonner";
import { RemoveCard } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type Overview } from "@/lib/bindings";
import { errorText, keys, tell, useRemoteVersions } from "@/lib/queries";
import { lineOf } from "@/lib/runtimes";
import { formatBytes, useServers } from "@/lib/servers";
import { useTaskRunning, useTasks } from "@/lib/tasks";
import { TypedConfirmDialog } from "@/views/database/parts";
import { ServerPage } from "@/views/server/server-page";
import { CollectionsTab } from "./collections-tab";

const useStatus = () => useQuery({ queryKey: keys.typesenseStatus, queryFn: () => commands.typesenseStatus() });

/** Typesense: the official Linux build, in Essenv's own WSL distribution `Essenv-Typesense`. */
export function TypesenseView({ overview, onOpenWsl }: { overview: Overview; onOpenWsl: () => void }) {
  const status = useStatus();
  const wslMissing = status.data && !status.data.wsl;
  return (
    <ServerPage
      runtime="Typesense"
      overview={overview}
      configName="typesense-server.ini"
      database
      banner={
        wslMissing ? (
          <div className="flex items-center justify-between gap-4 rounded-lg border border-warning/40 bg-muted/40 p-3 text-sm">
            <span className="flex items-center gap-2">
              <TriangleAlert className="size-4 shrink-0 text-warning" />
              Typesense runs in WSL, which is not installed.
            </span>
            <Button size="sm" variant="outline" onClick={onOpenWsl}>
              Open the WSL page
            </Button>
          </div>
        ) : null
      }
      installTab={{
        label: "Distribution",
        missing: "Typesense is not installed. Install it on the Distribution tab.",
        content: <DistributionTab />,
      }}
      extraTabs={[
        { value: "collections", label: "Collections", content: <CollectionsTab /> },
        { value: "connection", label: "Connection", content: <ConnectionTab /> },
      ]}
    />
  );
}

function DistributionTab() {
  const tasks = useTasks();
  const status = useStatus();
  const remote = useRemoteVersions("Typesense");
  const running = useServers().data?.typesense?.state === "Running";
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("typesense") || acting;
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
  const shown = majors ? all.filter((v, i) => all.findIndex((w) => lineOf(w.version, 1) === lineOf(v.version, 1)) === i) : all;

  if (!s.version)
    return (
      <div className="flex max-w-3xl flex-col gap-4">
        <p className="text-sm text-muted-foreground">
          Typesense has no Windows build. Essenv creates its own WSL distribution, <span className="font-mono">{s.distro}</span>, from
          Ubuntu 24.04's official WSL image (about 390 MB), and puts the official Typesense server from dl.typesense.org in it. Your
          other distributions are not touched; removing Typesense deletes only this one.
        </p>
        <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="text-sm">Typesense is not installed</span>
            <span className="text-xs text-muted-foreground">
              {s.wsl ? `Downloads Ubuntu, then Typesense ${newest ?? ""} (a few minutes).` : "Install WSL on the WSL page first."}
            </span>
          </div>
          <Button disabled={busy || !s.wsl} onClick={() => act(() => tasks.run("Install Typesense in WSL", () => commands.typesenseInstall(null), { scope: "typesense" }), "Typesense installed")}>
            {busy ? <LoaderCircle className="animate-spin" /> : <Download />} Install
          </Button>
        </Card>
      </div>
    );

  const change = (version: string) =>
    act(() => tasks.run(`Change Typesense to ${version}`, () => commands.typesenseChangeVersion(version), { scope: "typesense" }), `Typesense ${version} installed`);

  const rows: [string, string][] = [
    ["Distribution", s.distro],
    ["Typesense", s.version],
    ["Port", `127.0.0.1:${s.port}`],
    ["Disk", s.disk_bytes == null ? "–" : formatBytes(s.disk_bytes)],
  ];

  return (
    <div className="flex max-w-3xl flex-col gap-4">
      <p className="text-sm text-muted-foreground">
        The official Typesense runs in Essenv's WSL distribution and is reached from Windows on 127.0.0.1. One version is installed at a
        time; changing it keeps the ini file and the collections (an older version cannot read a newer one's data).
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
          title={running ? "Stop Typesense first" : newest === s.version ? "This is the newest version" : undefined}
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
        <span className="text-sm font-medium">Typesense releases</span>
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
                Loading Typesense's releases…
              </TableCell>
            </TableRow>
          )}
          {shown.map((v) => (
            <TableRow key={v.version} className="h-12">
              <TableCell className="font-mono">{v.version}</TableCell>
              <TableCell className="text-muted-foreground">{v.version === s.version ? "Installed" : ""}</TableCell>
              <TableCell className="text-right">
                {v.version !== s.version && (
                  <Button size="sm" variant="outline" className="w-28" disabled={busy || running} title={running ? "Stop Typesense first" : undefined} onClick={() => change(v.version)}>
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
          <span className="text-xs text-muted-foreground">Deletes every collection and its documents. Typesense must be stopped.</span>
        </div>
        <Button size="sm" variant="outline" disabled={busy || running} title={running ? "Stop Typesense first" : undefined} onClick={() => setRemoveData(true)}>
          <Trash2 /> Remove data
        </Button>
      </Card>
      <TypedConfirmDialog
        open={removeData}
        title="Remove Typesense's data?"
        description="Every collection and document is deleted. The ini file and its API key stay."
        word="typesense"
        action="Remove data"
        onClose={() => setRemoveData(false)}
        onConfirm={() => act(() => commands.typesenseRemoveData("typesense"), "Typesense's data removed")}
      />

      <RemoveCard
        name="Typesense"
        help={`Deletes the ${s.distro} WSL distribution and everything in it.`}
        confirm={`This stops Typesense and unregisters ${s.distro}: Typesense, its ini file, its logs and every collection are deleted.`}
        busy={busy}
        onRemove={() => act(() => commands.typesenseRemove(), "Typesense removed")}
      />
    </div>
  );
}

function ConnectionTab() {
  const status = useStatus();
  const apiKey = useQuery({ queryKey: keys.typesenseKey, queryFn: () => commands.typesenseApiKey(), enabled: !!status.data?.version });
  const [show, setShow] = useState(false);
  const [busy, setBusy] = useState(false);
  const s = status.data;
  if (!s) return null;
  if (!s.version) return <p className="py-16 text-center text-sm text-muted-foreground">Install Typesense first.</p>;

  const key = apiKey.data ?? "";
  const url = `http://127.0.0.1:${s.port}`;
  const env = ["SCOUT_DRIVER=typesense", `TYPESENSE_API_KEY=${key}`, "TYPESENSE_HOST=127.0.0.1", `TYPESENSE_PORT=${s.port}`, "TYPESENSE_PROTOCOL=http"].join("\n");
  const hide = (text: string) => (key && !show ? text.split(key).join("••••••••") : text);

  const copy = (text: string, what: string) => {
    navigator.clipboard.writeText(text);
    toast.success(`${what} copied`);
  };
  const renew = async () => {
    setBusy(true);
    try {
      await commands.typesenseRenewKey();
      toast.success("New API key made");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex max-w-3xl flex-col gap-4">
      <p className="text-sm text-muted-foreground">
        Typesense listens on 127.0.0.1 only and always needs its API key (the <span className="font-mono">X-TYPESENSE-API-KEY</span> header).
      </p>
      <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-sm">URL</span>
          <span className="truncate font-mono text-sm text-muted-foreground">{url}</span>
        </div>
        <Button variant="outline" size="sm" onClick={() => copy(url, "URL")}>
          <Copy /> Copy
        </Button>
      </Card>
      <Card className="gap-2 px-4 py-3">
        <div className="flex items-center justify-between gap-4">
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="text-sm">Admin API key</span>
            <span className="text-xs text-muted-foreground">Kept in typesense-server.ini. A new key restarts a running Typesense.</span>
          </div>
          <div className="flex shrink-0 gap-2">
            <Button variant="outline" size="sm" onClick={() => setShow(!show)}>
              {show ? <EyeOff /> : <Eye />} {show ? "Hide" : "Show"}
            </Button>
            <Button variant="outline" size="sm" disabled={!key} onClick={() => copy(key, "API key")}>
              <Copy /> Copy
            </Button>
            <Button variant="outline" size="sm" disabled={busy} onClick={renew}>
              <KeyRound /> New key
            </Button>
          </div>
        </div>
        <span className="truncate font-mono text-sm text-muted-foreground">{key ? hide(key) : "–"}</span>
      </Card>
      <Card className="gap-2 px-4 py-3">
        <div className="flex items-center justify-between gap-4">
          <span className="text-sm">Laravel Scout .env</span>
          <Button variant="outline" size="sm" onClick={() => copy(env, "Lines")}>
            <Copy /> Copy
          </Button>
        </div>
        <pre className="rounded-md bg-muted/40 p-3 font-mono text-xs">{hide(env)}</pre>
      </Card>
    </div>
  );
}
