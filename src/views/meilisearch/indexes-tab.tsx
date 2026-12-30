import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Archive, FolderOpen, RefreshCw, Search, Trash2, X } from "lucide-react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands } from "@/lib/bindings";
import { errorText, keys, openFolder } from "@/lib/queries";
import { formatBytes, useServers } from "@/lib/servers";
import { useTasks } from "@/lib/tasks";
import { cn } from "@/lib/utils";
import { IconButton, TypedConfirmDialog } from "@/views/database/parts";

/** Meilisearch's indexes, read from the running Meilisearch: documents, search, delete, dump. */
export function IndexesTab() {
  const qc = useQueryClient();
  const tasks = useTasks();
  const running = useServers().data?.meilisearch?.state === "Running";
  const [selected, setSelected] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [search, setSearch] = useState("");
  const [remove, setRemove] = useState<string | null>(null);
  const status = useQuery({ queryKey: keys.meilisearchStatus, queryFn: () => commands.meilisearchStatus() });
  const indexes = useQuery({ queryKey: [...keys.meilisearchIndexes, "list"], queryFn: () => commands.meilisearchIndexes(), enabled: running });
  const docs = useQuery({
    queryKey: [...keys.meilisearchIndexes, "docs", selected, search],
    queryFn: () => commands.meilisearchDocuments(selected!, search),
    enabled: running && selected !== null,
    retry: false,
  });

  if (!running) return <p className="py-16 text-center text-sm text-muted-foreground">Start Meilisearch to see its indexes.</p>;

  const refresh = () => qc.invalidateQueries({ queryKey: keys.meilisearchIndexes });
  const pick = (uid: string | null) => {
    setSelected(uid);
    setQuery("");
    setSearch("");
  };
  const dump = async () => {
    try {
      await tasks.run("Create a Meilisearch dump", commands.meilisearchCreateDump);
      toast.success("Dump created in the dumps folder");
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-sm text-muted-foreground">Indexes of the running Meilisearch. Click one to see its documents and search it.</p>
        <div className="flex gap-2">
          <Button variant="outline" disabled={indexes.isFetching} onClick={refresh}>
            <RefreshCw className={cn(indexes.isFetching && "animate-spin")} /> Refresh
          </Button>
          <Button variant="outline" onClick={dump}>
            <Archive /> Create dump
          </Button>
          <Button variant="outline" disabled={!status.data} onClick={() => status.data && openFolder(status.data.dumps_dir)}>
            <FolderOpen /> Dumps folder
          </Button>
        </div>
      </div>

      {indexes.error && <p className="text-sm text-status-error-text">{errorText(indexes.error)}</p>}
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Index</TableHead>
            <TableHead className="w-32">Documents</TableHead>
            <TableHead className="w-32">Primary key</TableHead>
            <TableHead className="w-24">Size</TableHead>
            <TableHead className="w-14" />
          </TableRow>
        </TableHeader>
        <TableBody>
          {indexes.data?.length === 0 && (
            <TableRow className="h-12">
              <TableCell colSpan={5} className="text-muted-foreground">
                No indexes yet. Your app (Laravel Scout, a Meilisearch client) makes them when it adds documents.
              </TableCell>
            </TableRow>
          )}
          {indexes.data?.map((i) => (
            <TableRow key={i.uid} className={cn("h-12 cursor-pointer", selected === i.uid && "bg-muted/60")} onClick={() => pick(i.uid)}>
              <TableCell className="truncate font-mono" title={i.uid}>
                {i.uid} {i.indexing && <Badge variant="outline">indexing</Badge>}
              </TableCell>
              <TableCell className="text-muted-foreground">{i.documents}</TableCell>
              <TableCell className="truncate font-mono text-muted-foreground">{i.primary_key ?? "–"}</TableCell>
              <TableCell className="text-muted-foreground">{i.size == null ? "–" : formatBytes(i.size)}</TableCell>
              <TableCell onClick={(e) => e.stopPropagation()}>
                <IconButton label="Delete index" onClick={() => setRemove(i.uid)}>
                  <Trash2 />
                </IconButton>
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>

      {selected !== null && (
        <Card className="gap-3 px-4 py-3">
          <div className="flex items-center justify-between gap-4">
            <span className="truncate font-mono text-sm">{selected}</span>
            <IconButton label="Close" onClick={() => pick(null)}>
              <X />
            </IconButton>
          </div>
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              setSearch(query);
            }}
          >
            <Input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search this index (typos are fine)" />
            <Button type="submit" variant="outline">
              <Search /> Search
            </Button>
          </form>
          {docs.error && <p className="text-sm text-status-error-text">{errorText(docs.error)}</p>}
          {docs.data && (
            <>
              <span className="text-xs text-muted-foreground">
                {(() => {
                  const total = docs.data.total ?? 0;
                  const shown = docs.data.documents.length;
                  const first = total > shown ? `, the first ${shown}` : "";
                  return search ? `${total} ${total === 1 ? "hit" : "hits"} for “${search}”${first}` : `${total} ${total === 1 ? "document" : "documents"}${first}`;
                })()}
              </span>
              <div className="flex max-h-[28rem] flex-col gap-2 overflow-auto">
                {docs.data.documents.map((d, n) => (
                  <pre key={n} className="rounded-md bg-muted/40 p-3 font-mono text-xs whitespace-pre-wrap break-all">
                    {d}
                  </pre>
                ))}
              </div>
            </>
          )}
        </Card>
      )}

      <TypedConfirmDialog
        open={remove !== null}
        title={`Delete the index ${remove}?`}
        description="The index and all its documents and settings are deleted."
        word={remove ?? ""}
        action="Delete index"
        onClose={() => setRemove(null)}
        onConfirm={async () => {
          const uid = remove!;
          try {
            await commands.meilisearchDeleteIndex(uid, uid);
            if (selected === uid) pick(null);
            toast.success(`Deleted ${uid}`);
          } catch (e) {
            toast.error(errorText(e));
          }
        }}
      />
    </div>
  );
}
