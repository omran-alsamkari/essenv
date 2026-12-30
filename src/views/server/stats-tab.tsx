import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { commands } from "@/lib/bindings";
import { formatBytes, formatDuration, HISTORY, serverKeys, useServerStats } from "@/lib/servers";
import { LineChart } from "./line-chart";

const WINDOW_MS = HISTORY * 1000;
/** The data folder is measured every 30 s; its chart shows the last hour. */
const DISK_WINDOW_MS = 60 * 60_000;

/**
 * Live CPU and RAM of a server's processes, its uptime, processes and ports. Shared by every server
 * (and the WSL page, without ports: `idle` is shown while nothing runs). A database also shows the
 * size of its data folder (`database`), and its ports are not links (they are not web pages).
 */
export function StatsTab({
  id,
  name,
  idle,
  processHint: idleHint,
  database,
}: {
  id: string;
  name: string;
  idle?: string;
  processHint?: string;
  database?: boolean;
}) {
  const stats = useServerStats(id);
  const disk = useQuery({
    queryKey: serverKeys.disk(id),
    queryFn: () => commands.databaseDisk(id),
    enabled: !!database,
    refetchInterval: 30_000,
  });
  const diskLast = disk.data?.[disk.data.length - 1];
  const diskPoints = (disk.data ?? []).map((s) => ({ t: s.t ?? 0, v: (s.bytes ?? 0) / 1024 ** 2 }));
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, []);

  const snap = stats.data;
  const history = snap?.history ?? [];
  const last = history[history.length - 1];
  const running = !!snap?.running;
  const cpu = history.map((s) => ({ t: s.t ?? 0, v: s.cpu ?? 0 }));
  // In MB, so the axis steps are round MB numbers.
  const memory = history.map((s) => ({ t: s.t ?? 0, v: (s.memory ?? 0) / 1024 ** 2 }));

  return (
    <div className="flex flex-col gap-4">
      <div className={database ? "grid grid-cols-2 gap-4 lg:grid-cols-5" : "grid grid-cols-2 gap-4 lg:grid-cols-4"}>
        <Tile label="Uptime" value={running && snap?.started ? formatDuration(now - snap.started) : "Stopped"} />
        <Tile label="CPU" value={running && last ? `${(last.cpu ?? 0).toFixed(1)} %` : "–"} hint="of the whole machine" />
        <Tile label="Memory" value={running && last ? formatBytes(last.memory ?? 0) : "–"} hint="all its processes" />
        <Tile
          label="Processes"
          value={running ? String(last?.processes ?? snap?.pids.length ?? 0) : "–"}
          hint={running ? (snap?.pids.length ? processHint(snap.pids) : idleHint) : undefined}
        />
        {database && <Tile label="Disk" value={diskLast ? formatBytes(diskLast.bytes ?? 0) : "–"} hint="its data folder" />}
      </div>

      <div className="grid gap-4 xl:grid-cols-2">
        <Card className="gap-2 px-4">
          <h3 className="text-sm font-medium">CPU</h3>
          <LineChart
            points={cpu}
            windowMs={WINDOW_MS}
            now={now}
            minMax={5}
            live={running}
            format={(v) => `${v % 1 ? v.toFixed(1) : v} %`}
            label={`${name} CPU use over the last five minutes`}
          />
        </Card>
        <Card className="gap-2 px-4">
          <h3 className="text-sm font-medium">Memory</h3>
          <LineChart
            points={memory}
            windowMs={WINDOW_MS}
            now={now}
            minMax={16}
            live={running}
            format={formatMb}
            label={`${name} memory use over the last five minutes`}
          />
        </Card>
      </div>

      {database && (
        <Card className="gap-2 px-4">
          <h3 className="text-sm font-medium">Disk</h3>
          <LineChart
            points={diskPoints}
            windowMs={DISK_WINDOW_MS}
            now={now}
            minMax={16}
            live={diskPoints.length > 0}
            format={formatMb}
            label={`${name} data folder size over the last hour`}
          />
        </Card>
      )}

      {idle !== undefined ? (
        !running && <p className="text-sm text-muted-foreground">{idle}</p>
      ) : (
      <Card className="gap-3 px-4">
        <h3 className="text-sm font-medium">Listening on</h3>
        {running && snap?.ports.length ? (
          <div className="flex flex-wrap gap-2">
            {snap.ports.map((p) =>
              database ? (
                <span key={p} className="flex h-8 items-center rounded-md border px-3 font-mono text-sm">
                  127.0.0.1:{p}
                </span>
              ) : (
                <Button key={p} variant="outline" size="sm" onClick={() => openUrl(`http://localhost${p === 80 ? "" : `:${p}`}`)}>
                  <span className="font-mono">{p}</span>
                  <ExternalLink />
                </Button>
              ),
            )}
          </div>
        ) : (
          <p className="text-sm text-muted-foreground">
            {running ? "No open ports yet." : `Start ${name} to see its ports, CPU and memory.`}
          </p>
        )}
      </Card>
      )}
    </div>
  );
}

function Tile({ label, value, hint }: { label: string; value: string; hint?: string }) {
  return (
    <Card size="sm" className="gap-1 px-4">
      <span className="text-xs text-muted-foreground">{label}</span>
      <span className="truncate text-2xl font-semibold tabular-nums">{value}</span>
      <span className="h-4 truncate text-xs text-muted-foreground">{hint}</span>
    </Card>
  );
}

const formatMb = (v: number) => (v >= 1024 ? `${(v / 1024).toFixed(1)} GB` : `${v % 1 ? v.toFixed(1) : v} MB`);

const processHint = (pids: number[]) => (pids.length ? `PID ${pids.slice(0, 4).join(", ")}${pids.length > 4 ? ", …" : ""}` : "");
