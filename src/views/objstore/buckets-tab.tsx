import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open, save } from "@tauri-apps/plugin-dialog";
import { ChevronRight, Download, File, Folder, Plus, RefreshCw, Trash2, Upload, X } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type Runtime } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { formatBytes, useServers } from "@/lib/servers";
import { useTasks } from "@/lib/tasks";
import { cn } from "@/lib/utils";
import { IconButton, TypedConfirmDialog } from "@/views/database/parts";

/** S3's bucket rules (checked in Rust too). */
const BUCKET_RULE = /^(?!.*\.\.)[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$/;

/** The last part of a key: `img/a.png` -> `a.png`, `img/sub/` -> `sub`. */
const baseName = (key: string) => key.replace(/\/$/, "").split("/").pop() ?? key;
/** S3's UTC time as local `YYYY-MM-DD HH:MM`. */
const day = (iso?: string | null) => {
  const d = iso ? new Date(iso) : null;
  if (!d || Number.isNaN(d.getTime())) return "–";
  const two = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}:${two(d.getMinutes())}`;
};

/** The buckets and objects of a running object storage server, through Essenv's own S3 client. */
export function BucketsTab({ runtime, id, name }: { runtime: Runtime; id: string; name: string }) {
  const qc = useQueryClient();
  const tasks = useTasks();
  const running = useServers().data?.[id]?.state === "Running";
  const key = [...keys.objstoreBuckets, id];
  const [bucket, setBucket] = useState<string | null>(null);
  const [prefix, setPrefix] = useState("");
  const [newName, setNewName] = useState("");
  const [busy, setBusy] = useState(false);
  const [removeBucket, setRemoveBucket] = useState<string | null>(null);
  const [removeObject, setRemoveObject] = useState<string | null>(null);
  const buckets = useQuery({ queryKey: [...key, "list"], queryFn: () => commands.objstoreBuckets(runtime), enabled: running, retry: false });
  const objects = useQuery({
    queryKey: [...key, "objects", bucket, prefix],
    queryFn: () => commands.objstoreObjects(runtime, bucket!, prefix),
    enabled: running && bucket !== null,
    retry: false,
  });

  if (!running) return <p className="py-16 text-center text-sm text-muted-foreground">Start {name} to see its buckets.</p>;

  const refresh = () => qc.invalidateQueries({ queryKey: key });
  const pick = (b: string | null) => {
    setBucket(b);
    setPrefix("");
  };
  const create = async () => {
    const n = newName.trim();
    setBusy(true);
    try {
      await commands.objstoreCreateBucket(runtime, n);
      toast.success(`Made bucket ${n}`);
      setNewName("");
      pick(n);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const upload = async () => {
    const file = await open({ multiple: false, directory: false });
    if (typeof file !== "string" || !bucket) return;
    try {
      await tasks.run(`Upload to ${bucket}`, () => commands.objstoreUpload(runtime, bucket, prefix, file));
      toast.success(`Uploaded ${baseName(file.split("\\").join("/"))}`);
    } catch (e) {
      toast.error(errorText(e));
    }
  };
  const download = async (objectKey: string) => {
    if (!bucket) return;
    const file = await save({ defaultPath: baseName(objectKey) });
    if (!file) return;
    try {
      await tasks.run(`Download ${baseName(objectKey)}`, () => commands.objstoreDownload(runtime, bucket, objectKey, file));
      toast.success(`Saved ${file}`);
    } catch (e) {
      toast.error(errorText(e));
    }
  };
  const crumbs = prefix.split("/").filter(Boolean);
  const valid = BUCKET_RULE.test(newName.trim());

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-sm text-muted-foreground">Buckets of the running {name}. Click one to see its objects.</p>
        <div className="flex gap-2">
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (valid) create();
            }}
          >
            <Input className="w-56 font-mono" value={newName} onChange={(e) => setNewName(e.target.value)} placeholder="new-bucket" aria-label="New bucket name" />
            <Button type="submit" disabled={!valid || busy}>
              <Plus /> New bucket
            </Button>
          </form>
          <Button variant="outline" disabled={buckets.isFetching} onClick={refresh}>
            <RefreshCw className={cn(buckets.isFetching && "animate-spin")} /> Refresh
          </Button>
        </div>
      </div>

      {buckets.error && <p className="text-sm text-status-error-text">{errorText(buckets.error)}</p>}
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Bucket</TableHead>
            <TableHead className="w-44">Created</TableHead>
            <TableHead className="w-14" />
          </TableRow>
        </TableHeader>
        <TableBody>
          {buckets.data?.length === 0 && (
            <TableRow className="h-12">
              <TableCell colSpan={3} className="text-muted-foreground">
                No buckets yet. Make one above, or let your app make it.
              </TableCell>
            </TableRow>
          )}
          {buckets.data?.map((b) => (
            <TableRow key={b.name} className={cn("h-12 cursor-pointer", bucket === b.name && "bg-muted/60")} onClick={() => pick(b.name)}>
              <TableCell className="truncate font-mono" title={b.name}>
                {b.name}
              </TableCell>
              <TableCell className="text-muted-foreground">{day(b.created)}</TableCell>
              <TableCell onClick={(e) => e.stopPropagation()}>
                <IconButton label="Delete bucket" onClick={() => setRemoveBucket(b.name)}>
                  <Trash2 />
                </IconButton>
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>

      {bucket !== null && (
        <Card className="gap-3 px-4 py-3">
          <div className="flex items-center justify-between gap-4">
            <nav className="flex min-w-0 items-center gap-1 font-mono text-sm" aria-label="Folder">
              <button type="button" className="truncate hover:underline" onClick={() => setPrefix("")}>
                {bucket}
              </button>
              {crumbs.map((c, n) => (
                <span key={n} className="flex min-w-0 items-center gap-1">
                  <ChevronRight className="size-3.5 shrink-0 text-muted-foreground" />
                  <button type="button" className="truncate hover:underline" onClick={() => setPrefix(crumbs.slice(0, n + 1).join("/") + "/")}>
                    {c}
                  </button>
                </span>
              ))}
            </nav>
            <div className="flex shrink-0 gap-2">
              <Button variant="outline" onClick={upload}>
                <Upload /> Upload
              </Button>
              <IconButton label="Close" onClick={() => pick(null)}>
                <X />
              </IconButton>
            </div>
          </div>
          {objects.error && <p className="text-sm text-status-error-text">{errorText(objects.error)}</p>}
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Name</TableHead>
                <TableHead className="w-24">Size</TableHead>
                <TableHead className="w-44">Modified</TableHead>
                <TableHead className="w-24" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {objects.data?.objects.length === 0 && (
                <TableRow className="h-12">
                  <TableCell colSpan={4} className="text-muted-foreground">
                    {prefix ? "This folder is empty." : "This bucket is empty. Upload a file, or let your app write one."}
                  </TableCell>
                </TableRow>
              )}
              {objects.data?.objects.map((o) =>
                o.folder ? (
                  <TableRow key={o.key} className="h-12 cursor-pointer" onClick={() => setPrefix(o.key)}>
                    <TableCell className="truncate font-mono" title={o.key}>
                      <Folder className="mr-2 inline size-4 text-muted-foreground" />
                      {baseName(o.key)}/
                    </TableCell>
                    <TableCell className="text-muted-foreground">–</TableCell>
                    <TableCell className="text-muted-foreground">–</TableCell>
                    <TableCell />
                  </TableRow>
                ) : (
                  <TableRow key={o.key} className="h-12">
                    <TableCell className="truncate font-mono" title={o.key}>
                      <File className="mr-2 inline size-4 text-muted-foreground" />
                      {baseName(o.key)}
                    </TableCell>
                    <TableCell className="text-muted-foreground">{formatBytes(o.size ?? 0)}</TableCell>
                    <TableCell className="text-muted-foreground">{day(o.modified)}</TableCell>
                    <TableCell>
                      <div className="flex gap-1">
                        <IconButton label="Download" onClick={() => download(o.key)}>
                          <Download />
                        </IconButton>
                        <IconButton label="Delete" onClick={() => setRemoveObject(o.key)}>
                          <Trash2 />
                        </IconButton>
                      </div>
                    </TableCell>
                  </TableRow>
                ),
              )}
            </TableBody>
          </Table>
          {objects.data?.truncated && <span className="text-xs text-muted-foreground">Showing the first {objects.data.objects.length}; use folders or an S3 client for the rest.</span>}
        </Card>
      )}

      <TypedConfirmDialog
        open={removeBucket !== null}
        title={`Delete the bucket ${removeBucket}?`}
        description="The bucket and every object in it are deleted."
        word={removeBucket ?? ""}
        action="Delete bucket"
        onClose={() => setRemoveBucket(null)}
        onConfirm={async () => {
          const b = removeBucket!;
          try {
            await tasks.run(`Delete bucket ${b}`, () => commands.objstoreDeleteBucket(runtime, b, b));
            if (bucket === b) pick(null);
            toast.success(`Deleted ${b}`);
          } catch (e) {
            toast.error(errorText(e));
          }
        }}
      />
      <TypedConfirmDialog
        open={removeObject !== null}
        title={`Delete ${removeObject ? baseName(removeObject) : ""}?`}
        description={<span className="font-mono">{removeObject}</span>}
        word={removeObject ? baseName(removeObject) : ""}
        action="Delete"
        onClose={() => setRemoveObject(null)}
        onConfirm={async () => {
          const k = removeObject!;
          try {
            await commands.objstoreDeleteObject(runtime, bucket!, k);
            toast.success(`Deleted ${baseName(k)}`);
          } catch (e) {
            toast.error(errorText(e));
          }
        }}
      />
    </div>
  );
}
