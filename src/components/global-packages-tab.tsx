import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowUpCircle, LoaderCircle, Plus, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { RemoveIconButton } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type PackageAction, type PackageManager } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useTaskRunning, useTasks } from "@/lib/tasks";
import { cn } from "@/lib/utils";

const VERBS: Record<PackageAction, string> = { Install: "Installing", Update: "Updating", Remove: "Removing" };

/** How a manager writes "this exact version": npm `name@1.2.3`, Composer `name:1.2.3`, pip `name==1.2.3`. */
const versionSpec = (manager: PackageManager, name: string, version: string) =>
  manager === "Composer" ? `${name}:${version}` : manager === "Pip" || manager === "UvTool" ? `${name}==${version}` : `${name}@${version}`;

/**
 * Globally installed packages of one package manager: list, update, remove, install by name,
 * and one-click popular packages. `versions` is set for per-version managers (npm, pip).
 */
export function GlobalPackagesTab({
  manager,
  label,
  versions,
  defaultVersion,
  popular,
  emptyVersionsHint,
  example,
}: {
  manager: PackageManager;
  /** Shown in task titles, e.g. "npm". */
  label: string;
  versions?: string[];
  defaultVersion?: string | null;
  popular: string[];
  /** Shown when the runtime has no installed version yet. */
  emptyVersionsHint?: string;
  /** Example in the install box, e.g. "typescript or pnpm@9". */
  example: string;
}) {
  const perVersion = versions !== undefined;
  const [picked, setPicked] = useState<string | null>(null);
  const version = perVersion ? (picked ?? defaultVersion ?? versions[0] ?? null) : null;
  const ready = !perVersion || !!version;

  const list = useQuery({
    queryKey: [...keys.globals, manager, version],
    queryFn: () => commands.listGlobalPackages(manager, version),
    enabled: ready,
  });
  // Asks the registry, can take a while: loaded separately so the list shows right away.
  const outdated = useQuery({
    queryKey: [...keys.globalsOutdated, manager, version],
    queryFn: () => commands.outdatedGlobalPackages(manager, version),
    enabled: ready,
    staleTime: 5 * 60_000,
  });
  const latest = new Map((outdated.data ?? []).map((o) => [o.name, o.latest]));

  const tasks = useTasks();
  const scope = `packages-${manager}-${version}`;
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning(scope) || acting;
  const [name, setName] = useState("");

  const run = async (action: PackageAction, packages: string[]) => {
    if (!packages.length) return;
    setBusy(true);
    const what = packages.length === 1 ? packages[0] : `${packages.length} packages`;
    try {
      await tasks.run(
        `${VERBS[action]} ${what} (${label}${version ? ` · ${version}` : ""})`,
        () => commands.globalPackagesTask(manager, version, action, packages),
        { scope },
      );
      toast.success(`${action === "Remove" ? "Removed" : action === "Update" ? "Updated" : "Installed"} ${what}`);
      if (action === "Install") setName("");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  if (perVersion && versions.length === 0) {
    return <p className="py-16 text-center text-sm text-muted-foreground">{emptyVersionsHint}</p>;
  }

  const packages = list.data ?? [];
  const updatable = packages.filter((p) => !p.bundled && latest.has(p.name)).map((p) => p.name);
  const installed = new Set(packages.map((p) => p.name));

  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-center justify-between gap-4">
        {perVersion ? (
          <Select value={version ?? undefined} onValueChange={setPicked}>
            <SelectTrigger className="w-48">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {versions.map((v) => (
                <SelectItem key={v} value={v}>
                  {v}
                  {v === defaultVersion && <span className="text-muted-foreground">default</span>}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : (
          <span />
        )}
        <div className="flex items-center gap-2">
          {outdated.isFetching && (
            <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <LoaderCircle className="size-3.5 animate-spin" /> Checking for updates…
            </span>
          )}
          <Button size="sm" variant="outline" disabled={busy || updatable.length === 0} onClick={() => run("Update", updatable)}>
            <ArrowUpCircle /> Update all{updatable.length > 0 && ` (${updatable.length})`}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              list.refetch();
              outdated.refetch();
            }}
            disabled={list.isFetching}
          >
            <RefreshCw className={list.isFetching ? "animate-spin" : ""} /> Refresh
          </Button>
        </div>
      </div>

      {list.isError ? (
        <p className="text-sm text-destructive">{errorText(list.error)}</p>
      ) : (
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Package</TableHead>
                <TableHead className="w-40">Installed</TableHead>
                <TableHead className="w-32">Latest</TableHead>
                <TableHead className="w-44" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {list.isPending && (
                <TableRow>
                  <TableCell colSpan={4} className="text-muted-foreground">
                    <span className="flex items-center gap-2">
                      <LoaderCircle className="size-4 animate-spin" /> Loading packages…
                    </span>
                  </TableCell>
                </TableRow>
              )}
              {!list.isPending && packages.length === 0 && (
                <TableRow>
                  <TableCell colSpan={4} className="text-muted-foreground">
                    No global packages yet. Install one below.
                  </TableCell>
                </TableRow>
              )}
              {packages.map((p) => {
                const newer = latest.get(p.name);
                return (
                  <TableRow key={p.name}>
                    <TableCell className="font-medium">
                      {p.name}
                      {p.bundled && <span className="ml-2 text-xs font-normal text-muted-foreground">bundled</span>}
                    </TableCell>
                    <TableCell className="font-mono text-xs">
                      {p.bundled ? (
                        p.version
                      ) : (
                        <VersionPicker
                          manager={manager}
                          name={p.name}
                          current={p.version}
                          disabled={busy}
                          onPick={(v) => run("Install", [versionSpec(manager, p.name, v)])}
                        />
                      )}
                    </TableCell>
                    <TableCell className={cn("font-mono text-xs", newer ? "text-warning" : "text-muted-foreground")}>
                      {newer ?? (outdated.isSuccess ? p.version : "")}
                    </TableCell>
                    <TableCell>
                      <div className="flex justify-end gap-1">
                        {p.bundled ? (
                          <span className="text-xs text-muted-foreground">managed with the runtime</span>
                        ) : (
                          <>
                            {newer && (
                              <Button size="sm" variant="outline" className="w-24" disabled={busy} onClick={() => run("Update", [p.name])}>
                                Update
                              </Button>
                            )}
                            <RemoveIconButton
                              name={p.name}
                              label="Remove"
                              disabled={busy}
                              onRemove={() => run("Remove", [p.name])}
                              confirm={`The global package ${p.name} ${p.version} and its commands are removed${version ? ` from ${label} ${version}` : ""}. You can install it again.`}
                            />
                          </>
                        )}
                      </div>
                    </TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        </Card>
      )}

      <PackageSearch
        manager={manager}
        value={name}
        onChange={setName}
        installed={installed}
        disabled={busy || !ready}
        onInstall={(specs) => run("Install", specs)}
        example={example}
      />

      <div className="flex flex-wrap items-center gap-2">
        <span className="text-sm text-muted-foreground">Popular:</span>
        {popular.map((p) => (
          <Button
            key={p}
            size="xs"
            variant="secondary"
            disabled={busy || installed.has(p) || !ready}
            onClick={() => run("Install", [p])}
          >
            {p}
          </Button>
        ))}
      </div>
    </div>
  );
}

/**
 * Install box with live registry search: suggestions appear while typing (debounced),
 * arrow keys move, Enter installs the highlighted one (or what was typed), Esc closes.
 */
function PackageSearch({
  manager,
  value,
  onChange,
  installed,
  disabled,
  onInstall,
  example,
}: {
  manager: PackageManager;
  value: string;
  onChange: (v: string) => void;
  installed: Set<string>;
  disabled: boolean;
  onInstall: (specs: string[]) => void;
  example: string;
}) {
  const [debounced, setDebounced] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);

  useEffect(() => {
    const t = setTimeout(() => setDebounced(value.trim()), 300);
    return () => clearTimeout(t);
  }, [value]);

  // Searching works with phrases too ("nest cli"); Install without a highlighted hit installs
  // the typed text, split on spaces, so several packages can still be installed at once.
  const searchable = debounced.length >= 2;
  const search = useQuery({
    queryKey: ["package-search", manager, debounced],
    queryFn: () => commands.searchPackages(manager, debounced),
    enabled: searchable,
    staleTime: 60_000,
  });
  const hits = searchable ? (search.data ?? []) : [];
  const show = open && searchable && (hits.length > 0 || search.isFetching);

  // Only the arrow keys pick a hit for Enter. The mouse installs by clicking: a hit that happens to
  // be under the pointer is never what Enter or the Install button take.
  const close = () => {
    setOpen(false);
    setActive(-1);
  };
  const install = (specs: string[]) => {
    if (!specs.length) return;
    close();
    onInstall(specs);
  };

  return (
    <form
      className="flex gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        const hit = show ? hits[active] : undefined;
        if (hit) installed.has(hit.name) || install([hit.name]);
        else install(value.trim().split(/\s+/).filter(Boolean));
      }}
    >
      <div className="relative w-full max-w-md">
        <Input
          value={value}
          onChange={(e) => {
            onChange(e.target.value);
            setActive(-1);
            setOpen(true);
          }}
          onFocus={() => setOpen(true)}
          onBlur={close}
          onKeyDown={(e) => {
            if (!show) return;
            if (e.key === "ArrowDown") {
              e.preventDefault();
              setActive((i) => Math.min(i + 1, hits.length - 1));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setActive((i) => Math.max(i - 1, -1));
            } else if (e.key === "Escape") {
              close();
            }
          }}
          placeholder={`Search or type a package, e.g. ${example}`}
          className="font-mono"
          role="combobox"
          aria-expanded={show}
          aria-autocomplete="list"
        />
        {show && (
          <ul
            role="listbox"
            className="absolute top-full z-50 mt-1 max-h-80 w-full overflow-y-auto rounded-lg border bg-popover p-1 text-popover-foreground shadow-md"
          >
            {search.isFetching && hits.length === 0 && (
              <li className="flex items-center gap-2 px-2 py-1.5 text-sm text-muted-foreground">
                <LoaderCircle className="size-3.5 animate-spin" /> Searching…
              </li>
            )}
            {hits.map((h, i) => (
              <li
                key={h.name}
                role="option"
                aria-selected={i === active}
                // mousedown, not click: runs before the input loses focus and closes the list.
                onMouseDown={(e) => {
                  e.preventDefault();
                  if (!installed.has(h.name)) install([h.name]);
                }}
                className={cn(
                  "cursor-pointer rounded-md px-2 py-1.5 hover:bg-accent hover:text-accent-foreground",
                  i === active && "bg-accent text-accent-foreground",
                  installed.has(h.name) && "cursor-default opacity-60",
                )}
              >
                <div className="flex items-baseline gap-2">
                  <span className="truncate font-mono text-sm font-medium">{h.name}</span>
                  <span className="shrink-0 font-mono text-xs text-muted-foreground">{h.version}</span>
                  {installed.has(h.name) && <span className="ml-auto shrink-0 text-xs text-muted-foreground">installed</span>}
                </div>
                {h.description && <div className="truncate text-xs text-muted-foreground">{h.description}</div>}
              </li>
            ))}
          </ul>
        )}
      </div>
      <Button type="submit" disabled={disabled || !value.trim()}>
        <Plus /> Install
      </Button>
    </form>
  );
}

/**
 * The installed version as a dropdown: opening it loads the published versions, picking one
 * installs that exact version over the current one (same runtime version).
 */
function VersionPicker({
  manager,
  name,
  current,
  disabled,
  onPick,
}: {
  manager: PackageManager;
  name: string;
  current: string;
  disabled: boolean;
  onPick: (version: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const versions = useQuery({
    queryKey: ["package-versions", manager, name],
    queryFn: () => commands.packageVersions(manager, name),
    enabled: open,
    staleTime: 10 * 60_000,
  });
  const plain = current.replace(/^v/, "");
  const list = versions.data ?? [];

  return (
    <Select
      value={plain}
      open={open}
      onOpenChange={setOpen}
      onValueChange={(v) => v !== plain && onPick(v)}
      disabled={disabled}
    >
      <SelectTrigger size="sm" className="h-7 w-32 font-mono text-xs" aria-label={`${name} version`}>
        <SelectValue>{current}</SelectValue>
      </SelectTrigger>
      <SelectContent className="max-h-72">
        {!list.includes(plain) && (
          <SelectItem value={plain} className="font-mono text-xs">
            {current} <span className="text-muted-foreground">installed</span>
          </SelectItem>
        )}
        {versions.isFetching && list.length === 0 && (
          <div className="flex items-center gap-2 px-2 py-1.5 text-xs text-muted-foreground">
            <LoaderCircle className="size-3.5 animate-spin" /> Loading versions…
          </div>
        )}
        {versions.isError && <div className="px-2 py-1.5 text-xs text-destructive">{errorText(versions.error)}</div>}
        {list.map((v) => (
          <SelectItem key={v} value={v} className="font-mono text-xs">
            {v}
            {v === plain && <span className="text-muted-foreground">installed</span>}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
