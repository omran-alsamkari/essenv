// Servers (web servers, databases): state, live CPU / RAM stats and logs.
// Rust owns the state; `server-changed` and `server-stats` events keep these caches fresh.
import { useEffect } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { commands, events, type Sample, type ServerState, type StatsSnapshot } from "./bindings";

/** Samples kept in the charts: five minutes at one a second (the same as Rust keeps). */
export const HISTORY = 300;

export const serverKeys = {
  all: ["servers"] as const,
  stats: (id: string) => ["server-stats", id] as const,
  logs: (id: string) => ["server-logs", id] as const,
  config: (id: string) => ["server-config", id] as const,
  disk: (id: string) => ["database-disk", id] as const,
  databases: (id: string) => ["database-list", id] as const,
  users: (id: string) => ["database-users", id] as const,
  info: (id: string) => ["database-info", id] as const,
};

/** A server on its way up or down: its buttons wait (other servers are free). */
export const isChanging = (state?: ServerState) => state === "Starting" || state === "Stopping";

/** Every server's status by id ("nginx"). */
export const useServers = () =>
  useQuery({
    queryKey: serverKeys.all,
    queryFn: async () => Object.fromEntries((await commands.listServers()).map((s) => [s.id, s])),
  });

/** History from Rust (again every 10 s for the ports), one sample a second from the `server-stats` event. */
export const useServerStats = (id: string) =>
  useQuery({
    queryKey: serverKeys.stats(id),
    queryFn: () => commands.serverStats(id),
    staleTime: Infinity,
    refetchInterval: 10_000,
    refetchIntervalInBackground: true,
  });

export const useServerLogs = (id: string) =>
  useQuery({ queryKey: serverKeys.logs(id), queryFn: () => commands.serverLogs(id), refetchInterval: 2000 });

/** Subscribe once (in App). */
export function useServerEvents() {
  const qc = useQueryClient();
  useEffect(() => {
    const lastFetch = new Map<string, number>();
    const subs = [
      events.serverChanged.listen(({ payload }) => {
        qc.invalidateQueries({ queryKey: serverKeys.all });
        qc.invalidateQueries({ queryKey: serverKeys.stats(payload.id) });
      }),
      events.serverStats.listen(({ payload }) => {
        const key = serverKeys.stats(payload.id);
        const old = qc.getQueryData<StatsSnapshot>(key);
        if (!old) return;
        const history: Sample[] = [...old.history, payload.sample].slice(-HISTORY);
        qc.setQueryData<StatsSnapshot>(key, { ...old, running: true, history });
        // Samples carry only numbers: fetch the processes and ports again when they are not known
        // yet (just started) or the process count changed. setQueryData marks the cache fresh, so
        // without this a snapshot taken before the first sample would stay.
        const stale = !old.running || old.ports.length === 0 || old.pids.length !== payload.sample.processes;
        const now = Date.now();
        if (stale && now - (lastFetch.get(payload.id) ?? 0) > 3000) {
          lastFetch.set(payload.id, now);
          qc.invalidateQueries({ queryKey: key });
        }
      }),
    ];
    return () => subs.forEach((p) => p.then((unlisten) => unlisten()));
  }, [qc]);
}

export const formatBytes = (n: number) => {
  if (n >= 1024 ** 3) return `${(n / 1024 ** 3).toFixed(2)} GB`;
  if (n >= 1024 ** 2) return `${(n / 1024 ** 2).toFixed(1)} MB`;
  return `${Math.round(n / 1024)} KB`;
};

export const formatDuration = (ms: number) => {
  const s = Math.max(0, Math.floor(ms / 1000));
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (d) return `${d}d ${h}h`;
  if (h) return `${h}h ${m}m`;
  if (m) return `${m}m ${s % 60}s`;
  return `${s}s`;
};
