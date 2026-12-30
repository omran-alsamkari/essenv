import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Download, LoaderCircle, RefreshCw, Search } from "lucide-react";
import { toast } from "sonner";
import { RemoveIconButton } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type ExtensionState, type PhpExtension } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { cn } from "@/lib/utils";

type Filter = "All" | ExtensionState;

const STATE_LABEL: Record<ExtensionState, string> = {
  Active: "Active",
  Inactive: "Inactive",
  NotInstalled: "Not installed",
};
const STATE_ICON: Record<ExtensionState, string> = { Active: "●", Inactive: "○", NotInstalled: "–" };
const STATE_STYLE: Record<ExtensionState, string> = {
  Active: "text-success",
  Inactive: "text-muted-foreground",
  NotInstalled: "text-muted-foreground/70",
};

/** What the downloadable extensions are for. */
const ABOUT: Record<string, string> = {
  apcu: "In-memory user cache",
  ds: "Efficient data structures",
  igbinary: "Fast binary serializer",
  imagick: "Image processing (ImageMagick)",
  memcached: "Memcached client",
  mongodb: "MongoDB driver",
  msgpack: "MessagePack serializer",
  pcov: "Fast code coverage",
  pdo_sqlsrv: "SQL Server PDO driver",
  redis: "Redis client",
  sqlsrv: "SQL Server driver",
  ssh2: "SSH / SFTP client",
  xdebug: "Debugger and profiler",
  yaml: "YAML parser",
  zstd: "Zstandard compression",
};

/** Extensions of one PHP version, filterable by state, with enable / disable. */
export function ExtensionsTab({ versions, defaultVersion }: { versions: string[]; defaultVersion: string | null }) {
  const [picked, setPicked] = useState<string | null>(null);
  const version = picked ?? defaultVersion ?? versions[0] ?? null;
  const [filter, setFilter] = useState<Filter>("All");
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState<string | null>(null);

  const list = useQuery({
    queryKey: [...keys.phpExtensions, version],
    queryFn: () => commands.phpExtensions(version!),
    enabled: !!version,
  });
  // Asks PECL which builds exist for this PHP line: loaded separately so the list shows right away.
  const available = useQuery({
    queryKey: ["php-available-extensions", version],
    queryFn: () => commands.phpAvailableExtensions(version!),
    enabled: !!version,
    // Asked again when the tab is opened after a check that failed (offline).
    staleTime: (q) => (q.state.data?.some((a) => a.error) ? 0 : 30 * 60_000),
  });
  const downloadable = new Map((available.data ?? []).map((a) => [a.name, a]));

  if (!version) {
    return (
      <p className="py-16 text-center text-sm text-muted-foreground">
        No PHP version installed yet. Install one from the Versions tab.
      </p>
    );
  }

  const all = list.data ?? [];
  const count = (f: Filter) => (f === "All" ? all.length : all.filter((e) => e.state === f).length);
  const shown = all
    .filter((e) => filter === "All" || e.state === filter)
    .filter((e) => e.name.includes(query.trim().toLowerCase()));

  /** Run an extension action. */
  const act = async (ext: PhpExtension, action: () => Promise<string | null | void>, done: string) => {
    setBusy(ext.name);
    try {
      const warning = await action();
      if (warning) toast.warning(`${done}, but PHP reports: ${warning}`);
      else toast.success(`${done}. Restart running PHP projects to apply.`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };
  const toggle = (ext: PhpExtension, enabled: boolean) =>
    act(ext, () => commands.phpToggleExtension(version, ext.name, enabled), `${ext.name} ${enabled ? "enabled" : "disabled"}`);
  const install = (ext: PhpExtension) =>
    act(ext, () => commands.phpInstallExtension(version, ext.name), `${ext.name} installed and enabled`);
  const uninstall = (ext: PhpExtension) =>
    act(ext, () => commands.phpUninstallExtension(version, ext.name), `${ext.name} removed`);

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <Select value={version} onValueChange={setPicked}>
            <SelectTrigger className="w-44">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {versions.map((v) => (
                <SelectItem key={v} value={v}>
                  {v}
                  {v === defaultVersion && <span className="text-muted-foreground">default</span>}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <div className="relative">
            <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search…" className="w-48 pl-8" />
          </div>
        </div>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => {
            list.refetch();
            available.refetch();
          }}
          disabled={list.isFetching || available.isFetching}
        >
          <RefreshCw className={list.isFetching || available.isFetching ? "animate-spin" : ""} /> Refresh
        </Button>
      </div>

      <div className="flex gap-2">
        {(["All", "Active", "Inactive", "NotInstalled"] as Filter[]).map((f) => (
          <Button key={f} size="xs" variant={filter === f ? "default" : "secondary"} onClick={() => setFilter(f)}>
            {f === "All" ? "All" : STATE_LABEL[f]} <span className="opacity-70">{count(f)}</span>
          </Button>
        ))}
        {available.isFetching && (
          <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <LoaderCircle className="size-3.5 animate-spin" /> Checking downloads…
          </span>
        )}
      </div>

      {list.isError ? (
        <p className="text-sm text-destructive">{errorText(list.error)}</p>
      ) : (
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-36">Extension</TableHead>
                <TableHead className="w-32">State</TableHead>
                <TableHead className="w-28">Type</TableHead>
                <TableHead>About</TableHead>
                <TableHead className="w-40" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {list.isPending && (
                <TableRow>
                  <TableCell colSpan={5} className="text-muted-foreground">
                    <span className="flex items-center gap-2">
                      <LoaderCircle className="size-4 animate-spin" /> Loading extensions…
                    </span>
                  </TableCell>
                </TableRow>
              )}
              {shown.map((e) => (
                <TableRow key={e.name}>
                  <TableCell className="font-mono">{e.name}</TableCell>
                  <TableCell className={cn("text-sm", STATE_STYLE[e.state])}>
                    {STATE_ICON[e.state]} {STATE_LABEL[e.state]}
                  </TableCell>
                  <TableCell className="text-sm text-muted-foreground">
                    {e.kind === "BuiltIn"
                      ? "Built in"
                      : e.kind === "Bundled"
                        ? "Bundled"
                        : e.state === "NotInstalled"
                          ? "PECL"
                          : `Downloaded ${e.version ?? ""}`}
                  </TableCell>
                  <TableCell className="text-sm text-muted-foreground">{ABOUT[e.name] ?? ""}</TableCell>
                  <TableCell>
                    <div className="flex items-center justify-end gap-1">
                      {e.kind === "BuiltIn" ? (
                        <span className="text-xs text-muted-foreground">always on</span>
                      ) : e.state === "NotInstalled" ? (
                        <NotInstalledAction
                          checking={available.isPending}
                          latest={downloadable.get(e.name)?.version}
                          error={available.isError ? errorText(available.error) : downloadable.get(e.name)?.error}
                          busy={busy}
                          name={e.name}
                          onInstall={() => install(e)}
                        />
                      ) : (
                        <>
                          <Button
                            size="sm"
                            className="w-32"
                            variant={e.state === "Active" ? "outline" : "default"}
                            disabled={busy !== null}
                            onClick={() => toggle(e, e.state !== "Active")}
                          >
                            {busy === e.name && <LoaderCircle className="animate-spin" />}
                            {e.state === "Active" ? "Disable" : "Enable"}
                          </Button>
                          {e.kind === "Downloaded" && (
                            <RemoveIconButton
                              name={e.name}
                              label="Uninstall"
                              disabled={busy !== null}
                              onRemove={() => uninstall(e)}
                              confirm={`The extension is taken out of PHP ${version}'s php.ini and its DLL is deleted. You can download it again.`}
                            />
                          )}
                        </>
                      )}
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      )}
    </div>
  );
}

/** Install button for a not-installed extension, or why it cannot be installed. */
function NotInstalledAction({
  checking,
  latest,
  error,
  busy,
  name,
  onInstall,
}: {
  checking: boolean;
  latest: string | null | undefined;
  /** PECL could not be asked. */
  error: string | null | undefined;
  busy: string | null;
  name: string;
  onInstall: () => void;
}) {
  if (checking) return <LoaderCircle className="size-4 animate-spin text-muted-foreground" />;
  if (error) {
    return (
      <span className="text-xs text-warning" title={error}>
        Could not check: Refresh
      </span>
    );
  }
  if (!latest) return <span className="text-xs text-muted-foreground">No Windows build for this PHP</span>;
  return (
    <Button size="sm" className="w-32" disabled={busy !== null} onClick={onInstall}>
      {busy === name ? <LoaderCircle className="animate-spin" /> : <Download />}
      Install {latest}
    </Button>
  );
}
