import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { ArrowDown, ArrowUp, FileJson, Layers, Pencil, Play, Plus, Rocket, RotateCw, Square, Trash2, TriangleAlert, X } from "lucide-react";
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
import { AutostartSwitch } from "@/components/autostart-switch";
import { ReviewProjectDialog } from "@/components/project-file";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { commands, events, type Group, type GroupInfo, type GroupState, type Member, type MemberAction, type MemberInfo, type Runtime } from "@/lib/bindings";
import { findModule } from "@/lib/modules";
import { errorText, keys, useServices } from "@/lib/queries";
import { isChanging, useServers } from "@/lib/servers";
import { useTasks } from "@/lib/tasks";
import { cn } from "@/lib/utils";
import { IconButton } from "@/views/database/parts";

const DEFAULT = "__default";
const WEB_SERVERS = new Set<Runtime>(["Nginx", "Apache", "FrankenPHP", "OpenLiteSpeed"]);

/** Start order by kind (the same as Rust's `groups::rank`): rows move only within their kind. */
const rank = (m: MemberInfo) => (m.member.kind !== "server" ? 2 : WEB_SERVERS.has(m.runtime) ? 1 : 0);
const kindLabel = (m: MemberInfo) => (m.member.kind === "site" ? "Site" : m.member.kind === "project" ? "Project" : ["Server", "Web server"][rank(m)]);
const iconOf = (runtime: Runtime) => findModule(runtime.toLowerCase())?.icon ?? Rocket;

/** Toasts for the runs no task shows (the start with Essenv, the tray), and fresh data after any run (subscribe once, in App). */
export function useGroupEvents() {
  const qc = useQueryClient();
  useEffect(() => {
    const sub = events.groupFinished.listen(({ payload }) => {
      qc.invalidateQueries({ queryKey: keys.groups });
      // A run from the page shows its own task; the start with Essenv and the tray's runs do not.
      if (!payload.background) return;
      if (payload.failed.length) toast.error(`${payload.group}: ${payload.failed.length} did not ${payload.stopped ? "stop" : "start"}`, { description: payload.failed.join("\n") });
      else toast.success(`${payload.group} ${payload.stopped ? "stopped" : "started"}`);
    });
    return () => void sub.then((unlisten) => unlisten());
  }, [qc]);
}

/** Groups: named stacks of servers, sites and projects that start and stop together. */
export function GroupsView() {
  const qc = useQueryClient();
  const tasks = useTasks();
  // Read again each time the page opens: other pages change what it shows (installed servers,
  // sites, projects, default versions).
  const query = useQuery({ queryKey: keys.groups, queryFn: () => commands.groupsView(), staleTime: 0 });
  const servers = useServers();
  const services = useServices();
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [naming, setNaming] = useState<{ id: string | null; name: string } | null>(null);
  const [deleting, setDeleting] = useState<GroupInfo | null>(null);
  const [reviewing, setReviewing] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const edits = useRef<Promise<unknown>>(Promise.resolve());

  if (!query.data) return query.error ? <p className="p-6 text-sm text-status-error-text">{errorText(query.error)}</p> : null;
  const { groups, candidates } = query.data;
  const selected = groups.find((g) => g.id === selectedId) ?? groups[0] ?? null;

  const apply = async (call: () => Promise<unknown>) => {
    try {
      const view = await call();
      if (view) qc.setQueryData(keys.groups, view);
      return true;
    } catch (e) {
      toast.error(errorText(e));
      return false;
    }
  };
  /** Change a group: one edit after the other, each on what the one before saved, so two quick clicks do
   *  not undo each other. */
  const edit = (id: string, change: (g: Required<Group>) => Partial<Group>) => {
    const next = edits.current.then(() =>
      apply(async () => {
        const g = (await commands.groupsView()).groups.find((x) => x.id === id);
        if (!g) return null;
        const now = { id, name: g.name, members: g.members.map((m) => m.member), with_essenv: g.with_essenv };
        return commands.groupSave({ ...now, ...change(now) });
      }),
    );
    edits.current = next;
    return next;
  };
  /** Live state of a member: servers and projects from their own queries (a site: its server's). */
  const stateOf = (m: MemberInfo) => {
    if (m.member.kind === "project") {
      const s = services.data?.[m.member.id];
      return { running: s?.status === "running", exited: s?.status === "exited", changing: null, version: s?.version ?? null };
    }
    const s = servers.data?.[m.member.kind === "site" ? m.runtime.toLowerCase() : m.member.id];
    const changing = isChanging(s?.state) ? s!.state : null;
    return { running: s?.state === "Running", exited: s?.state === "Exited", changing, version: s?.version ?? null };
  };
  const groupState = (g: GroupInfo): GroupState =>
    g.state === "Stopped" ? "Stopped" : g.members.every((m) => stateOf(m).running) ? "Running" : "Partly";

  const openProject = async () => {
    const dir = await open({ directory: true, title: "A folder with an essenv.json" });
    if (typeof dir === "string") setReviewing(dir);
  };

  const runGroup = async (g: GroupInfo, what: "start" | "stop") => {
    try {
      await tasks.run(`${what === "start" ? "Start" : "Stop"} ${g.name}`, () => (what === "start" ? commands.groupStart(g.id) : commands.groupStop(g.id)));
      toast.success(`${g.name} ${what === "start" ? "started" : "stopped"}`);
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  return (
    <div className="min-h-0 flex-1 overflow-y-auto p-6 [scrollbar-color:var(--border)_transparent] [scrollbar-width:thin]">
      <div className="flex flex-col gap-4">
        <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
          <p className="max-w-xl text-sm text-muted-foreground">
            A group is a stack you start and stop together: e.g. MariaDB + Nginx + a PHP 8.5 site. Several can run at once; stopping one
            leaves what another running group needs, and what you started by hand.
          </p>
          <div className="flex gap-2">
            <Button variant="outline" title="Set a project up from the essenv.json in its folder" onClick={openProject}>
              <FileJson /> Open project
            </Button>
            <Button onClick={() => setNaming({ id: null, name: "" })}>
              <Plus /> New group
            </Button>
          </div>
        </div>
        <ReviewProjectDialog folder={reviewing} onClose={() => setReviewing(null)} />
        <AutostartSwitch />

        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Group</TableHead>
              <TableHead className="w-64">Members</TableHead>
              <TableHead className="w-32">State</TableHead>
              <TableHead className="w-44">Start when Essenv opens</TableHead>
              <TableHead className="w-48" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {groups.length === 0 && (
              <TableRow className="h-14">
                <TableCell colSpan={5} className="text-muted-foreground">
                  <Layers className="mr-2 inline size-4" />
                  No groups yet. New group makes one; then add its servers, sites and projects.
                </TableCell>
              </TableRow>
            )}
            {groups.map((g) => {
              const st = groupState(g);
              return (
                <TableRow key={g.id} className={cn("h-12 cursor-pointer", g.id === selected?.id && "bg-muted")} onClick={() => setSelectedId(g.id)}>
                  <TableCell className="truncate font-medium" title={g.name}>
                    {g.name}
                  </TableCell>
                  <TableCell>
                    <div className="flex items-center gap-1.5 overflow-hidden">
                      {g.members.length === 0 && <span className="text-sm text-muted-foreground">empty</span>}
                      {g.members.slice(0, 8).map((m) => {
                        const Icon = iconOf(m.runtime);
                        return (
                          <Tooltip key={`${m.member.kind}:${m.member.id}`}>
                            <TooltipTrigger asChild>
                              <Icon className={cn("size-4 shrink-0", stateOf(m).running ? "text-status-running-text" : "text-muted-foreground")} />
                            </TooltipTrigger>
                            <TooltipContent>
                              {m.name}
                              {m.language ? ` · ${m.language}` : m.member.version ? ` ${m.member.version}` : ""}
                            </TooltipContent>
                          </Tooltip>
                        );
                      })}
                      {g.members.length > 8 && <span className="text-xs text-muted-foreground">+{g.members.length - 8}</span>}
                    </div>
                  </TableCell>
                  <TableCell className="text-sm">
                    <span className={st === "Running" ? "text-status-running-text" : st === "Partly" ? "text-warning" : "text-muted-foreground"}>
                      {st === "Partly" ? "Partly running" : st}
                    </span>
                  </TableCell>
                  <TableCell onClick={(e) => e.stopPropagation()}>
                    <Switch checked={g.with_essenv} aria-label={`Start ${g.name} when Essenv opens`} onCheckedChange={(on) => edit(g.id, () => ({ with_essenv: on }))} />
                  </TableCell>
                  <TableCell onClick={(e) => e.stopPropagation()}>
                    <div className="flex items-center justify-end gap-1">
                      {st === "Stopped" ? (
                        <Button size="sm" className="w-20" disabled={g.members.length === 0} onClick={() => runGroup(g, "start")}>
                          <Play /> Start
                        </Button>
                      ) : (
                        <Button size="sm" variant="outline" className="w-20" onClick={() => runGroup(g, "stop")}>
                          <Square /> Stop
                        </Button>
                      )}
                      <IconButton label="Rename" onClick={() => setNaming({ id: g.id, name: g.name })}>
                        <Pencil />
                      </IconButton>
                      <IconButton label="Delete group" onClick={() => setDeleting(g)}>
                        <Trash2 />
                      </IconButton>
                    </div>
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>

        {selected && (
          <MembersTable
            group={selected}
            candidates={candidates.filter((c) => !selected.members.some((m) => m.member.kind === c.kind && m.member.id === c.id))}
            stateOf={stateOf}
            busy={busy}
            onEdit={(change) => edit(selected.id, (g) => ({ members: change(g.members) }))}
            onAction={async (m, action) => {
              setBusy(`${m.member.kind}:${m.member.id}`);
              try {
                await commands.groupMemberAction(selected.id, m.member.kind, m.member.id, action);
              } catch (e) {
                toast.error(errorText(e));
              } finally {
                setBusy(null);
              }
            }}
          />
        )}
      </div>

      <Dialog open={naming !== null} onOpenChange={(o) => !o && setNaming(null)}>
        <DialogContent>
          <form
            className="grid gap-4"
            onSubmit={async (e) => {
              e.preventDefault();
              if (!naming) return;
              const g = naming.id ? groups.find((x) => x.id === naming.id) : null;
              const ok = g
                ? await edit(g.id, () => ({ name: naming.name }))
                : await apply(async () => {
                    const view = await commands.groupCreate(naming.name);
                    setSelectedId(view.groups[view.groups.length - 1]?.id ?? null);
                    return view;
                  });
              if (ok) setNaming(null);
            }}
          >
            <DialogHeader>
              <DialogTitle>{naming?.id ? "Rename group" : "New group"}</DialogTitle>
            </DialogHeader>
            <div className="grid gap-1.5">
              <Label htmlFor="group-name">Name</Label>
              <Input id="group-name" value={naming?.name ?? ""} maxLength={40} autoFocus placeholder="e.g. Shop" onChange={(e) => setNaming((n) => n && { ...n, name: e.target.value })} />
            </div>
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => setNaming(null)}>
                Cancel
              </Button>
              <Button type="submit" disabled={!naming?.name.trim()}>
                {naming?.id ? "Rename" : "Create"}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      <AlertDialog open={deleting !== null} onOpenChange={(o) => !o && setDeleting(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete the group {deleting?.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              Its servers, sites and projects stay as they are; only the group goes.
              {deleting && deleting.state !== "Stopped" ? " It is running: it is stopped first (what other running groups need stays)." : ""}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={() => deleting && apply(() => commands.groupDelete(deleting.id))}>Delete</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

type LiveState = { running: boolean; exited: boolean; changing: string | null; version: string | null };

/** The selected group's members: version pick, ports, state, row actions, order, add / remove. */
function MembersTable({
  group,
  candidates,
  stateOf,
  busy,
  onEdit,
  onAction,
}: {
  group: GroupInfo;
  candidates: { kind: Member["kind"]; id: string; name: string; detail: string }[];
  stateOf: (m: MemberInfo) => LiveState;
  busy: string | null;
  onEdit: (change: (members: Member[]) => Member[]) => void;
  onAction: (m: MemberInfo, action: MemberAction) => void;
}) {
  const members = group.members;
  const same = (a: Member) => (b: Member) => a.kind === b.kind && a.id === b.id;
  const add = (value: string) => {
    const at = value.indexOf(":");
    const added: Member = { kind: value.slice(0, at) as Member["kind"], id: value.slice(at + 1), version: null };
    onEdit((now) => (now.some(same(added)) ? now : [...now, added]));
  };
  const move = (m: Member, by: -1 | 1) =>
    onEdit((now) => {
      const n = now.findIndex(same(m));
      if (n < 0 || !now[n + by]) return now;
      const next = [...now];
      [next[n], next[n + by]] = [next[n + by], next[n]];
      return next;
    });

  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <h2 className="truncate font-semibold">{group.name}</h2>
        <Select value="" onValueChange={add} disabled={candidates.length === 0}>
          <SelectTrigger className="w-72" aria-label={`Add to ${group.name}`}>
            <SelectValue placeholder={candidates.length ? "Add a server, site or project…" : "Everything is in the group"} />
          </SelectTrigger>
          <SelectContent>
            {candidates.map((c) => (
              <SelectItem key={`${c.kind}:${c.id}`} value={`${c.kind}:${c.id}`}>
                {c.name}
                <span className="text-muted-foreground"> · {c.detail}</span>
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead className="w-10" />
            <TableHead>Name</TableHead>
            <TableHead className="w-48">Version</TableHead>
            <TableHead className="w-36">State</TableHead>
            <TableHead className="w-44" />
          </TableRow>
        </TableHeader>
        <TableBody>
          {members.length === 0 && (
            <TableRow className="h-14">
              <TableCell colSpan={5} className="text-muted-foreground">
                <Rocket className="mr-2 inline size-4" />
                The group is empty. Add its servers, sites (a site brings its server) and projects.
              </TableCell>
            </TableRow>
          )}
          {members.map((m, n) => {
            const Icon = iconOf(m.runtime);
            const st = stateOf(m);
            const id = `${m.member.kind}:${m.member.id}`;
            const pinned = m.member.version;
            const otherVersion = st.running && pinned && st.version && st.version !== pinned;
            return (
              <TableRow key={id} className="h-14">
                <TableCell>
                  <Icon className={cn("size-4", st.changing ? "text-status-starting-text" : st.running ? "text-status-running-text" : "text-muted-foreground")} />
                </TableCell>
                <TableCell className="truncate" title={m.name}>
                  <div className="truncate font-medium">
                    {m.name}
                    {m.clash && (
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <TriangleAlert className="ml-2 inline size-4 text-warning" aria-label={`Same port as ${m.clash}`} />
                        </TooltipTrigger>
                        <TooltipContent>Uses the same port as {m.clash}: only one of them can run.</TooltipContent>
                      </Tooltip>
                    )}
                  </div>
                  <div className="truncate text-xs text-muted-foreground">
                    {kindLabel(m)} · <span className="font-mono">{m.ports.map((p) => `:${p}`).join(", ")}</span>
                  </div>
                </TableCell>
                <TableCell>
                  {m.versions.length > 0 ? (
                    <Select
                      value={pinned ?? DEFAULT}
                      onValueChange={(v) => onEdit((now) => now.map((p) => (same(m.member)(p) ? { ...p, version: v === DEFAULT ? null : v } : p)))}
                    >
                      <SelectTrigger className="h-8 w-44" aria-label={`${m.name} version`}>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value={DEFAULT}>Default{m.default_version ? ` (${m.default_version})` : ""}</SelectItem>
                        {m.versions.map((v) => (
                          <SelectItem key={v} value={v}>
                            {v}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  ) : (
                    <span className="truncate font-mono text-sm text-muted-foreground">{m.language ?? m.default_version ?? "–"}</span>
                  )}
                </TableCell>
                <TableCell className="truncate text-sm">
                  {st.changing ? (
                    <span className="text-status-starting-text">{st.changing}</span>
                  ) : m.last_error && !st.running ? (
                    <Tooltip>
                      <TooltipTrigger asChild>
                        <span className="text-status-error-text">Did not start</span>
                      </TooltipTrigger>
                      <TooltipContent className="max-w-md">{m.last_error}</TooltipContent>
                    </Tooltip>
                  ) : st.running ? (
                    <span className="text-status-running-text" title={otherVersion ? `running ${st.version}, pinned ${pinned}: Restart switches` : undefined}>
                      {otherVersion ? `Running ${st.version}` : m.member.kind === "site" ? "Served" : "Running"}
                    </span>
                  ) : st.exited ? (
                    <span className="text-status-error-text">Exited</span>
                  ) : (
                    <span className="text-muted-foreground">Stopped</span>
                  )}
                </TableCell>
                <TableCell>
                  <div className="flex justify-end gap-1">
                    {m.member.kind === "site" ? null : st.running ? (
                      <>
                        <IconButton label={otherVersion ? `Restart with ${pinned}` : "Restart"} disabled={busy === id || !!st.changing} onClick={() => onAction(m, "restart")}>
                          <RotateCw />
                        </IconButton>
                        <IconButton label="Stop" disabled={busy === id || !!st.changing} onClick={() => onAction(m, "stop")}>
                          <Square />
                        </IconButton>
                      </>
                    ) : (
                      <IconButton label="Start" disabled={busy === id || !!st.changing} onClick={() => onAction(m, "start")}>
                        <Play />
                      </IconButton>
                    )}
                    <IconButton label="Move up" disabled={n === 0 || rank(members[n - 1]) !== rank(m)} onClick={() => move(m.member, -1)}>
                      <ArrowUp />
                    </IconButton>
                    <IconButton label="Move down" disabled={n === members.length - 1 || rank(members[n + 1]) !== rank(m)} onClick={() => move(m.member, 1)}>
                      <ArrowDown />
                    </IconButton>
                    <IconButton label="Remove from the group" onClick={() => onEdit((now) => now.filter((p) => !same(m.member)(p)))}>
                      <X />
                    </IconButton>
                  </div>
                </TableCell>
              </TableRow>
            );
          })}
        </TableBody>
      </Table>
      {members.some((m) => m.member.kind === "site") && (
        <p className="text-xs text-muted-foreground">A web server serves all of its sites while it runs, also the ones of other groups.</p>
      )}
    </div>
  );
}
