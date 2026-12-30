import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { FolderOpen, Play, Power, Square, Star, SquareTerminal, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { commands, type Distro } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { formatBytes } from "@/lib/servers";
import { cn } from "@/lib/utils";
import { shutdown } from "./status";

const ownerText = (d: Distro) => (d.owner === "App" ? (d.app ?? "Another app") : d.owner === "Essenv" ? "Essenv" : "Yours");

/** Every WSL distribution: state, version, disk, who made it; start, stop, default, open, remove. */
export function DistrosTab() {
  const distros = useQuery({ queryKey: keys.wslDistros, queryFn: () => commands.wslDistros(), refetchInterval: 5000 });
  const [busy, setBusy] = useState<string | null>(null);
  const [removing, setRemoving] = useState<Distro | null>(null);
  const list = distros.data ?? [];

  const act = async (name: string, what: () => Promise<unknown>, done?: string) => {
    setBusy(name);
    try {
      await what();
      if (done) toast.success(done);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <p className="max-w-3xl text-sm text-muted-foreground">
          The Linux distributions in WSL. Start keeps one running while Essenv is open (WSL stops an idle one after a
          few seconds). Distributions another app made, like Docker Desktop's, belong to that app and are not removed
          here.
        </p>
        <Button variant="outline" onClick={shutdown} disabled={!list.some((d) => d.running)}>
          <Power /> Shut down WSL
        </Button>
      </div>
      <Card className="py-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Distribution</TableHead>
              <TableHead className="w-24">State</TableHead>
              <TableHead className="w-16">WSL</TableHead>
              <TableHead className="w-24">Disk</TableHead>
              <TableHead className="w-36">Made by</TableHead>
              <TableHead className="w-48" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {list.length === 0 && (
              <TableRow className="h-14">
                <TableCell colSpan={6} className="text-center text-muted-foreground">
                  {distros.isPending ? "Loading…" : "No distributions yet."}
                </TableCell>
              </TableRow>
            )}
            {list.map((d) => (
              <TableRow key={d.name} className="h-14">
                <TableCell>
                  <div className="flex min-w-0 flex-col">
                    <span className={cn("truncate font-medium", d.running && "text-status-running-text")}>
                      {d.name}
                      {d.default && <span className="ml-2 text-xs font-normal text-muted-foreground">Default</span>}
                    </span>
                    <span className="truncate text-xs text-muted-foreground" title={d.folder}>
                      {d.folder}
                    </span>
                  </div>
                </TableCell>
                <TableCell className={d.running ? "text-status-running-text" : "text-muted-foreground"}>{d.running ? "Running" : "Stopped"}</TableCell>
                <TableCell className="text-muted-foreground">{d.version}</TableCell>
                <TableCell className="text-muted-foreground tabular-nums">{d.disk_bytes == null ? "–" : formatBytes(d.disk_bytes)}</TableCell>
                <TableCell className="truncate text-muted-foreground">{ownerText(d)}</TableCell>
                <TableCell>
                  <div className="flex justify-end">
                    {d.running ? (
                      <Icon label="Stop" disabled={busy !== null} onClick={() => act(d.name, () => commands.wslStop(d.name))}>
                        <Square />
                      </Icon>
                    ) : (
                      <Icon label="Start" disabled={busy !== null} onClick={() => act(d.name, () => commands.wslStart(d.name))}>
                        <Play />
                      </Icon>
                    )}
                    <Icon
                      label={d.default ? "The default distribution" : "Set as default"}
                      disabled={busy !== null || d.default}
                      onClick={() => act(d.name, () => commands.wslSetDefault(d.name), `${d.name} is the default distribution`)}
                    >
                      <Star />
                    </Icon>
                    <Icon label="Open terminal" onClick={() => act(d.name, () => commands.wslOpenTerminal(d.name))}>
                      <SquareTerminal />
                    </Icon>
                    <Icon label="Open files" onClick={() => act(d.name, () => commands.wslOpenFiles(d.name))}>
                      <FolderOpen />
                    </Icon>
                    <Icon
                      label={d.owner === "App" ? `Belongs to ${d.app}` : "Remove"}
                      disabled={busy !== null || d.owner === "App"}
                      onClick={() => setRemoving(d)}
                    >
                      <Trash2 />
                    </Icon>
                  </div>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </Card>
      <RemoveDialog
        distro={removing}
        onClose={() => setRemoving(null)}
        onRemove={(d, typed) => act(d.name, () => commands.wslRemove(d.name, typed), `${d.name} removed`)}
      />
    </div>
  );
}

/** Removing deletes everything inside the distribution: the name must be typed. */
function RemoveDialog({ distro, onClose, onRemove }: { distro: Distro | null; onClose: () => void; onRemove: (d: Distro, typed: string) => Promise<void> }) {
  const [typed, setTyped] = useState("");
  const close = () => {
    setTyped("");
    onClose();
  };
  return (
    <Dialog open={!!distro} onOpenChange={(o) => !o && close()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Remove {distro?.name}?</DialogTitle>
          <DialogDescription>
            This runs <span className="font-mono">wsl --unregister</span> and deletes everything inside the distribution:
            its files, installed packages and settings. It cannot be undone.
          </DialogDescription>
        </DialogHeader>
        <div className="grid gap-1.5">
          <span className="text-sm">
            Type <span className="font-mono font-medium">{distro?.name}</span> to confirm
          </span>
          <Input value={typed} onChange={(e) => setTyped(e.target.value)} className="font-mono" autoFocus />
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={close}>
            Cancel
          </Button>
          <Button
            variant="destructive"
            disabled={!distro || typed !== distro.name}
            onClick={async () => {
              const d = distro!;
              close();
              await onRemove(d, typed);
            }}
          >
            Remove
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function Icon({ label, disabled, onClick, children }: { label: string; disabled?: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        {/* A span keeps the tooltip working on a disabled button. */}
        <span>
          <Button variant="ghost" size="icon-sm" disabled={disabled} onClick={onClick} aria-label={label}>
            {children}
          </Button>
        </span>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}
