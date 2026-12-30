import { useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Download, FolderOpen, LoaderCircle, RefreshCw, Trash2, X } from "lucide-react";
import { toast } from "sonner";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Label } from "@/components/ui/label";
import { Progress } from "@/components/ui/progress";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type InstallProgress, type Overview, type RemoteVersion, type Runtime } from "@/lib/bindings";
import { errorText, keys, useAction, useInstalls, useRemoteVersions } from "@/lib/queries";
import { compareVersionsDesc, defaultVersion, lineOf, RUNTIME_INFO } from "@/lib/runtimes";
import { cn } from "@/lib/utils";

/** Extra buttons shown next to "Set as default" for an installed version (e.g. PHP certificate). */
export type VersionOptions = (version: string) => ReactNode;

/**
 * Versions of a runtime in two tables: the ones installed on this machine (set as default,
 * open folder, uninstall) and the ones available to install.
 */
export function VersionsTab({
  runtime,
  overview,
  options,
  onUninstalled,
  uninstallHelp = "Everything in this version's folder is deleted, the packages installed into it too. Your projects stay.",
}: {
  runtime: Runtime;
  overview: Overview;
  options?: VersionOptions;
  onUninstalled?: (version: string, left: number) => void;
  /** What goes and what stays, in the question before an uninstall. */
  uninstallHelp?: string;
}) {
  const info = RUNTIME_INFO[runtime];
  const installed = [...(overview.installed[runtime] ?? [])].sort(compareVersionsDesc);
  const current = defaultVersion(overview.config, runtime);
  const remote = useRemoteVersions(runtime);
  // On: only the newest release of each line. Off: every release.
  const [majorsOnly, setMajorsOnly] = useState(true);
  const showNpm = runtime === "Node";
  // The version asked about before it is uninstalled.
  const [removing, setRemoving] = useState<string | null>(null);

  // Rust keeps the running installs: they are still here after leaving the page.
  const qc = useQueryClient();
  const installs = useInstalls().data ?? [];
  const downloads = new Map(installs.filter((i) => i.runtime === runtime).map((i) => [i.version, i]));

  const install = useAction(commands.installVersion, {
    success: (_, [rt, rv]) => `Installed ${RUNTIME_INFO[rt].name} ${rv.version}`,
    // An install that Rust refuses at once announces nothing: take its row's progress away again.
    invalidate: [keys.installs],
  });
  const uninstall = useAction(commands.uninstallVersion);
  const setDefault = useAction(commands.setDefault);

  const remoteByVersion = new Map((remote.data ?? []).map((r) => [r.version, r]));
  let available = remote.data ?? [];
  if (majorsOnly) {
    // Before the installed ones go: next to an installed newest release no older one of its line is offered.
    const seen = new Set<string>();
    const line = (v: string) => lineOf(v, info.lineParts);
    // An older release that is being installed stays listed, with its progress.
    available = available.filter((r) => (!seen.has(line(r.version)) && seen.add(line(r.version))) || downloads.has(r.version));
  }
  available = available.filter((r) => !installed.includes(r.version));

  const startInstall = (rv: RemoteVersion) => {
    const started: InstallProgress = { runtime, version: rv.version, phase: "Download", done: 0, total: null };
    qc.setQueryData<InstallProgress[]>(keys.installs, (old = []) => [...old, started]);
    install.mutate([runtime, rv]);
  };

  const makeDefault = (v: string) =>
    setDefault.mutate([runtime, v], {
      onSuccess: () => toast.success(`${info.name} ${v} is now the default. Open a new terminal to use it.`),
    });

  const remove = (v: string) =>
    uninstall.mutate([runtime, v], {
      onSuccess: () => {
        toast.success(`Uninstalled ${info.name} ${v}`);
        onUninstalled?.(v, installed.length - 1);
      },
    });

  const openFolder = async (v: string) => {
    try {
      await revealItemInDir(await commands.installDir(runtime, v));
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  const release = (r?: RemoteVersion) => [r?.label, r && info.source].filter(Boolean).join(" · ");

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-col gap-3">
        <p className="text-sm text-muted-foreground">{info.defaultHelp}</p>
        <div className="flex items-center justify-end gap-4">
          <div className="flex items-center gap-2">
            <Switch id="majors-only" checked={majorsOnly} onCheckedChange={setMajorsOnly} />
            <Label htmlFor="majors-only">Major versions</Label>
          </div>
          <Button size="sm" variant="ghost" onClick={() => remote.refetch()} disabled={remote.isFetching}>
            <RefreshCw className={remote.isFetching ? "animate-spin" : ""} /> Refresh
          </Button>
        </div>
      </div>

      {/* Installed on this machine */}
      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">
          Installed <span className="text-muted-foreground">{installed.length}</span>
        </h3>
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-32">Version</TableHead>
                <TableHead>Release</TableHead>
                {showNpm && <TableHead className="w-24">npm</TableHead>}
                <TableHead className="w-24">State</TableHead>
                <TableHead className={options ? "w-80" : "w-60"} />
              </TableRow>
            </TableHeader>
            <TableBody>
              {installed.length === 0 && (
                <TableRow>
                  <TableCell colSpan={showNpm ? 5 : 4} className="text-muted-foreground">
                    Nothing installed yet. Pick a version below.
                  </TableCell>
                </TableRow>
              )}
              {installed.map((v) => {
                const r = remoteByVersion.get(v);
                const isDefault = current === v;
                return (
                  <TableRow key={v}>
                    <TableCell className="font-mono">{v}</TableCell>
                    <TableCell className="text-muted-foreground">{release(r)}</TableCell>
                    {showNpm && <TableCell className="font-mono text-xs text-muted-foreground">{r?.npm}</TableCell>}
                    <TableCell className={cn("text-sm", isDefault ? "font-medium text-accent-text" : "text-success")}>
                      {isDefault ? "Default" : "Installed"}
                    </TableCell>
                    <TableCell>
                      <div className="flex items-center justify-end gap-1">
                        {options?.(v)}
                        <Button size="sm" variant="outline" className="w-28" disabled={isDefault} onClick={() => makeDefault(v)}>
                          Set as default
                        </Button>
                        <Button size="icon-sm" variant="ghost" onClick={() => openFolder(v)} aria-label="Open folder">
                          <FolderOpen />
                        </Button>
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          aria-label="Uninstall"
                          disabled={uninstall.isPending}
                          onClick={() => setRemoving(v)}
                        >
                          <Trash2 />
                        </Button>
                      </div>
                    </TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        </Card>
      </section>

      {/* Available to install */}
      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">
          Not installed <span className="text-muted-foreground">{remote.isSuccess ? available.length : ""}</span>
        </h3>
        {remote.isError && (
          <p className="text-sm text-destructive">Could not fetch the version list: {errorText(remote.error)}</p>
        )}
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-32">Version</TableHead>
                <TableHead>Release</TableHead>
                {showNpm && <TableHead className="w-24">npm</TableHead>}
                <TableHead className="w-60" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {remote.isPending && (
                <TableRow>
                  <TableCell colSpan={showNpm ? 4 : 3} className="text-muted-foreground">
                    <span className="flex items-center gap-2">
                      <LoaderCircle className="size-4 animate-spin" /> Fetching versions…
                    </span>
                  </TableCell>
                </TableRow>
              )}
              {available.map((r) => {
                const dl = downloads.get(r.version);
                return (
                  <TableRow key={r.version}>
                    <TableCell className="font-mono">{r.version}</TableCell>
                    <TableCell className="text-muted-foreground">{release(r)}</TableCell>
                    {showNpm && <TableCell className="font-mono text-xs text-muted-foreground">{r.npm}</TableCell>}
                    <TableCell>
                      <div className="flex items-center justify-end gap-2">
                        {dl ? (
                          <>
                            <Progress value={dl.total ? ((dl.done ?? 0) / dl.total) * 100 : 0} className="w-28" />
                            <span className="w-20 truncate text-right text-xs text-muted-foreground">
                              {dl.phase === "Extract"
                                ? `Extracting ${dl.total ? Math.floor(((dl.done ?? 0) / dl.total) * 100) : 0}%`
                                : `${((dl.done ?? 0) / 1048576).toFixed(1)} MB`}
                            </span>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              aria-label={`Cancel installing ${r.version}`}
                              onClick={() => commands.cancelInstall(runtime, r.version).catch((e) => toast.error(errorText(e)))}
                            >
                              <X />
                            </Button>
                          </>
                        ) : (
                          <Button size="sm" className="w-28" onClick={() => startInstall(r)}>
                            <Download /> Install
                          </Button>
                        )}
                      </div>
                    </TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        </Card>
      </section>

      <AlertDialog open={removing !== null} onOpenChange={(open) => !open && setRemoving(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              Uninstall {info.name} {removing}?
            </AlertDialogTitle>
            <AlertDialogDescription>
              {uninstallHelp}
              {removing === current && " It is the default version: pick another default afterwards."}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction variant="destructive" onClick={() => removing && remove(removing)}>
              Uninstall
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
