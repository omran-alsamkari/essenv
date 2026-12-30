import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { FolderOpen, LoaderCircle, PackagePlus, Plus, RotateCw } from "lucide-react";
import { toast } from "sonner";
import { open } from "@tauri-apps/plugin-dialog";
import { RemoveIconButton } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type Overview } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useTasks } from "@/lib/tasks";

/** Virtual environments (`.venv`) of Python projects and other folders. */
export function VenvsTab({ overview }: { overview: Overview }) {
  const versions = overview.installed.Python ?? [];
  const projects = overview.config.sites.filter((s) => s.runtime === "Python");
  const [extra, setExtra] = useState<string[]>([]);
  const folders = [
    ...projects.map((p) => ({ name: p.name, folder: p.root, python: p.version })),
    ...extra.filter((f) => !projects.some((p) => p.root === f)).map((f) => ({ name: f.split(/[\\/]/).pop() ?? f, folder: f, python: null })),
  ];

  const pick = async () => {
    const dir = await open({ directory: true });
    if (typeof dir === "string") setExtra((e) => (e.includes(dir) ? e : [...e, dir]));
  };

  if (versions.length === 0) {
    return (
      <p className="py-16 text-center text-sm text-muted-foreground">
        No Python version installed yet. Install one from the Versions tab.
      </p>
    );
  }

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center justify-between gap-4">
        <p className="text-sm text-muted-foreground">
          A <code className="font-mono">.venv</code> keeps a project&apos;s packages separate. Python projects with one run
          inside it automatically.
        </p>
        <Button size="sm" variant="outline" onClick={pick}>
          <FolderOpen /> Other folder…
        </Button>
      </div>
      {folders.length === 0 ? (
        <p className="py-16 text-center text-sm text-muted-foreground">
          No Python projects yet. Add one on the Python projects tab, or choose a folder.
        </p>
      ) : (
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Project</TableHead>
                <TableHead className="w-52">Virtual environment</TableHead>
                <TableHead className="w-96" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {folders.map((f) => (
                <VenvRow
                  key={f.folder}
                  {...f}
                  versions={versions}
                  defaultVersion={f.python ?? overview.config.default_python ?? versions[0]}
                />
              ))}
            </TableBody>
          </Table>
        </Card>
      )}
    </div>
  );
}

function VenvRow({
  name,
  folder,
  versions,
  defaultVersion,
}: {
  name: string;
  folder: string;
  versions: string[];
  defaultVersion: string;
}) {
  const info = useQuery({ queryKey: [...keys.venvs, folder], queryFn: () => commands.venvInfo(folder) });
  const [python, setPython] = useState(versions.includes(defaultVersion) ? defaultVersion : versions[0]);
  const [busy, setBusy] = useState(false);
  const tasks = useTasks();
  const v = info.data;

  const run = async (what: string, fn: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await fn();
      toast.success(what);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const create = () =>
    run(`Created .venv with Python ${python}`, () =>
      tasks.run(`Creating .venv for ${name} (Python ${python})`, () => commands.venvCreate(folder, python)),
    );
  const install = () =>
    run("Dependencies installed", () => tasks.run(`Installing dependencies for ${name}`, () => commands.venvInstall(folder)));
  const remove = () => run(".venv deleted", () => commands.venvDelete(folder));

  return (
    <TableRow className="h-14">
      <TableCell>
        <div className="font-medium">{name}</div>
        <div className="truncate text-xs text-muted-foreground" title={folder}>
          {folder}
        </div>
      </TableCell>
      <TableCell className="text-sm">
        {info.isPending ? (
          <LoaderCircle className="size-4 animate-spin text-muted-foreground" />
        ) : info.isError ? (
          <span className="text-destructive">{errorText(info.error)}</span>
        ) : v?.exists ? (
          <span className="text-success">.venv · Python {v.python ?? "?"}</span>
        ) : (
          <span className="text-muted-foreground">None</span>
        )}
        {v && (v.has_requirements || v.has_pyproject) && (
          <div className="text-xs text-muted-foreground">{v.has_requirements ? "requirements.txt" : "pyproject.toml"}</div>
        )}
      </TableCell>
      <TableCell>
        <div className="flex items-center justify-end gap-1">
          <Select value={python} onValueChange={setPython} disabled={busy}>
            <SelectTrigger size="sm" className="w-28">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {versions.map((ver) => (
                <SelectItem key={ver} value={ver}>
                  {ver}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {v?.exists ? (
            <Button
              size="icon-sm"
              variant="ghost"
              aria-label="Recreate .venv"
              title={`Recreate .venv with Python ${python}`}
              disabled={busy}
              onClick={create}
            >
              <RotateCw />
            </Button>
          ) : (
            <Button size="sm" className="w-28" disabled={busy || !v} onClick={create}>
              <Plus /> Create
            </Button>
          )}
          {v?.exists && (
            <>
              <Button
                size="sm"
                variant="outline"
                disabled={busy || !(v.has_requirements || v.has_pyproject)}
                onClick={install}
                title={v.has_requirements || v.has_pyproject ? undefined : "No requirements.txt or pyproject.toml"}
              >
                <PackagePlus /> Install deps
              </Button>
              <RemoveIconButton
                name={`the .venv of ${name}`}
                label="Delete .venv"
                disabled={busy}
                onRemove={remove}
                confirm={`${folder} loses its virtual environment and every package installed in it. The project's own files stay. You can create it again.`}
              />
            </>
          )}
        </div>
      </TableCell>
    </TableRow>
  );
}
