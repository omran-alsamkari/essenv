// What the pages load again when Rust says something changed. Every command and task that changes
// data ends with a `data-changed` event that names it (`Data` in events.rs); this table says which
// queries show it. So a page does not know what other pages cache, and a change made anywhere
// (another page, a task, the tray) shows everywhere.
import { useEffect } from "react";
import { useQueryClient, type QueryKey } from "@tanstack/react-query";
import { events, type Data } from "./bindings";
import { keys } from "./queries";
import { serverKeys } from "./servers";

/** Every query of a per-server or per-project key (a key covers the ones that start with it). */
const every = (key: (id: string) => QueryKey): QueryKey => key("").slice(0, 1);

const CONFIGS = every(serverKeys.config);
const DB_INFO = every(serverKeys.info);
const PHP = [keys.phpOptions, keys.phpIni, keys.phpQuickSettings, keys.phpExtensions, keys.frankenPhpIni, keys.frankenPhpExtensions];
const PACKAGES = [keys.globals, keys.globalsOutdated];
/** The servers in Essenv's own WSL distributions: installed, disk, whether WSL is there. */
const IN_WSL = [keys.redisStatus, keys.typesenseStatus, keys.openLiteSpeedStatus];

const QUERIES: Record<Data, readonly QueryKey[]> = {
  Versions: [
    keys.overview,
    keys.installs,
    keys.services,
    keys.groups,
    keys.npm,
    keys.pip,
    ...PACKAGES,
    ...PHP,
    keys.composerStatus,
    keys.flutterRequirements,
    keys.goCaches,
    // What a server page reads from its version.
    keys.apacheModules,
    keys.frankenPhpVersion,
    keys.pgAdmin,
    DB_INFO,
  ],
  Projects: [keys.overview, keys.services, keys.groups, keys.flutterRequirements, keys.projectFiles],
  ProjectFiles: [keys.projectFiles, every(keys.projectFilePreview)],
  // OpenLiteSpeed keeps its sites in its config file.
  ServerSites: [keys.serverSites, keys.overview, keys.groups, CONFIGS, keys.projectFiles],
  Groups: [keys.groups, keys.autostart, keys.projectFiles],
  // The port is in the config file: the status, the connection texts and the groups show it.
  ServerConfig: [
    CONFIGS,
    DB_INFO,
    keys.groups,
    keys.apacheModules,
    ...IN_WSL,
    keys.redisPassword,
    keys.typesenseKey,
    keys.meilisearchStatus,
    keys.meilisearchKey,
    keys.objstoreStatus,
    keys.objstoreCredentials,
  ],
  ServerData: [
    every(serverKeys.databases),
    every(serverKeys.users),
    every(serverKeys.disk),
    DB_INFO,
    keys.redisKeys,
    keys.typesenseCollections,
    keys.meilisearchIndexes,
    keys.meilisearchStatus,
    keys.objstoreBuckets,
    keys.objstoreStatus,
  ],
  DatabaseTools: [keys.phpMyAdmin, keys.pgAdmin, keys.compass],
  Wsl: [keys.wslStatus, keys.wslDistros, ...IN_WSL],
  Distros: [keys.wslDistros, ...IN_WSL],
  WslServers: [...IN_WSL, CONFIGS, keys.redisPassword, keys.typesenseKey, keys.openLiteSpeedPhp],
  Packages: PACKAGES,
  PackageManagers: [keys.npm, keys.pip, keys.uv, keys.uvStatus, keys.composerStatus],
  Venvs: [keys.venvs],
  Php: PHP,
  VcRuntime: [keys.vcRuntime],
  Android: [keys.androidStatus, keys.androidPackages, keys.androidSize, keys.flutterStatus, keys.flutterRequirements],
  Rust: [keys.rustStatus, keys.rustSize, keys.rustToolchains, keys.rustUpdates, keys.rustParts, keys.rustCacheSize],
  Go: [keys.goCaches],
  Gradle: [keys.gradleCache],
  SettingsFiles: [
    keys.npmrc,
    keys.pythonConfig,
    keys.composerConfig,
    keys.gradleProperties,
    keys.rustConfig,
    keys.wslConfig,
    keys.wslSettings,
  ],
  Logs: [every(keys.logs), every(serverKeys.logs), keys.phpErrorLog, keys.appInfo],
};

/** Subscribe once (in App). Open pages load at once, the others when they open. */
export function useDataEvents() {
  const qc = useQueryClient();
  useEffect(() => {
    const sub = events.dataChanged.listen(({ payload }) => {
      for (const queryKey of new Set(payload.what.flatMap((what) => QUERIES[what]))) qc.invalidateQueries({ queryKey });
    });
    return () => void sub.then((unlisten) => unlisten());
  }, [qc]);
}
