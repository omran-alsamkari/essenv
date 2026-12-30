import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { FolderOpen, LoaderCircle, RefreshCw, Trash2 } from "lucide-react";
import { toast } from "sonner";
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
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type GoCache } from "@/lib/bindings";
import { errorText, keys, openFolder } from "@/lib/queries";
import { formatBytes } from "@/lib/servers";
import { useTasks } from "@/lib/tasks";

const CACHES: { which: GoCache; title: string; text: string; again: string }[] = [
  {
    which: "Modules",
    title: "Module cache",
    text: "Every module Go downloaded for your projects and go install (read-only files).",
    again: "The next build of each project downloads its modules again.",
  },
  {
    which: "Build",
    title: "Build cache",
    text: "Compiled packages and test results, so builds and go test are fast.",
    again: "The next builds compile everything again (slower once).",
  },
];

/** Go's module and build caches (sizes, clean) and `go env` as Go sees it. */
export function CachesTab() {
  const qc = useQueryClient();
  const tasks = useTasks();
  const caches = useQuery({ queryKey: keys.goCaches, queryFn: () => commands.goCaches() });
  const [confirm, setConfirm] = useState<(typeof CACHES)[number] | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: keys.goCaches });
  const data = caches.data;

  const clean = async (which: GoCache, title: string) => {
    try {
      await tasks.run(`Clean Go's ${title.toLowerCase()}`, () => commands.goClean(which));
      toast.success(`${title} cleaned`);
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  const folder = (which: GoCache) => (which === "Modules" ? data?.mod_cache : data?.build_cache);
  const bytes = (which: GoCache) => (which === "Modules" ? data?.mod_size : data?.build_size);

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-muted-foreground">
          What Go downloads and compiles, read with Go {data?.version ?? "…"}. Cleaning is safe: Go fetches or builds
          again what a project needs.
        </p>
        <Button size="sm" variant="ghost" onClick={refresh} disabled={caches.isFetching}>
          <RefreshCw className={caches.isFetching ? "animate-spin" : ""} /> Refresh
        </Button>
      </div>

      {caches.isError && <p className="text-sm text-destructive">{errorText(caches.error)}</p>}

      {CACHES.map((c) => (
        <section key={c.which} className="flex flex-col gap-2">
          <h3 className="text-sm font-medium">{c.title}</h3>
          <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
            <div className="flex min-w-0 flex-col gap-0.5">
              <span className="flex items-center gap-2 text-sm">
                {caches.isPending ? (
                  <LoaderCircle className="size-4 animate-spin text-muted-foreground" />
                ) : (
                  formatBytes(bytes(c.which) ?? 0)
                )}
                <span className="truncate font-mono text-xs text-muted-foreground">{folder(c.which)}</span>
              </span>
              <span className="text-xs text-muted-foreground">{c.text}</span>
            </div>
            <div className="flex shrink-0 items-center gap-1">
              <Button
                size="icon-sm"
                variant="ghost"
                aria-label="Open folder"
                disabled={!folder(c.which)}
                onClick={() => openFolder(folder(c.which)!)}
              >
                <FolderOpen />
              </Button>
              <Button size="sm" variant="outline" className="w-28" disabled={!data} onClick={() => setConfirm(c)}>
                <Trash2 /> Clean
              </Button>
            </div>
          </Card>
        </section>
      ))}

      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">go env</h3>
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-56">Variable</TableHead>
                <TableHead>Value</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {data?.env.map((v) => (
                <TableRow key={v.name}>
                  <TableCell className="font-mono">{v.name}</TableCell>
                  <TableCell className="font-mono text-muted-foreground" title={v.value}>
                    {v.value}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      </section>

      <AlertDialog open={confirm !== null} onOpenChange={(o) => !o && setConfirm(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Clean Go's {confirm?.title.toLowerCase()}?</AlertDialogTitle>
            <AlertDialogDescription>
              Deletes {confirm ? formatBytes(bytes(confirm.which) ?? 0) : ""} in {confirm ? folder(confirm.which) : ""}.{" "}
              {confirm?.again}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction variant="destructive" onClick={() => confirm && clean(confirm.which, confirm.title)}>
              Clean
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
