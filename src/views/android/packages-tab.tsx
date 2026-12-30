import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowUpCircle, Download, LoaderCircle, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { RemoveIconButton } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type SdkAction, type SdkPackage } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { compareVersionsDesc } from "@/lib/runtimes";
import { useTaskRunning, useTasks } from "@/lib/tasks";

/** Package groups, by path prefix. */
const GROUPS = [
  { id: "platforms/", label: "SDK Platforms", help: "One per Android version. Your app's compileSdk picks one." },
  { id: "build-tools/", label: "Build tools", help: "aapt2, d8, apksigner. The Android Gradle plugin picks a version." },
  { id: "platform-tools", label: "Platform tools", help: "adb and fastboot, for connected devices." },
  { id: "cmdline-tools/", label: "Command-line tools", help: "sdkmanager, avdmanager and the android CLI." },
  { id: "ndk/", label: "NDK", help: "For native C/C++ code (also needed by some Flutter plugins)." },
  { id: "cmake/", label: "CMake", help: "Builds native code together with the NDK." },
];

const isPlatform = (p: SdkPackage) => p.path.startsWith("platforms/");
/** API level of a platform ("platforms/android-36.1" -> "36.1"), used for sorting. */
const api = (p: SdkPackage) => p.path.replace("platforms/android-", "");

/** Stable releases only: platforms with a numeric API level, tools without rc / beta / alpha. */
const isStable = (p: SdkPackage) =>
  isPlatform(p) ? /^\d+(\.\d+)?$/.test(api(p)) : !/[a-z]/i.test(p.path.split("/")[1] ?? p.version);

const sortDesc = (a: SdkPackage, b: SdkPackage) =>
  isPlatform(a) && isPlatform(b) ? compareVersionsDesc(api(a), api(b)) : compareVersionsDesc(a.version, b.version);

/** Installed and available SDK packages, grouped like Android Studio's SDK Manager. */
export function PackagesTab() {
  const qc = useQueryClient();
  const tasks = useTasks();
  const packages = useQuery({ queryKey: keys.androidPackages, queryFn: () => commands.androidPackages(), staleTime: 5 * 60_000 });
  const [group, setGroup] = useState(GROUPS[0]);
  // On: stable releases, newest per major version (platforms: every stable API level).
  const [majorsOnly, setMajorsOnly] = useState(true);
  const [acting, setBusy] = useState<string | null>(null);
  const otherTask = useTaskRunning("android");
  // A package's path, or "" while a task started before this page was opened runs.
  const busy = acting ?? (otherTask ? "" : null);

  const all = (packages.data ?? []).filter((p) => p.path.startsWith(group.id));
  const installed = all.filter((p) => p.installed).sort(sortDesc);
  const installedPaths = new Set(installed.map((p) => p.path));
  let available = [...all].sort(sortDesc);
  if (majorsOnly) {
    // Before the installed ones go: next to an installed newest release no older one of its line is offered.
    available = available.filter(isStable);
    if (group.id !== "platforms/") {
      const seen = new Set<string>();
      const major = (p: SdkPackage) => p.version.split(".")[0];
      available = available.filter((p) => !seen.has(major(p)) && seen.add(major(p)));
    }
  }
  available = available.filter((p) => !p.installed && !installedPaths.has(p.path));

  const run = async (action: SdkAction, p: SdkPackage) => {
    const verb = action === "Install" ? "Install" : action === "Update" ? "Update" : "Remove";
    setBusy(p.path);
    try {
      await tasks.run(`${verb} ${p.description || p.path}`, () => commands.androidPackage(action, p.path), { scope: "android" });
      toast.success(`${verb === "Remove" ? "Removed" : verb === "Update" ? "Updated" : "Installed"} ${p.description || p.path}`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const loadingRow = (cols: number) =>
    packages.isPending && (
      <TableRow>
        <TableCell colSpan={cols} className="text-muted-foreground">
          <span className="flex items-center gap-2">
            <LoaderCircle className="size-4 animate-spin" /> Reading the package list…
          </span>
        </TableCell>
      </TableRow>
    );

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          {GROUPS.map((g) => (
            <Button key={g.id} size="xs" variant={group.id === g.id ? "default" : "secondary"} onClick={() => setGroup(g)}>
              {g.label}
            </Button>
          ))}
        </div>
        <p className="text-sm text-muted-foreground">{group.help}</p>
        <div className="flex items-center justify-end gap-4">
          <div className="flex items-center gap-2">
            <Switch id="android-majors" checked={majorsOnly} onCheckedChange={setMajorsOnly} />
            <Label htmlFor="android-majors">Major versions</Label>
          </div>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => qc.invalidateQueries({ queryKey: keys.androidPackages })}
            disabled={packages.isFetching}
          >
            <RefreshCw className={packages.isFetching ? "animate-spin" : ""} /> Refresh
          </Button>
        </div>
      </div>

      {packages.isError && <p className="text-sm text-destructive">{errorText(packages.error)}</p>}

      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">
          Installed <span className="text-muted-foreground">{packages.isSuccess ? installed.length : ""}</span>
        </h3>
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Package</TableHead>
                <TableHead className="w-36">Version</TableHead>
                <TableHead className="w-56">Path</TableHead>
                <TableHead className="w-40" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {loadingRow(4)}
              {packages.isSuccess && installed.length === 0 && (
                <TableRow>
                  <TableCell colSpan={4} className="text-muted-foreground">
                    Nothing installed in this group. Pick one below.
                  </TableCell>
                </TableRow>
              )}
              {installed.map((p) => (
                <TableRow key={p.path}>
                  <TableCell>{p.description}</TableCell>
                  <TableCell className="font-mono text-sm">
                    {p.version}
                    {p.update && <span className="text-warning"> → {p.update}</span>}
                  </TableCell>
                  <TableCell className="font-mono text-xs text-muted-foreground">{p.path}</TableCell>
                  <TableCell>
                    <div className="flex items-center justify-end gap-1">
                      {p.update && (
                        <Button size="sm" variant="outline" className="w-24" disabled={busy !== null} onClick={() => run("Update", p)}>
                          <ArrowUpCircle /> Update
                        </Button>
                      )}
                      <RemoveIconButton
                        name={p.description || p.path}
                        label={`Remove ${p.path}`}
                        busy={busy === p.path}
                        disabled={busy !== null}
                        onRemove={() => run("Remove", p)}
                        confirm={`${p.path} is deleted from the Android SDK. Projects that need it do not build until it is installed again.`}
                      />
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      </section>

      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">
          Not installed <span className="text-muted-foreground">{packages.isSuccess ? available.length : ""}</span>
        </h3>
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Package</TableHead>
                <TableHead className="w-36">Version</TableHead>
                <TableHead className="w-56">Path</TableHead>
                <TableHead className="w-40" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {loadingRow(4)}
              {available.map((p) => (
                <TableRow key={p.path}>
                  <TableCell>{p.description}</TableCell>
                  <TableCell className="font-mono text-sm">{p.version}</TableCell>
                  <TableCell className="font-mono text-xs text-muted-foreground">{p.path}</TableCell>
                  <TableCell>
                    <div className="flex justify-end">
                      <Button size="sm" className="w-28" disabled={busy !== null} onClick={() => run("Install", p)}>
                        {busy === p.path ? <LoaderCircle className="animate-spin" /> : <Download />} Install
                      </Button>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      </section>
    </div>
  );
}
