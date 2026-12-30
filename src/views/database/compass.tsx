import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Download, LoaderCircle } from "lucide-react";
import { SiMongodb } from "react-icons/si";
import { toast } from "sonner";
import { RemoveButton } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { commands } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useTaskRunning, useTasks } from "@/lib/tasks";

/**
 * Starts MongoDB Compass connected to Essenv's MongoDB. The first time it asks to download Compass's
 * isolated edition (no telemetry, no update checks).
 */
export function CompassButton({ running }: { running: boolean }) {
  const tasks = useTasks();
  const status = useQuery({ queryKey: keys.compass, queryFn: () => commands.compassStatus() });
  const [asking, setAsking] = useState(false);
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("compass") || acting;

  const open = async () => {
    setBusy(true);
    try {
      await commands.compassOpen();
      toast.success("MongoDB Compass is starting");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const install = async () => {
    setAsking(false);
    setBusy(true);
    try {
      await tasks.run("Install MongoDB Compass", commands.compassInstall, { scope: "compass" });
      toast.success("MongoDB Compass installed");
    } catch (e) {
      toast.error(errorText(e));
      setBusy(false);
      return;
    }
    await open();
  };

  return (
    <>
      <Button variant="outline" disabled={!running || busy || status.isPending} onClick={() => (status.data ? open() : setAsking(true))}>
        {busy ? <LoaderCircle className="animate-spin" /> : <SiMongodb />} Compass
      </Button>
      <Dialog open={asking} onOpenChange={setAsking}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Install MongoDB Compass?</DialogTitle>
            <DialogDescription>
              Downloads MongoDB's own GUI (222 MB, about 540 MB unpacked): the isolated edition, which sends no telemetry and
              checks for no updates. It opens as a desktop app already connected to MongoDB, keeps its settings in Essenv's
              folder and can be removed here.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setAsking(false)}>
              Cancel
            </Button>
            <Button onClick={install}>
              <Download /> Install
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}

/** The installed Compass with Update and Remove (nothing when it is not installed). */
export function CompassCard() {
  const tasks = useTasks();
  const status = useQuery({ queryKey: keys.compass, queryFn: () => commands.compassStatus() });
  const [acting, setBusy] = useState<"update" | "remove" | null>(null);
  const running = useTaskRunning("compass");
  const busy = acting ?? (running ? "update" : null);
  const s = status.data;
  if (!s) return null;

  const act = async (what: "update" | "remove") => {
    setBusy(what);
    try {
      if (what === "update") await tasks.run("Update MongoDB Compass", commands.compassInstall, { scope: "compass" });
      else await commands.compassRemove();
      toast.success(what === "update" ? "MongoDB Compass is up to date" : "MongoDB Compass removed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className="text-sm">MongoDB Compass {s.version}</span>
        <span className="truncate text-xs text-muted-foreground">
          Isolated edition (no telemetry). Update downloads the newest release; close Compass before Update or Remove.
        </span>
      </div>
      <div className="flex shrink-0 gap-2">
        <Button size="sm" variant="outline" className="w-28" disabled={busy !== null} onClick={() => act("update")}>
          {busy === "update" ? <LoaderCircle className="animate-spin" /> : <Download />} Update
        </Button>
        <RemoveButton
          size="sm"
          name="MongoDB Compass"
          busy={busy === "remove"}
          disabled={busy !== null}
          onRemove={() => act("remove")}
          confirm="Compass is deleted with its settings (connections you added, saved queries). The databases stay. Close Compass first. You can install it again."
        />
      </div>
    </Card>
  );
}
