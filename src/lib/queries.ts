// Data layer: Rust owns the state, TanStack Query caches it, Rust events keep the cache fresh.
import { useEffect } from "react";
import { useMutation, useQuery, useQueryClient, type QueryKey } from "@tanstack/react-query";
import { toast } from "sonner";
import { commands, events, type InstallProgress, type Runtime } from "./bindings";

const MAX_LOG_LINES = 2000;

/** Query keys. The ones without arguments are often a prefix: `[...keys.phpIni, version]`. What
 *  makes a query load again is in `refresh.ts`. */
export const keys = {
  overview: ["overview"] as const,
  services: ["services"] as const,
  projectFiles: ["project-files"] as const,
  projectFileIn: (folder: string) => ["project-file-in", folder] as const,
  projectReview: (folder: string) => ["project-review", folder] as const,
  projectFilePreview: (id: string) => ["project-file-preview", id] as const,
  logs: (id: string) => ["logs", id] as const,
  installs: ["installs"] as const,
  remote: (rt: Runtime) => ["remote", rt] as const,
  hosts: ["hosts"] as const,
  groups: ["groups"] as const,
  autostart: ["autostart"] as const,
  appInfo: ["app-info"] as const,
  dataFolders: ["data-folders"] as const,
  // Runtimes and their tools
  globals: ["globals"] as const,
  globalsOutdated: ["globals-outdated"] as const,
  npm: ["npm"] as const,
  npmrc: ["npmrc"] as const,
  pip: ["pip"] as const,
  uv: ["uv"] as const,
  uvStatus: ["uv-status"] as const,
  venvs: ["venv"] as const,
  pythonConfig: ["python-config"] as const,
  phpOptions: ["php-options"] as const,
  phpIni: ["php-ini"] as const,
  phpQuickSettings: ["php-quick-settings"] as const,
  phpExtensions: ["php-extensions"] as const,
  phpErrorLog: ["php-error-log"] as const,
  composerStatus: ["composer-status"] as const,
  composerConfig: ["composer-config"] as const,
  vcRuntime: ["vc-runtime"] as const,
  androidStatus: ["android-status"] as const,
  androidPackages: ["android-packages"] as const,
  androidSize: ["android-size"] as const,
  flutterStatus: ["flutter-status"] as const,
  flutterRequirements: ["flutter-requirements"] as const,
  gradleCache: ["gradle-cache"] as const,
  gradleProperties: ["gradle-properties"] as const,
  goCaches: ["go-caches"] as const,
  rustStatus: ["rust-status"] as const,
  rustSize: ["rust-size"] as const,
  rustToolchains: ["rust-toolchains"] as const,
  rustUpdates: ["rust-updates"] as const,
  rustParts: ["rust-parts"] as const,
  rustCacheSize: ["rust-cache-size"] as const,
  rustConfig: ["rust-config"] as const,
  // Servers (their status, stats, logs, config and databases: `serverKeys`)
  serverSites: ["server-sites"] as const,
  apacheModules: ["apache-modules"] as const,
  frankenPhpVersion: ["frankenphp-php-version"] as const,
  frankenPhpExtensions: ["frankenphp-extensions"] as const,
  frankenPhpIni: ["frankenphp-ini"] as const,
  openLiteSpeedStatus: ["openlitespeed-status"] as const,
  openLiteSpeedPhp: ["openlitespeed-php"] as const,
  openLiteSpeedPassword: ["openlitespeed-password"] as const,
  phpMyAdmin: ["phpmyadmin"] as const,
  pgAdmin: ["pgadmin"] as const,
  compass: ["compass"] as const,
  redisStatus: ["redis-status"] as const,
  redisPassword: ["redis-password"] as const,
  redisKeys: ["redis-keys"] as const,
  typesenseStatus: ["typesense-status"] as const,
  typesenseKey: ["typesense-api-key"] as const,
  typesenseCollections: ["typesense-collections"] as const,
  meilisearchStatus: ["meilisearch-status"] as const,
  meilisearchKey: ["meilisearch-key"] as const,
  meilisearchIndexes: ["meilisearch-indexes"] as const,
  objstoreStatus: ["objstore-status"] as const,
  objstoreCredentials: ["objstore-credentials"] as const,
  objstoreBuckets: ["objstore-buckets"] as const,
  // WSL
  wslStatus: ["wsl-status"] as const,
  wslDistros: ["wsl-distros"] as const,
  wslConfig: ["wslconfig"] as const,
  wslSettings: ["wsl-settings"] as const,
};

type AppErrorLike = { kind: string; message: string };
const isAppError = (e: unknown): e is AppErrorLike =>
  typeof e === "object" && e !== null && "kind" in e && "message" in e;

/** Kind of a command error ("Network", "Validation", ...), if it is one. */
export const errorKind = (e: unknown): string | null => (isAppError(e) ? e.kind : null);

/** Text for a toast or inline error. Commands reject with `{ kind, message }`. */
export const errorText = (e: unknown): string => {
  if (isAppError(e)) return e.kind === "Network" ? `${e.message} (check your internet connection)` : e.message;
  return e instanceof Error ? e.message : String(e);
};

// ---------------------------------------------------------------- queries

export const useOverview = () => useQuery({ queryKey: keys.overview, queryFn: () => commands.getOverview() });

export const useServices = () =>
  useQuery({
    queryKey: keys.services,
    queryFn: async () => Object.fromEntries((await commands.listServices()).map((s) => [s.id, s])),
  });

export const useLogs = (id: string | null) =>
  useQuery({
    queryKey: keys.logs(id ?? ""),
    queryFn: () => commands.siteLogs(id!),
    enabled: !!id,
    // Kept up to date by log-line events, never refetched on its own.
    staleTime: Infinity,
  });

export const useRemoteVersions = (rt: Runtime) =>
  useQuery({ queryKey: keys.remote(rt), queryFn: () => commands.fetchRemote(rt), staleTime: 10 * 60_000 });

/** The version installs that run now (of every runtime), kept up to date by `install-progress` events. */
export const useInstalls = () => useQuery({ queryKey: keys.installs, queryFn: () => commands.runningInstalls(), staleTime: 0 });

export const useHostsFile = () => useQuery({ queryKey: keys.hosts, queryFn: () => commands.readHosts(), staleTime: 0 });

// ---------------------------------------------------------------- mutations

/**
 * Wraps a Rust command and shows a toast on success/failure. What the command changed loads again
 * through Rust's `data-changed` event (`refresh.ts`); `invalidate` is only for what Rust does not
 * announce.
 */
export function useAction<TArgs extends unknown[], TResult>(
  fn: (...args: TArgs) => Promise<TResult>,
  opts: { success?: string | ((r: TResult, args: TArgs) => string | undefined); invalidate?: QueryKey[] } = {},
) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (args: TArgs) => fn(...args),
    onSuccess: (result, args) => {
      const msg = typeof opts.success === "function" ? opts.success(result, args) : opts.success;
      if (msg) toast.success(msg);
    },
    // A cancel the user asked for is not an error.
    onError: (e) => (errorText(e) === "Cancelled" ? toast.info("Cancelled") : toast.error(errorText(e))),
    onSettled: () => Promise.all((opts.invalidate ?? []).map((queryKey) => qc.invalidateQueries({ queryKey }))),
  });
}

// ---------------------------------------------------------------- events

/** Subscribe once (in App) to Rust events and update the cache. */
export function useBackendEvents() {
  const qc = useQueryClient();
  useEffect(() => {
    const subs = [
      events.installProgress.listen(({ payload: p }) => {
        const running = qc.getQueryData<InstallProgress[]>(keys.installs);
        const same = (i: InstallProgress) => i.runtime === p.runtime && i.version === p.version;
        if (running?.some(same)) qc.setQueryData(keys.installs, running.map((i) => (same(i) ? p : i)));
        // Not listed: just started elsewhere, or an event that comes after the end. Rust knows.
        else if (running) qc.invalidateQueries({ queryKey: keys.installs });
      }),
      events.serviceChanged.listen(() => qc.invalidateQueries({ queryKey: keys.services })),
      events.logLine.listen(({ payload }) => {
        const key = keys.logs(payload.id);
        // Only append if someone has loaded these logs; otherwise the next load fetches them all.
        if (qc.getQueryData(key) === undefined) return;
        qc.setQueryData<string[]>(key, (old = []) => {
          const next = [...old, payload.line];
          return next.length > MAX_LOG_LINES ? next.slice(-MAX_LOG_LINES) : next;
        });
      }),
    ];
    return () => subs.forEach((p) => p.then((unlisten) => unlisten()));
  }, [qc]);
}

/** Open a folder in Explorer. Not the opener plugin's `openPath`: the page has no right to use it. */
export const openFolder = (path: string) => tell(commands.openFolder(path));

/** Say how a small thing went that has no busy state, like opening a window (it must not end the busy
 *  state of a button next to it). */
export async function tell(what: Promise<unknown>, done?: string) {
  try {
    await what;
    if (done) toast.success(done);
  } catch (e) {
    toast.error(errorText(e));
  }
}
