import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Controller, useForm } from "react-hook-form";
import { zodResolver } from "@hookform/resolvers/zod";
import { z } from "zod";
import { toast } from "sonner";
import { ExternalLink, FolderOpen, Pencil, Plus, Trash2 } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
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
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { commands, type Overview, type ServerSite } from "@/lib/bindings";
import { errorText, keys, openFolder } from "@/lib/queries";

const STATIC = "__static";
/** FrankenPHP sites run its own bundled PHP (the backend's marker). */
const BUNDLED = "bundled";

export const siteUrl = (s: ServerSite) => `http://${s.domain}${s.port === 80 ? "" : `:${s.port}`}`;

/**
 * A web server's sites: a folder served on a domain and port, static or with a PHP version (a pool of
 * that version's php-cgi, started with the server). Saving restarts a running server.
 */
export function SitesTab({
  server,
  name,
  configFile,
  running,
  overview,
}: {
  server: string;
  name: string;
  /** Where the sites are written, e.g. essenv-sites.conf. */
  configFile: string;
  running: boolean;
  overview: Overview;
}) {
  const sites = useQuery({ queryKey: [...keys.serverSites, server], queryFn: () => commands.listServerSites(server) });
  const [editing, setEditing] = useState<{ site: ServerSite; isNew: boolean } | null>(null);
  const [deleting, setDeleting] = useState<ServerSite | null>(null);

  const add = async () => {
    try {
      setEditing({ site: await commands.newServerSite(server), isNew: true });
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  const remove = async (site: ServerSite) => {
    try {
      const warning = await commands.deleteServerSite(site.id);
      if (warning) toast.warning(warning);
      else toast.success(`${site.domain} removed`);
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  const list = sites.data ?? [];
  const franken = server === "frankenphp";
  const ols = server === "openlitespeed";
  /** Servers with their own PHP: the name of that PHP in the form. */
  const ownPhp = franken ? "FrankenPHP's PHP" : ols ? "OpenLiteSpeed's lsphp" : undefined;

  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-start justify-between gap-4">
        <p className="max-w-3xl text-sm text-muted-foreground">
          Each site serves a folder on a domain. <span className="font-mono">*.localhost</span> domains work in every
          browser without a hosts entry.{" "}
          {franken
            ? "PHP sites run on FrankenPHP's own PHP; a worker keeps the app in memory between requests and reloads it when a .php file changes."
            : ols
              ? "PHP sites run on OpenLiteSpeed's lsphp inside WSL. The folders stay on Windows and are served through /mnt/c, which is slower than files inside Linux."
              : `PHP sites get a pool of 4 php-cgi processes of their PHP version, started and stopped with ${name}.`}{" "}
          Essenv writes the sites to <span className="font-mono">{configFile}</span>; your own config stays yours.
        </p>
        <Button onClick={add} className="shrink-0">
          <Plus /> Add site
        </Button>
      </div>

      {list.length === 0 ? (
        <div className="flex flex-col items-center gap-3 py-16 text-center text-sm text-muted-foreground">
          No sites yet.
          <Button variant="outline" onClick={add}>
            Add your first site
          </Button>
        </div>
      ) : (
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Site</TableHead>
                <TableHead className="w-28">PHP</TableHead>
                <TableHead className="w-20">Port</TableHead>
                <TableHead className="w-28">Hosts entry</TableHead>
                <TableHead className="w-40" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {list.map((s) => (
                <TableRow key={s.id} className="h-14">
                  <TableCell>
                    <div className="truncate font-medium">{s.domain}</div>
                    <div className="truncate text-xs text-muted-foreground" title={s.root}>
                      {s.root}
                    </div>
                  </TableCell>
                  <TableCell className="truncate text-muted-foreground" title={s.worker ?? undefined}>
                    {s.php === null ? "Static" : s.php === BUNDLED ? (s.worker ? "Worker" : "On") : s.php}
                  </TableCell>
                  <TableCell className="font-mono">{s.port}</TableCell>
                  <TableCell className="text-muted-foreground">{s.hosts_entry ? "Yes" : "No"}</TableCell>
                  <TableCell>
                    <div className="flex items-center justify-end">
                      <Icon label={running ? "Open in browser" : `Start ${name} to open`} disabled={!running} onClick={() => openUrl(siteUrl(s))}>
                        <ExternalLink />
                      </Icon>
                      <Icon label="Open folder" onClick={() => openFolder(s.root)}>
                        <FolderOpen />
                      </Icon>
                      <Icon label="Edit" onClick={() => setEditing({ site: s, isNew: false })}>
                        <Pencil />
                      </Icon>
                      <Icon label="Remove" onClick={() => setDeleting(s)}>
                        <Trash2 />
                      </Icon>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      )}

      <SiteDialog
        site={editing?.site ?? null}
        isNew={editing?.isNew ?? false}
        name={name}
        running={running}
        phpVersions={ownPhp ? [] : (overview.installed.Php ?? [])}
        franken={franken}
        ownPhp={ownPhp}
        onClose={() => setEditing(null)}
      />

      <AlertDialog open={!!deleting} onOpenChange={(o) => !o && setDeleting(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Remove {deleting?.domain}?</AlertDialogTitle>
            <AlertDialogDescription>
              The site is removed from {name}
              {running && ", which restarts"}. Your files are not touched.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction variant="destructive" onClick={() => deleting && remove(deleting)}>
              Remove
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

const schema = z.object({
  root: z.string().trim().min(1, "Pick the site folder"),
  domain: z
    .string()
    .trim()
    .toLowerCase()
    .regex(/^[a-z0-9-]+(\.[a-z0-9-]+)*$/, "Enter a domain like myapp.localhost"),
  php: z.string(),
  port: z.number({ error: "Enter a port" }).int().min(1).max(65535),
  hosts_entry: z.boolean(),
  worker: z.string().trim(),
});

type FormValues = z.infer<typeof schema>;

function SiteDialog({
  site,
  isNew,
  name,
  running,
  phpVersions,
  franken,
  ownPhp,
  onClose,
}: {
  franken: boolean;
  ownPhp?: string;
  site: ServerSite | null;
  isNew: boolean;
  name: string;
  running: boolean;
  phpVersions: string[];
  onClose: () => void;
}) {
  const { register, control, handleSubmit, setValue, getValues, reset, watch, formState } = useForm<FormValues>({
    resolver: zodResolver(schema),
  });
  const errors = formState.errors;
  const [saving, setSaving] = useState(false);
  const domain = watch("domain") ?? "";
  const php = watch("php");

  useEffect(() => {
    if (site)
      reset({ root: site.root, domain: site.domain, php: site.php ?? STATIC, port: site.port, hosts_entry: site.hosts_entry, worker: site.worker ?? "" });
  }, [site, reset]);

  const browse = async () => {
    const dir = await open({ directory: true });
    if (typeof dir !== "string") return;
    setValue("root", dir, { shouldValidate: true });
    if (!getValues("domain")) {
      const base = (dir.split(/[\\/]/).pop() ?? "").toLowerCase().replace(/[^a-z0-9-]+/g, "-").replace(/^-+|-+$/g, "");
      if (base) setValue("domain", `${base}.localhost`, { shouldValidate: true });
    }
  };

  const onSubmit = async (v: FormValues) => {
    setSaving(true);
    try {
      const isPhp = v.php !== STATIC;
      const warning = await commands.saveServerSite({ ...site!, ...v, php: isPhp ? v.php : null, worker: franken && isPhp && v.worker ? v.worker : null });
      if (warning) toast.warning(warning);
      else toast.success(running ? `Site saved, ${name} restarted` : isNew ? "Site added" : "Site saved");
      onClose();
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setSaving(false);
    }
  };

  const needsHosts = domain !== "" && !domain.endsWith(".localhost");

  return (
    <Dialog open={!!site} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{isNew ? `New ${name} site` : "Edit site"}</DialogTitle>
          <DialogDescription>A folder served on a domain, static or with PHP.</DialogDescription>
        </DialogHeader>

        <form id="site-form" onSubmit={handleSubmit(onSubmit)} className="grid gap-4">
          <Field label="Folder" error={errors.root?.message}>
            <div className="flex gap-2">
              <Input {...register("root")} className="flex-1" />
              <Button type="button" variant="outline" onClick={browse}>
                <FolderOpen /> Browse
              </Button>
            </div>
          </Field>

          <Field label="Domain" error={errors.domain?.message}>
            <Input {...register("domain")} placeholder="myapp.localhost" className="font-mono" />
          </Field>

          <div className="grid grid-cols-2 gap-4">
            <Field label="PHP">
              <Controller
                control={control}
                name="php"
                render={({ field }) => (
                  <Select value={field.value} onValueChange={field.onChange}>
                    <SelectTrigger className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value={STATIC}>Static files only</SelectItem>
                      {ownPhp && <SelectItem value={BUNDLED}>{ownPhp}</SelectItem>}
                      {phpVersions.map((v) => (
                        <SelectItem key={v} value={v}>
                          PHP {v}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                )}
              />
            </Field>
            <Field label="Port" error={errors.port?.message}>
              <Input type="number" {...register("port", { valueAsNumber: true })} />
            </Field>
          </div>

          {franken && php === BUNDLED && (
            <Field label="Worker script (optional)" error={errors.worker?.message}>
              <Input {...register("worker")} placeholder="index.php" className="font-mono" />
              <span className="text-xs text-muted-foreground">
                A .php file in the folder the site serves. Keeps the app in memory between requests; reloads when a .php file changes.
              </span>
            </Field>
          )}

          <div className="flex items-center justify-between gap-4 rounded-lg border p-3">
            <div className="grid gap-0.5">
              <Label htmlFor="site-hosts">Hosts entry</Label>
              <span className="text-xs text-muted-foreground">
                {needsHosts
                  ? "Needed for this domain: adds 127.0.0.1 to the Windows hosts file (Essenv must run as administrator)."
                  : "Not needed for *.localhost domains."}
              </span>
            </div>
            <Controller
              control={control}
              name="hosts_entry"
              render={({ field }) => <Switch id="site-hosts" checked={field.value} onCheckedChange={field.onChange} />}
            />
          </div>
          {!ownPhp && phpVersions.length === 0 && (
            <p className="-mt-2 text-xs text-muted-foreground">Install a PHP version on the PHP page to serve PHP sites.</p>
          )}
        </form>

        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form="site-form" disabled={saving}>
            Save
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function Field({ label, error, children }: { label: string; error?: string; children: React.ReactNode }) {
  return (
    <div className="grid gap-1.5">
      <Label>{label}</Label>
      {children}
      {error && <p className="text-xs text-destructive">{error}</p>}
    </div>
  );
}

function Icon({ label, disabled, onClick, children }: { label: string; disabled?: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        {/* A span keeps the tooltip working on a disabled button. */}
        <span>
          <Button variant="ghost" size="icon-sm" disabled={disabled} onClick={onClick} aria-label={label}>
            {children}
          </Button>
        </span>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}
