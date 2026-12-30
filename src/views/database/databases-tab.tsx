import { useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { save, open } from "@tauri-apps/plugin-dialog";
import { Copy, FileCode, FileDown, FileUp, LoaderCircle, Plus, SquareTerminal, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type Database } from "@/lib/bindings";
import { errorText, tell } from "@/lib/queries";
import { formatBytes, serverKeys } from "@/lib/servers";
import { useTasks } from "@/lib/tasks";
import { cn } from "@/lib/utils";
import { IconButton, TypedConfirmDialog } from "./parts";

/** How each server is connected to: URL scheme, Laravel driver, admin user (and what it holds). */
/** `dumps`: Export / Import to a .sql file (not MongoDB: it needs MongoDB's Database Tools). */
export type DbFlavor = { scheme: string; laravel: string; admin: string; unit?: string; dumps?: boolean };

export const MARIADB: DbFlavor = { scheme: "mysql", laravel: "mariadb", admin: "root", dumps: true };
export const MYSQL: DbFlavor = { scheme: "mysql", laravel: "mysql", admin: "root", dumps: true };
export const POSTGRES: DbFlavor = { scheme: "postgresql", laravel: "pgsql", admin: "postgres", dumps: true };
/** No login until a root password is set; Laravel through the mongodb/laravel-mongodb package. */
export const MONGO: DbFlavor = { scheme: "mongodb", laravel: "mongodb", admin: "root", unit: "Collections" };

export const NAME_RULE = /^[A-Za-z0-9_]{1,64}$/;

/**
 * A database server's databases: size and tables, create, drop (typed name), connection string and
 * Laravel .env block, a shell; and the data folder with Remove data.
 */
export function DatabasesTab({ id, name, running, flavor, viewer, footer }: { id: string; name: string; running: boolean; flavor: DbFlavor; viewer?: React.ReactNode; footer?: React.ReactNode }) {
  const info = useQuery({ queryKey: serverKeys.info(id), queryFn: () => commands.databaseInfo(id) });
  const list = useQuery({ queryKey: serverKeys.databases(id), queryFn: () => commands.databaseList(id), enabled: running, refetchInterval: 10_000 });
  const [newName, setNewName] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [dropping, setDropping] = useState<string | null>(null);
  const [removingData, setRemovingData] = useState(false);
  const [importing, setImporting] = useState<{ db: string; file: string } | null>(null);
  const tasks = useTasks();
  const port = info.data?.port ?? 0;
  const hasPassword = !!info.data?.root_password;

  const act = async (key: string, what: () => Promise<unknown>, done?: string) => {
    setBusy(key);
    try {
      await what();
      if (done) toast.success(done);
      return true;
    } catch (e) {
      toast.error(errorText(e));
      return false;
    } finally {
      setBusy(null);
    }
  };

  const create = async (e: FormEvent) => {
    e.preventDefault();
    const n = newName.trim();
    if (await act("create", () => commands.databaseCreate(id, n), `Database ${n} created`)) setNewName("");
  };

  const copy = (text: string, what: string) => {
    navigator.clipboard.writeText(text);
    toast.success(`${what} copied`);
  };
  const mongo = flavor.scheme === "mongodb";
  const password = hasPassword ? ":YOUR_ROOT_PASSWORD" : "";
  const url = (db: string) =>
    mongo
      ? hasPassword
        ? `mongodb://${flavor.admin}${password}@127.0.0.1:${port}/${db}?authSource=admin`
        : `mongodb://127.0.0.1:${port}/${db}`
      : `${flavor.scheme}://${flavor.admin}${password}@127.0.0.1:${port}/${db}`;
  const env = (db: string) =>
    (mongo
      ? [`DB_CONNECTION=${flavor.laravel}`, `MONGODB_URI=${url("")}`, `MONGODB_DATABASE=${db}`]
      : [`DB_CONNECTION=${flavor.laravel}`, "DB_HOST=127.0.0.1", `DB_PORT=${port}`, `DB_DATABASE=${db}`, `DB_USERNAME=${flavor.admin}`, `DB_PASSWORD=${hasPassword ? "YOUR_ROOT_PASSWORD" : ""}`]
    ).join("\n");

  const exportDb = async (db: string) => {
    const day = new Date().toISOString().slice(0, 10);
    const file = await save({ defaultPath: `${db}-${day}.sql`, filters: [{ name: "SQL", extensions: ["sql"] }] });
    if (!file) return;
    await act(`export-${db}`, () => tasks.run(`Export ${db}`, () => commands.databaseExport(id, db, file)), `${db} exported to ${file}`);
  };
  const pickImport = async (db: string) => {
    const file = await open({ multiple: false, directory: false, filters: [{ name: "SQL", extensions: ["sql"] }] });
    if (typeof file === "string") setImporting({ db, file });
  };

  const databases = list.data ?? [];
  const valid = NAME_RULE.test(newName.trim());

  return (
    <div className="flex flex-col gap-4">
      <p className="text-sm text-muted-foreground">
        {name} listens on <span className="font-mono">127.0.0.1:{port}</span> (only this PC).{" "}
        {mongo && !hasPassword ? (
          "No login is needed until you set a root password on the Users tab."
        ) : (
          <>
            Connect as <span className="font-mono">{flavor.admin}</span>
            {hasPassword ? " with the root password you set on the Users tab." : " without a password; set one on the Users tab."}
          </>
        )}
        {info.data?.mongosh && <> Open shell uses mongosh {info.data.mongosh}.</>}
      </p>

      <div className="flex flex-wrap items-center gap-2">
        <form onSubmit={create} className="flex items-center gap-2">
          <Input
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
            placeholder="new_database"
            aria-label="New database name"
            className="w-56 font-mono"
            disabled={!running}
          />
          <Button type="submit" disabled={!running || !valid || busy !== null}>
            {busy === "create" ? <LoaderCircle className="animate-spin" /> : <Plus />} New database
          </Button>
        </form>
        <div className="ml-auto flex gap-2">
          <Button variant="outline" disabled={!running} onClick={() => tell(commands.databaseOpenShell(id, null))}>
            <SquareTerminal /> Open shell
          </Button>
          {viewer}
        </div>
      </div>
      {newName && !valid && <p className="-mt-2 text-xs text-status-error-text">Letters, digits and _ only, at most 64.</p>}

      <Card className="py-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Database</TableHead>
              <TableHead className="w-28">{flavor.unit ?? "Tables"}</TableHead>
              <TableHead className="w-28">Size</TableHead>
              <TableHead className={flavor.dumps ? "w-60" : "w-44"} />
            </TableRow>
          </TableHeader>
          <TableBody>
            {(!running || databases.length === 0) && (
              <TableRow className="h-12">
                <TableCell colSpan={4} className="text-center text-muted-foreground">
                  {!running ? `Start ${name} to see its databases.` : list.isPending ? "Loading…" : list.isError ? errorText(list.error) : "No databases."}
                </TableCell>
              </TableRow>
            )}
            {running &&
              databases.map((d: Database) => (
                <TableRow key={d.name} className="h-12">
                  <TableCell className={cn("truncate font-mono", d.system && "text-muted-foreground")}>
                    {d.name}
                    {d.system && <span className="ml-2 font-sans text-xs">{name}'s own</span>}
                  </TableCell>
                  <TableCell className="text-muted-foreground tabular-nums">{d.tables}</TableCell>
                  <TableCell className="text-muted-foreground tabular-nums">{formatBytes(d.size ?? 0)}</TableCell>
                  <TableCell>
                    <div className="flex justify-end">
                      <IconButton label="Copy connection URL" onClick={() => copy(url(d.name), "Connection URL")}>
                        <Copy />
                      </IconButton>
                      <IconButton label="Copy Laravel .env lines" onClick={() => copy(env(d.name), "Laravel .env lines")}>
                        <FileCode />
                      </IconButton>
                      <IconButton label="Open shell in this database" onClick={() => tell(commands.databaseOpenShell(id, d.name))}>
                        <SquareTerminal />
                      </IconButton>
                      {flavor.dumps && (
                        <>
                          <IconButton label={d.system ? `${name}'s own database` : "Export to a .sql file"} disabled={d.system || busy !== null} onClick={() => exportDb(d.name)}>
                            {busy === `export-${d.name}` ? <LoaderCircle className="animate-spin" /> : <FileDown />}
                          </IconButton>
                          <IconButton label={d.system ? `${name}'s own database` : "Import a .sql file into this database"} disabled={d.system || busy !== null} onClick={() => pickImport(d.name)}>
                            {busy === `import-${d.name}` ? <LoaderCircle className="animate-spin" /> : <FileUp />}
                          </IconButton>
                        </>
                      )}
                      <IconButton label={d.system ? `${name}'s own database` : "Drop"} disabled={d.system || busy !== null} onClick={() => setDropping(d.name)}>
                        <Trash2 />
                      </IconButton>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
          </TableBody>
        </Table>
      </Card>

      {footer}
      <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-sm">Remove data</span>
          <span className="truncate text-xs text-muted-foreground" title={info.data?.data_dir}>
            {info.data?.has_data
              ? `Deletes every database in ${info.data.data_dir}. The next start makes an empty one (root without a password).`
              : "No data folder yet: the first start makes it."}
          </span>
        </div>
        <Button
          size="sm"
          variant="outline"
          className="w-28 shrink-0"
          disabled={running || !info.data?.has_data || busy !== null}
          title={running ? `Stop ${name} first` : undefined}
          onClick={() => setRemovingData(true)}
        >
          {busy === "remove-data" ? <LoaderCircle className="animate-spin" /> : <Trash2 />} Remove
        </Button>
      </Card>

      <Dialog open={importing !== null} onOpenChange={(o) => !o && setImporting(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Import into {importing?.db}?</DialogTitle>
            <DialogDescription className="break-all">
              Runs the SQL in {importing?.file} in the database {importing?.db}. A dump usually drops and makes again the tables it
              contains, so tables with the same names are replaced. It stops at the first error.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setImporting(null)}>
              Cancel
            </Button>
            <Button
              onClick={() => {
                const { db, file } = importing!;
                setImporting(null);
                act(`import-${db}`, () => tasks.run(`Import into ${db}`, () => commands.databaseImport(id, db, file)), `${file} imported into ${db}`);
              }}
            >
              <FileUp /> Import
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <TypedConfirmDialog
        open={dropping !== null}
        title={`Drop ${dropping}?`}
        description={`Deletes the database ${dropping} and every ${mongo ? "collection" : "table"} in it. It cannot be undone.`}
        word={dropping ?? ""}
        action="Drop"
        onClose={() => setDropping(null)}
        onConfirm={() => {
          const d = dropping!;
          return act(`drop-${d}`, () => commands.databaseDrop(id, d), `Database ${d} dropped`);
        }}
      />
      <TypedConfirmDialog
        open={removingData}
        title={`Remove ${name}'s data?`}
        description={`Deletes the data folder with every database and user in it. Versions and ${name}'s config stay. It cannot be undone.`}
        word={name}
        action="Remove data"
        onClose={() => setRemovingData(false)}
        onConfirm={() => act("remove-data", () => commands.databaseRemoveData(id), `${name}'s data removed`)}
      />
    </div>
  );
}
