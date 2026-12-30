import { useState, type ReactNode } from "react";
import { ExternalLink, Eraser, FileJson, FolderOpen, Pencil, Play, RotateCw, ScrollText, Square, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { openUrl } from "@tauri-apps/plugin-opener";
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
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { LogViewer } from "@/components/log-viewer";
import { ProjectFileNotice, ReviewProjectDialog, SaveProjectFileDialog, useProjectFiles } from "@/components/project-file";
import { commands, type MemberAction, type Overview, type Runtime, type ServiceInfo, type ServiceStatus, type Site } from "@/lib/bindings";
import { RUNTIME_INFO } from "@/lib/runtimes";
import { openFolder, useAction, useLogs, useServices } from "@/lib/queries";
import { cn } from "@/lib/utils";

/** How many of a project's processes run (its main one included). */
function runningOf(info?: ServiceInfo) {
  const all = info ? [info.status, ...info.processes.map((p) => p.status)] : [];
  return { up: all.filter((s) => s === "running").length, total: all.length };
}

/** Projects of one runtime, with start / stop / logs / edit / delete. */
export function ProjectsTab({
  runtime,
  overview,
  onEdit,
  onNew,
  rowActions,
}: {
  runtime: Runtime;
  overview: Overview;
  onEdit: (site: Site) => void;
  onNew: () => void;
  /** Runtime-specific buttons at the start of each row's actions (Flutter: Requirements). */
  rowActions?: (site: Site) => ReactNode;
}) {
  const projects = overview.config.sites.filter((s) => s.runtime === runtime);
  const info = RUNTIME_INFO[runtime];
  const services = useServices();
  const [logsFor, setLogsFor] = useState<Site | null>(null);
  const [saving, setSaving] = useState<Site | null>(null);
  const [reviewing, setReviewing] = useState<string | null>(null);
  const files = useProjectFiles();
  const [deleting, setDeleting] = useState<Site | null>(null);

  const start = useAction(commands.startSite);
  const stop = useAction(commands.stopSite);
  const restart = useAction(commands.restartSite);
  const remove = useAction(commands.deleteSite, {
    success: (warning) => {
      if (warning) toast.warning(warning);
      return warning ? undefined : "Project deleted";
    },
  });

  if (projects.length === 0) {
    return (
      <div className="flex flex-col items-center gap-3 py-16 text-center text-sm text-muted-foreground">
        No {info.name} projects yet.
        <Button variant="outline" onClick={onNew}>
          Add your first project
        </Button>
      </div>
    );
  }

  return (
    <>
      <Card className="py-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Name</TableHead>
              <TableHead className="w-40">Command</TableHead>
              <TableHead className="w-24">{info.name}</TableHead>
              <TableHead className="w-20">Port</TableHead>
              <TableHead className="w-28">State</TableHead>
              <TableHead className={rowActions ? "w-76" : "w-68"} />
            </TableRow>
          </TableHeader>
          <TableBody>
            {projects.map((p) => {
              const info = services.data?.[p.id];
              const running = info?.status === "running";
              const { up, total } = runningOf(info);
              const more = p.processes ?? [];
              return (
                <TableRow key={p.id} className="h-14">
                  <TableCell>
                    <div className={cn("font-medium", running && "text-status-running-text")}>{p.name}</div>
                    {files[p.id] ? (
                      <ProjectFileNotice file={files[p.id]} onReview={() => setReviewing(p.root)} />
                    ) : (
                      <div className="truncate text-xs text-muted-foreground" title={p.root}>
                        {p.root}
                      </div>
                    )}
                  </TableCell>
                  <TableCell className="font-mono text-xs" title={[p.entry, ...more.map((m) => `${m.name}: ${m.command}`)].join("\n")}>
                    <div className="truncate">{p.entry}</div>
                    {more.length > 0 && <div className="truncate text-muted-foreground">+ {more.map((m) => m.name).join(", ")}</div>}
                  </TableCell>
                  <TableCell className="text-muted-foreground">{info?.version ?? p.version ?? "default"}</TableCell>
                  <TableCell className="font-mono">{p.port}</TableCell>
                  <TableCell>
                    <State info={info} />
                  </TableCell>
                  <TableCell>
                    <div className="flex items-center justify-end">
                      {rowActions?.(p)}
                      <Icon label="Stop" disabled={up === 0} onClick={() => stop.mutate([p.id])}>
                        <Square />
                      </Icon>
                      <Icon label="Restart" disabled={up === 0} onClick={() => restart.mutate([p.id])}>
                        <RotateCw />
                      </Icon>
                      <Icon label="Start" disabled={total > 0 && up === total} onClick={() => start.mutate([p.id])}>
                        <Play />
                      </Icon>
                      <Icon label="Open in browser" disabled={!running} onClick={() => info && openUrl(info.url)}>
                        <ExternalLink />
                      </Icon>
                      <Icon label="Open folder" onClick={() => openFolder(p.root)}>
                        <FolderOpen />
                      </Icon>
                      <Icon label="Logs" onClick={() => setLogsFor(p)}>
                        <ScrollText />
                      </Icon>
                      <Icon label="Save essenv.json" onClick={() => setSaving(p)}>
                        <FileJson />
                      </Icon>
                      <Icon label="Edit" onClick={() => onEdit(p)}>
                        <Pencil />
                      </Icon>
                      <Icon label="Delete" onClick={() => setDeleting(p)}>
                        <Trash2 />
                      </Icon>
                    </div>
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      </Card>

      <LogsDialog key={logsFor?.id} site={projects.find((p) => p.id === logsFor?.id) ?? null} info={logsFor ? services.data?.[logsFor.id] : undefined} onClose={() => setLogsFor(null)} />

      <ReviewProjectDialog folder={reviewing} onClose={() => setReviewing(null)} />
      <SaveProjectFileDialog project={saving} onClose={() => setSaving(null)} />

      <AlertDialog open={!!deleting} onOpenChange={(o) => !o && setDeleting(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete “{deleting?.name}”?</AlertDialogTitle>
            <AlertDialogDescription>
              The project is stopped and removed from Essenv. Your files are not touched.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction variant="destructive" onClick={() => deleting && remove.mutate([deleting.id])}>
              Delete
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

function State({ info }: { info?: ServiceInfo }) {
  const { up, total } = runningOf(info);
  if (info && up > 0 && up < total) {
    const down = [info.status !== "running" ? "main" : null, ...info.processes.filter((p) => p.status !== "running").map((p) => p.name)].filter(Boolean);
    return (
      <span className="text-sm text-warning" title={`Not running: ${down.join(", ")}`}>
        {up} of {total} running
      </span>
    );
  }
  return <ProcessState status={info?.status} exitCode={info?.exitCode} />;
}

function ProcessState({ status, exitCode }: { status?: ServiceStatus; exitCode?: number | null }) {
  if (status === "running") return <span className="text-sm text-status-running-text">Running</span>;
  if (status === "exited") return <span className="text-sm text-destructive">Exited{exitCode != null && ` (${exitCode})`}</span>;
  return <span className="text-sm text-muted-foreground">Stopped</span>;
}

function Icon({
  label,
  disabled,
  onClick,
  children,
}: {
  label: string;
  disabled?: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button variant="ghost" size="icon-sm" disabled={disabled} onClick={onClick} aria-label={label}>
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}

/** The output of a project. One with more processes has a tab for each, to start and stop it alone. */
function LogsDialog({ site, info, onClose }: { site: Site | null; info?: ServiceInfo; onClose: () => void }) {
  const [picked, setPicked] = useState("");
  const processes = info?.processes ?? [];
  const process = processes.find((p) => p.id === picked);
  const id = process?.id ?? site?.id ?? null;
  const logs = useLogs(id);
  const clear = useAction(commands.clearLogs);
  const act = useAction(commands.processAction);
  const status = process ? process.status : info?.status;
  const running = status === "running";
  const run = (action: MemberAction) => site && act.mutate([site.id, process?.name ?? null, action]);
  return (
    <Dialog open={!!site} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-3xl">
        <DialogHeader className="flex-row items-center justify-between pr-8">
          <DialogTitle>{site?.name} logs</DialogTitle>
          <Button size="sm" variant="outline" onClick={() => id && clear.mutate([id])}>
            <Eraser /> Clear
          </Button>
        </DialogHeader>
        {site && processes.length > 0 && (
          <div className="flex items-center justify-between gap-4">
            <Tabs value={id ?? ""} onValueChange={setPicked} className="min-w-0 overflow-x-auto [scrollbar-width:none]">
              <TabsList>
                <TabsTrigger value={site.id}>Main</TabsTrigger>
                {processes.map((p) => (
                  <TabsTrigger key={p.id} value={p.id}>
                    {p.name}
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
            <div className="flex shrink-0 items-center">
              <span className="pr-2">
                <ProcessState status={status} exitCode={process ? process.exitCode : info?.exitCode} />
              </span>
              <Icon label="Stop this process" disabled={!running || act.isPending} onClick={() => run("stop")}>
                <Square />
              </Icon>
              <Icon label="Restart this process" disabled={!running || act.isPending} onClick={() => run("restart")}>
                <RotateCw />
              </Icon>
              <Icon label="Start this process" disabled={running || act.isPending} onClick={() => run("start")}>
                <Play />
              </Icon>
            </div>
          </div>
        )}
        <LogViewer lines={logs.data ?? []} />
      </DialogContent>
    </Dialog>
  );
}
