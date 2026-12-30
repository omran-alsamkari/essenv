import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Download, LoaderCircle } from "lucide-react";
import { SiPhpmyadmin } from "react-icons/si";
import { toast } from "sonner";
import { RemoveButton } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { commands } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useTaskRunning, useTasks } from "@/lib/tasks";

/**
 * Opens phpMyAdmin for the database `id` in the browser, logged in as root. The first time it asks
 * to download phpMyAdmin (about 16 MB), shared by MariaDB and MySQL.
 */
export function PhpMyAdminButton({ id, running }: { id: string; running: boolean }) {
  const tasks = useTasks();
  const status = useQuery({ queryKey: keys.phpMyAdmin, queryFn: () => commands.phpmyadminStatus() });
  const [asking, setAsking] = useState(false);
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("phpmyadmin") || acting;

  const open = async () => {
    setBusy(true);
    try {
      await openUrl(await commands.phpmyadminOpen(id));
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
      await tasks.run("Install phpMyAdmin", commands.phpmyadminInstall, { scope: "phpmyadmin" });
      toast.success("phpMyAdmin installed");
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
        {busy ? <LoaderCircle className="animate-spin" /> : <SiPhpmyadmin />} phpMyAdmin
      </Button>
      <Dialog open={asking} onOpenChange={setAsking}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Download phpMyAdmin?</DialogTitle>
            <DialogDescription>
              Downloads the newest phpMyAdmin from phpmyadmin.net (about 16 MB) and runs it on your default PHP version, on
              127.0.0.1 only, logged in as root. It stops with the database and can be removed here.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setAsking(false)}>
              Cancel
            </Button>
            <Button onClick={install}>
              <Download /> Download
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}

/** The installed phpMyAdmin version with Update and Remove (nothing when it is not installed). */
export function PhpMyAdminCard() {
  const tasks = useTasks();
  const status = useQuery({ queryKey: keys.phpMyAdmin, queryFn: () => commands.phpmyadminStatus() });
  const [acting, setBusy] = useState<"update" | "remove" | null>(null);
  const running = useTaskRunning("phpmyadmin");
  const busy = acting ?? (running ? "update" : null);
  if (!status.data) return null;

  const act = async (what: "update" | "remove") => {
    setBusy(what);
    try {
      if (what === "update") {
        await tasks.run("Update phpMyAdmin", commands.phpmyadminInstall, { scope: "phpmyadmin" });
      } else {
        await commands.phpmyadminRemove();
      }
      toast.success(what === "update" ? "phpMyAdmin is up to date" : "phpMyAdmin removed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className="text-sm">phpMyAdmin {status.data}</span>
        <span className="truncate text-xs text-muted-foreground">Shared by MariaDB and MySQL. Update downloads the newest release.</span>
      </div>
      <div className="flex shrink-0 gap-2">
        <Button size="sm" variant="outline" className="w-28" disabled={busy !== null} onClick={() => act("update")}>
          {busy === "update" ? <LoaderCircle className="animate-spin" /> : <Download />} Update
        </Button>
        <RemoveButton
          size="sm"
          name="phpMyAdmin"
          busy={busy === "remove"}
          disabled={busy !== null}
          onRemove={() => act("remove")}
          confirm="phpMyAdmin is stopped and deleted, for MariaDB and MySQL. The databases stay. You can download it again."
        />
      </div>
    </Card>
  );
}
