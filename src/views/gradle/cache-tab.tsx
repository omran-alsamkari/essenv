import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleStop, FolderInput, FolderOpen, LoaderCircle, RefreshCw, Trash2 } from "lucide-react";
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
import { commands } from "@/lib/bindings";
import { errorText, keys, openFolder } from "@/lib/queries";
import { useTasks } from "@/lib/tasks";

const size = (bytes: number | null) =>
  bytes == null ? "" : bytes >= 1073741824 ? `${(bytes / 1073741824).toFixed(1)} GB` : `${Math.round(bytes / 1048576)} MB`;

/**
 * What lives in the Gradle user home: Gradle versions downloaded by projects' gradlew, the
 * dependency caches, and the background daemons.
 */
export function CacheTab() {
  const qc = useQueryClient();
  const tasks = useTasks();
  const cache = useQuery({ queryKey: keys.gradleCache, queryFn: () => commands.gradleCache() });
  const [busy, setBusy] = useState<string | null>(null);
  const [confirmClean, setConfirmClean] = useState(false);
  const [confirmMove, setConfirmMove] = useState(false);

  const refresh = () => qc.invalidateQueries({ queryKey: keys.gradleCache });

  const runTask = async (title: string, start: () => Promise<string>) => {
    try {
      await tasks.run(title, start);
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  const remove = async (name: string) => {
    setBusy(name);
    try {
      await commands.gradleRemoveDist(name);
      toast.success(`Removed ${name}`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const data = cache.data;
  return (
    <div className="flex flex-col gap-5">
      <p className="text-sm text-muted-foreground">
        Projects with a Gradle wrapper (gradlew) download their own Gradle version and keep it in the Gradle user
        home, together with every downloaded dependency.
      </p>

      {data && !data.in_essenv && !data.custom && (
        <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="text-sm">Gradle's files are outside Essenv</span>
            <span className="text-xs text-muted-foreground">
              Move them into Essenv's folder so everything Gradle and Flutter download is in one place. Nothing is
              downloaded again.
            </span>
          </div>
          <Button size="sm" className="shrink-0" onClick={() => setConfirmMove(true)}>
            <FolderInput /> Move to Essenv
          </Button>
        </Card>
      )}

      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-2 text-sm">
          <span className="truncate font-mono text-muted-foreground">{data?.home}</span>
          {data && (
            <Button size="icon-sm" variant="ghost" aria-label="Open folder" onClick={() => openFolder(data.home)}>
              <FolderOpen />
            </Button>
          )}
        </div>
        <div className="flex items-center gap-2">
          <Button size="sm" variant="outline" onClick={() => runTask("Stop Gradle daemons", commands.gradleStopDaemons)}>
            <CircleStop /> Stop daemons
          </Button>
          <Button size="sm" variant="ghost" onClick={refresh} disabled={cache.isFetching}>
            <RefreshCw className={cache.isFetching ? "animate-spin" : ""} /> Refresh
          </Button>
        </div>
      </div>

      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">
          Wrapper downloads <span className="text-muted-foreground">{data?.dists.length ?? ""}</span>
        </h3>
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Version</TableHead>
                <TableHead className="w-32">Type</TableHead>
                <TableHead className="w-28">Size</TableHead>
                <TableHead className="w-24" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {cache.isPending && (
                <TableRow>
                  <TableCell colSpan={4} className="text-muted-foreground">
                    <span className="flex items-center gap-2">
                      <LoaderCircle className="size-4 animate-spin" /> Measuring…
                    </span>
                  </TableCell>
                </TableRow>
              )}
              {cache.isError && (
                <TableRow>
                  <TableCell colSpan={4} className="text-destructive">
                    {errorText(cache.error)}
                  </TableCell>
                </TableRow>
              )}
              {data?.dists.length === 0 && (
                <TableRow>
                  <TableCell colSpan={4} className="text-muted-foreground">
                    No Gradle versions downloaded by gradlew.
                  </TableCell>
                </TableRow>
              )}
              {data?.dists.map((d) => (
                <TableRow key={d.name}>
                  <TableCell className="font-mono">{d.version}</TableCell>
                  <TableCell className="text-muted-foreground">{d.kind === "all" ? "all (with sources)" : "bin"}</TableCell>
                  <TableCell className="text-muted-foreground">{size(d.size)}</TableCell>
                  <TableCell>
                    <div className="flex justify-end">
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        aria-label={`Remove ${d.name}`}
                        disabled={busy !== null}
                        onClick={() => remove(d.name)}
                      >
                        {busy === d.name ? <LoaderCircle className="animate-spin" /> : <Trash2 />}
                      </Button>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      </section>

      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">Dependency caches</h3>
        <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
          <div className="flex flex-col gap-0.5">
            <span className="text-sm">{data ? size(data.caches_size) : "…"}</span>
            <span className="text-xs text-muted-foreground">
              Downloaded libraries and build caches. Gradle downloads what a build needs again.
            </span>
          </div>
          <Button size="sm" variant="outline" className="w-28" disabled={!data} onClick={() => setConfirmClean(true)}>
            <Trash2 /> Clean
          </Button>
        </Card>
      </section>

      <AlertDialog open={confirmMove} onOpenChange={setConfirmMove}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Move Gradle's files into Essenv?</AlertDialogTitle>
            <AlertDialogDescription>
              The Gradle daemons are stopped and {data?.home} is moved into Essenv's folder with its wrapper downloads
              and caches (nothing is downloaded again). GRADLE_USER_HOME then points there, for terminals, Android
              Studio and Flutter. Close Android Studio and running builds first.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={() => runTask("Move Gradle's files into Essenv", commands.gradleMoveHome)}>
              Move
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog open={confirmClean} onOpenChange={setConfirmClean}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Clean the Gradle caches?</AlertDialogTitle>
            <AlertDialogDescription>
              The Gradle daemons are stopped and {data ? size(data.caches_size) : "the caches"} of downloaded
              dependencies is deleted. The next build of each project downloads what it needs again.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => runTask("Clean Gradle caches", commands.gradleCleanCaches)}
            >
              Clean
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
