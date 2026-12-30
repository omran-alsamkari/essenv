import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { KeyRound, LoaderCircle, Plus, Trash2, UserRound } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type DbUser } from "@/lib/bindings";
import { errorText } from "@/lib/queries";
import { serverKeys } from "@/lib/servers";
import { cn } from "@/lib/utils";
import { NAME_RULE } from "./databases-tab";
import { IconButton, TypedConfirmDialog } from "./parts";

/** A password Essenv accepts (the backend checks it again). */
const passwordOk = (p: string) => p.length > 0 && p.length <= 128 && !/[\u0000-\u001f\u007f]/.test(p);

/** A database server's users: the root password, new users with rights on databases, change, drop. */
export function UsersTab({ id, name, running, admin }: { id: string; name: string; running: boolean; admin: string }) {
  const info = useQuery({ queryKey: serverKeys.info(id), queryFn: () => commands.databaseInfo(id) });
  const users = useQuery({ queryKey: serverKeys.users(id), queryFn: () => commands.databaseUsers(id), enabled: running });
  const [busy, setBusy] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [passwordFor, setPasswordFor] = useState<DbUser | "root" | null>(null);
  const [dropping, setDropping] = useState<DbUser | null>(null);
  const hasPassword = !!info.data?.root_password;

  const act = async (key: string, what: () => Promise<unknown>, done: string) => {
    setBusy(key);
    try {
      await what();
      toast.success(done);
      return true;
    } catch (e) {
      toast.error(errorText(e));
      return false;
    } finally {
      setBusy(null);
    }
  };

  const list = users.data ?? [];

  return (
    <div className="flex flex-col gap-4">
      <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-sm">
            Root password: <span className={hasPassword ? "text-status-running-text" : "text-muted-foreground"}>{hasPassword ? "set" : "none"}</span>
          </span>
          <span className="text-xs text-muted-foreground">
            {hasPassword
              ? `Essenv keeps it encrypted for your Windows user, so its own actions still log in.`
              : `${admin} has no password; ${name} only takes connections from this PC. Set one if a tool needs it.`}
          </span>
        </div>
        <div className="flex shrink-0 gap-2">
          {hasPassword && (
            <Button
              variant="outline"
              disabled={!running || busy !== null}
              onClick={() => act("root", () => commands.databaseRootPassword(id, null), "Root password removed")}
            >
              Remove password
            </Button>
          )}
          <Button variant="outline" disabled={!running || busy !== null} title={running ? undefined : `Start ${name} first`} onClick={() => setPasswordFor("root")}>
            <KeyRound /> {hasPassword ? "Change root password" : "Set root password"}
          </Button>
        </div>
      </Card>

      <div className="flex items-center justify-between gap-2">
        <p className="text-sm text-muted-foreground">New users get all rights on the databases you pick, and connect from this PC.</p>
        <Button disabled={!running || busy !== null} onClick={() => setCreating(true)}>
          <Plus /> New user
        </Button>
      </div>

      <Card className="py-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead className="w-48">User</TableHead>
              <TableHead className="w-28">Host</TableHead>
              <TableHead>Databases</TableHead>
              <TableHead className="w-24" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {(!running || list.length === 0) && (
              <TableRow className="h-12">
                <TableCell colSpan={4} className="text-center text-muted-foreground">
                  {!running ? `Start ${name} to see its users.` : users.isPending ? "Loading…" : users.isError ? errorText(users.error) : "No users."}
                </TableCell>
              </TableRow>
            )}
            {running &&
              list.map((u) => (
                <TableRow key={`${u.name}@${u.host}`} className="h-12">
                  <TableCell className={cn("truncate font-mono", u.builtin && "text-muted-foreground")}>
                    <span className="flex items-center gap-2">
                      <UserRound className="size-4 shrink-0" />
                      <span className="truncate">{u.name}</span>
                    </span>
                  </TableCell>
                  <TableCell className="truncate font-mono text-muted-foreground">{u.host}</TableCell>
                  <TableCell className="truncate text-muted-foreground">
                    {u.builtin ? `${name}'s own account` : u.databases.length ? <span className="font-mono">{u.databases.join(", ")}</span> : "No databases"}
                  </TableCell>
                  <TableCell>
                    <div className="flex justify-end">
                      <IconButton label={u.builtin ? "Use the root password card" : "Change password"} disabled={u.builtin || busy !== null} onClick={() => setPasswordFor(u)}>
                        <KeyRound />
                      </IconButton>
                      <IconButton label={u.builtin ? `${name}'s own account` : "Drop"} disabled={u.builtin || busy !== null} onClick={() => setDropping(u)}>
                        <Trash2 />
                      </IconButton>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
          </TableBody>
        </Table>
      </Card>

      <NewUserDialog
        id={id}
        open={creating}
        onClose={() => setCreating(false)}
        busy={busy === "create"}
        onCreate={(user, password, dbs) => act("create", () => commands.databaseUserCreate(id, user, password, dbs), `User ${user} created`)}
      />
      <PasswordDialog
        who={passwordFor === "root" ? `${admin} (root)` : passwordFor ? passwordFor.name : ""}
        open={passwordFor !== null}
        onClose={() => setPasswordFor(null)}
        onSave={(p) =>
          passwordFor === "root"
            ? act("root", () => commands.databaseRootPassword(id, p), "Root password set")
            : act("password", () => commands.databaseUserPassword(id, (passwordFor as DbUser).name, (passwordFor as DbUser).host, p), "Password changed")
        }
      />
      <TypedConfirmDialog
        open={dropping !== null}
        title={`Drop ${dropping?.name}?`}
        description={`Deletes the user ${dropping?.name}@${dropping?.host}. Its databases stay.`}
        word={dropping?.name ?? ""}
        action="Drop"
        onClose={() => setDropping(null)}
        onConfirm={() => {
          const u = dropping!;
          return act(`drop-${u.name}`, () => commands.databaseUserDrop(id, u.name, u.host), `User ${u.name} dropped`);
        }}
      />
    </div>
  );
}

function NewUserDialog({
  id,
  open,
  busy,
  onClose,
  onCreate,
}: {
  id: string;
  open: boolean;
  busy: boolean;
  onClose: () => void;
  onCreate: (name: string, password: string, databases: string[]) => Promise<boolean>;
}) {
  const databases = useQuery({ queryKey: serverKeys.databases(id), queryFn: () => commands.databaseList(id), enabled: open });
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [picked, setPicked] = useState<string[]>([]);
  const close = () => {
    setUser("");
    setPassword("");
    setPicked([]);
    onClose();
  };
  const own = (databases.data ?? []).filter((d) => !d.system);
  const valid = NAME_RULE.test(user) && passwordOk(password);
  return (
    <Dialog open={open} onOpenChange={(o) => !o && close()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>New user</DialogTitle>
          <DialogDescription>It gets all rights on the databases you pick.</DialogDescription>
        </DialogHeader>
        <div className="grid gap-3">
          <div className="grid gap-1.5">
            <Label htmlFor="db-user">Name</Label>
            <Input id="db-user" value={user} onChange={(e) => setUser(e.target.value)} className="font-mono" autoFocus />
          </div>
          <div className="grid gap-1.5">
            <Label htmlFor="db-password">Password</Label>
            <Input id="db-password" type="password" value={password} onChange={(e) => setPassword(e.target.value)} />
          </div>
          <div className="grid gap-1.5">
            <span className="text-sm font-medium">Databases</span>
            {own.length === 0 ? (
              <span className="text-sm text-muted-foreground">No databases yet: create one on the Databases tab.</span>
            ) : (
              <div className="grid max-h-40 gap-2 overflow-y-auto">
                {own.map((d) => (
                  <label key={d.name} className="flex items-center gap-2 text-sm">
                    <Checkbox
                      checked={picked.includes(d.name)}
                      onCheckedChange={(c) => setPicked((p) => (c ? [...p, d.name] : p.filter((x) => x !== d.name)))}
                    />
                    <span className="font-mono">{d.name}</span>
                  </label>
                ))}
              </div>
            )}
          </div>
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={close}>
            Cancel
          </Button>
          <Button
            disabled={!valid || busy}
            onClick={async () => {
              if (await onCreate(user, password, picked)) close();
            }}
          >
            {busy && <LoaderCircle className="animate-spin" />} Create user
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function PasswordDialog({ who, open, onClose, onSave }: { who: string; open: boolean; onClose: () => void; onSave: (p: string) => Promise<boolean> }) {
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const close = () => {
    setPassword("");
    setAgain("");
    onClose();
  };
  const valid = passwordOk(password) && password === again;
  return (
    <Dialog open={open} onOpenChange={(o) => !o && close()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>New password for {who}</DialogTitle>
          <DialogDescription>1 to 128 characters.</DialogDescription>
        </DialogHeader>
        <div className="grid gap-3">
          <Input type="password" value={password} onChange={(e) => setPassword(e.target.value)} placeholder="Password" aria-label="Password" autoFocus />
          <Input type="password" value={again} onChange={(e) => setAgain(e.target.value)} placeholder="Again" aria-label="Password again" />
          {again && password !== again && <span className="text-xs text-status-error-text">The two passwords differ.</span>}
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={close}>
            Cancel
          </Button>
          <Button
            disabled={!valid}
            onClick={async () => {
              if (await onSave(password)) close();
            }}
          >
            Save password
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
