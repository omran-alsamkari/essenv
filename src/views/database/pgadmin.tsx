import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Download, LoaderCircle } from "lucide-react";
import { SiPostgresql } from "react-icons/si";
import { toast } from "sonner";
import { RemoveButton } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { commands } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useTaskRunning, useTasks } from "@/lib/tasks";

/**
 * Opens pgAdmin for Essenv's PostgreSQL in the browser. The first time it asks to install pgAdmin
 * from PyPI into its own environment, made from a Python 3.10–3.13 of the Python page.
 */
export function PgAdminButton({ running }: { running: boolean }) {
  const tasks = useTasks();
  const status = useQuery({ queryKey: keys.pgAdmin, queryFn: () => commands.pgadminStatus() });
  const [asking, setAsking] = useState(false);
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("pgadmin") || acting;

  const open = async () => {
    setBusy(true);
    try {
      await openUrl(await commands.pgadminOpen());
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
      await tasks.run("Install pgAdmin", commands.pgadminInstall, { scope: "pgadmin" });
      toast.success("pgAdmin installed");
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
        {busy ? <LoaderCircle className="animate-spin" /> : <SiPostgresql />} pgAdmin
      </Button>
      <Dialog open={asking} onOpenChange={setAsking}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Install pgAdmin?</DialogTitle>
            <DialogDescription>
              Installs the newest pgAdmin 4 from PyPI (about 150 MB with what it needs, a few minutes) into its own environment,
              made from a Python 3.10 to 3.13 of the Python page. It runs on 127.0.0.1 only, opens in your browser with
              PostgreSQL already added, stops with PostgreSQL and can be removed here.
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

/** The installed pgAdmin with Update and Remove (nothing when it is not installed). */
export function PgAdminCard() {
  const tasks = useTasks();
  const status = useQuery({ queryKey: keys.pgAdmin, queryFn: () => commands.pgadminStatus() });
  const [acting, setBusy] = useState<"update" | "remove" | null>(null);
  const running = useTaskRunning("pgadmin");
  const busy = acting ?? (running ? "update" : null);
  const s = status.data;
  if (!s) return null;

  const act = async (what: "update" | "remove") => {
    setBusy(what);
    try {
      if (what === "update") await tasks.run("Update pgAdmin", commands.pgadminInstall, { scope: "pgadmin" });
      else await commands.pgadminRemove();
      toast.success(what === "update" ? "pgAdmin is up to date" : "pgAdmin removed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className="text-sm">pgAdmin {s.version}</span>
        <span className={s.python_ok ? "truncate text-xs text-muted-foreground" : "truncate text-xs text-status-error-text"}>
          {s.python_ok
            ? `Runs on Python ${s.python}. Update installs the newest release.`
            : `Its Python (${s.python}) was removed: Update makes its environment again with another Python 3.10–3.13.`}
        </span>
      </div>
      <div className="flex shrink-0 gap-2">
        <Button size="sm" variant="outline" className="w-28" disabled={busy !== null} onClick={() => act("update")}>
          {busy === "update" ? <LoaderCircle className="animate-spin" /> : <Download />} Update
        </Button>
        <RemoveButton
          size="sm"
          name="pgAdmin"
          busy={busy === "remove"}
          disabled={busy !== null}
          onRemove={() => act("remove")}
          confirm="pgAdmin is stopped and deleted with its settings (servers you added, saved queries). The databases stay. You can install it again."
        />
      </div>
    </Card>
  );
}
