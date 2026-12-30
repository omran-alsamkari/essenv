import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowUpCircle, Download, LoaderCircle, RefreshCw, Trash2 } from "lucide-react";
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
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type Toolchain, type ToolchainAction } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { lineOf } from "@/lib/runtimes";
import { useTasks } from "@/lib/tasks";
import { cn } from "@/lib/utils";

/** Channels move to the newest release on Update; releases (1.xx.y) never change. */
const CHANNELS = [
  { name: "stable", help: "Newest stable release, every 6 weeks" },
  { name: "beta", help: "The next stable release, for testing" },
  { name: "nightly", help: "Built every night, needed by some unstable features" },
];

type Row = { name: string; release: string };

/** rustup toolchains: channels and pinned releases, in the Installed / Not installed layout. */
export function ToolchainsTab() {
  const qc = useQueryClient();
  const tasks = useTasks();
  const installed = useQuery({ queryKey: keys.rustToolchains, queryFn: () => commands.rustToolchains() });
  const releases = useQuery({ queryKey: ["rust-releases"], queryFn: () => commands.rustReleases(), staleTime: 30 * 60_000 });
  const updates = useQuery({ queryKey: keys.rustUpdates, queryFn: () => commands.rustUpdates(), staleTime: 30 * 60_000 });
  // On: the newest patch of each minor release (1.100.1, 1.99.1, ...). Off: every release.
  const [majorsOnly, setMajorsOnly] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  // The default toolchain asks first: removing it changes what cargo uses outside projects.
  const [confirm, setConfirm] = useState<Toolchain | null>(null);

  const list = installed.data ?? [];
  const has = new Set(list.map((t) => t.channel));
  const update = (name: string) => updates.data?.find((u) => u.name === name)?.version;

  let pinned: Row[] = (releases.data ?? [])
    .filter((r) => !has.has(r.version))
    .map((r) => ({ name: r.version, release: `Released ${r.date}` }));
  if (majorsOnly) {
    const seen = new Set<string>();
    pinned = pinned.filter((r) => !seen.has(lineOf(r.name, 2)) && seen.add(lineOf(r.name, 2)));
  }
  const available: Row[] = [
    ...CHANNELS.filter((c) => !has.has(c.name)).map((c) => ({ name: c.name, release: c.help })),
    ...pinned,
  ];

  const others = list.filter((t) => !t.default);
  const next = others.find((t) => t.channel === "stable") ?? others[0];

  const refresh = () => {
    qc.invalidateQueries({ queryKey: keys.rustToolchains });
    qc.invalidateQueries({ queryKey: keys.rustUpdates });
    qc.invalidateQueries({ queryKey: keys.rustStatus });
    qc.invalidateQueries({ queryKey: keys.rustSize });
    qc.invalidateQueries({ queryKey: keys.overview }); // toolchains a project can pick
  };

  /** `label` is the short name shown to the user (stable, 1.99.1), `name` the one rustup gets. */
  const run = async (action: ToolchainAction, name: string, label = name) => {
    const [verb, done] = { Install: ["Install", "Installed"], Update: ["Update", "Updated"], Remove: ["Remove", "Removed"] }[action];
    setBusy(name);
    try {
      await tasks.run(`${verb} Rust ${label}`, () => commands.rustToolchain(action, name));
      toast.success(`${done} Rust ${label}`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const makeDefault = async (name: string, channel: string) => {
    setBusy(name);
    try {
      await commands.rustSetDefault(name);
      toast.success(`Rust ${channel} is now the default`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const message = (cols: number, text: string, spin = false) => (
    <TableRow>
      <TableCell colSpan={cols} className="text-muted-foreground">
        <span className="flex items-center gap-2">
          {spin && <LoaderCircle className="size-4 animate-spin" />} {text}
        </span>
      </TableCell>
    </TableRow>
  );

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-col gap-3">
        <p className="text-sm text-muted-foreground">
          A channel (stable, beta, nightly) moves to the newest release when you update it. A release (1.xx.y) stays as it
          is. A project picks its own toolchain with a rust-toolchain.toml file; everything else uses the default.
        </p>
        <div className="flex items-center justify-end gap-4">
          <div className="flex items-center gap-2">
            <Switch id="rust-majors" checked={majorsOnly} onCheckedChange={setMajorsOnly} />
            <Label htmlFor="rust-majors">Major versions</Label>
          </div>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              refresh();
              releases.refetch();
            }}
            disabled={installed.isFetching || updates.isFetching}
          >
            <RefreshCw className={installed.isFetching || updates.isFetching ? "animate-spin" : ""} /> Refresh
          </Button>
        </div>
      </div>

      {installed.isError && <p className="text-sm text-destructive">{errorText(installed.error)}</p>}

      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">
          Installed <span className="text-muted-foreground">{installed.isSuccess ? list.length : ""}</span>
        </h3>
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-48">Toolchain</TableHead>
                <TableHead>rustc</TableHead>
                <TableHead className="w-24">State</TableHead>
                <TableHead className="w-72" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {installed.isPending && message(4, "Reading the toolchains…", true)}
              {installed.isSuccess && list.length === 0 && message(4, "No toolchain installed. Pick one below.")}
              {list.map((t) => {
                const newer = update(t.name);
                return (
                  <TableRow key={t.name}>
                    <TableCell className="font-mono">{t.channel}</TableCell>
                    <TableCell className="truncate font-mono text-sm text-muted-foreground">
                      {t.rustc ?? "unknown"}
                      {newer && <span className="text-warning"> → {newer}</span>}
                    </TableCell>
                    <TableCell className={cn("text-sm", t.default ? "font-medium text-accent-text" : "text-success")}>
                      {t.default ? "Default" : "Installed"}
                    </TableCell>
                    <TableCell>
                      <div className="flex items-center justify-end gap-1">
                        {newer && (
                          <Button size="sm" variant="outline" className="w-24" disabled={busy !== null} onClick={() => run("Update", t.name, t.channel)}>
                            <ArrowUpCircle /> Update
                          </Button>
                        )}
                        <Button
                          size="sm"
                          variant="outline"
                          className="w-28"
                          disabled={t.default || busy !== null}
                          onClick={() => makeDefault(t.name, t.channel)}
                        >
                          Set as default
                        </Button>
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          aria-label={`Remove ${t.channel}`}
                          disabled={busy !== null}
                          onClick={() => (t.default ? setConfirm(t) : run("Remove", t.name, t.channel))}
                        >
                          {busy === t.name ? <LoaderCircle className="animate-spin" /> : <Trash2 />}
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

      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">
          Not installed <span className="text-muted-foreground">{releases.isSuccess ? available.length : ""}</span>
        </h3>
        {releases.isError && <p className="text-sm text-destructive">{errorText(releases.error)}</p>}
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-48">Toolchain</TableHead>
                <TableHead>Release</TableHead>
                <TableHead className="w-40" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {releases.isPending && message(3, "Reading Rust's release list…", true)}
              {available.map((r) => (
                <TableRow key={r.name}>
                  <TableCell className="font-mono">{r.name}</TableCell>
                  <TableCell className="truncate text-muted-foreground">{r.release}</TableCell>
                  <TableCell>
                    <div className="flex justify-end">
                      <Button size="sm" className="w-28" disabled={busy !== null} onClick={() => run("Install", r.name)}>
                        {busy === r.name ? <LoaderCircle className="animate-spin" /> : <Download />} Install
                      </Button>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      </section>

      <AlertDialog open={confirm !== null} onOpenChange={(open) => !open && setConfirm(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Remove the default toolchain {confirm?.channel}?</AlertDialogTitle>
            <AlertDialogDescription>
              {next
                ? `${next.channel} becomes the default toolchain.`
                : "No toolchain is left: cargo and rustc do not work until you install one from Not installed. To remove Rust completely, use Remove on the rustup tab."}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction variant="destructive" onClick={() => confirm && run("Remove", confirm.name, confirm.channel)}>
              Remove
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
