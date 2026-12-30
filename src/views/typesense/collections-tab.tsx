import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw, Search, Trash2, X } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useServers } from "@/lib/servers";
import { cn } from "@/lib/utils";
import { IconButton, TypedConfirmDialog } from "@/views/database/parts";

/** Typesense's collections, read from the running Typesense: documents, search, delete. */
export function CollectionsTab() {
  const qc = useQueryClient();
  const running = useServers().data?.typesense?.state === "Running";
  const [selected, setSelected] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [search, setSearch] = useState("");
  const [remove, setRemove] = useState<string | null>(null);
  const collections = useQuery({ queryKey: [...keys.typesenseCollections, "list"], queryFn: () => commands.typesenseCollections(), enabled: running });
  const docs = useQuery({
    queryKey: [...keys.typesenseCollections, "docs", selected, search],
    queryFn: () => commands.typesenseDocuments(selected!, search),
    enabled: running && selected !== null,
    retry: false,
  });

  if (!running) return <p className="py-16 text-center text-sm text-muted-foreground">Start Typesense to see its collections.</p>;

  const refresh = () => qc.invalidateQueries({ queryKey: keys.typesenseCollections });
  const pick = (name: string | null) => {
    setSelected(name);
    setQuery("");
    setSearch("");
  };

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-sm text-muted-foreground">Collections of the running Typesense. Click one to see its documents and search it.</p>
        <Button variant="outline" disabled={collections.isFetching} onClick={refresh}>
          <RefreshCw className={cn(collections.isFetching && "animate-spin")} /> Refresh
        </Button>
      </div>

      {collections.error && <p className="text-sm text-status-error-text">{errorText(collections.error)}</p>}
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead className="w-56">Collection</TableHead>
            <TableHead className="w-32">Documents</TableHead>
            <TableHead>Fields</TableHead>
            <TableHead className="w-14" />
          </TableRow>
        </TableHeader>
        <TableBody>
          {collections.data?.length === 0 && (
            <TableRow className="h-12">
              <TableCell colSpan={4} className="text-muted-foreground">
                No collections yet. Your app (Laravel Scout, a Typesense client) makes them.
              </TableCell>
            </TableRow>
          )}
          {collections.data?.map((c) => {
            const fields = c.fields.map((f) => `${f.name}: ${f.type}`).join(", ");
            return (
              <TableRow key={c.name} className={cn("h-12 cursor-pointer", selected === c.name && "bg-muted/60")} onClick={() => pick(c.name)}>
                <TableCell className="truncate font-mono" title={c.name}>
                  {c.name}
                </TableCell>
                <TableCell className="text-muted-foreground">{c.documents}</TableCell>
                <TableCell className="truncate font-mono text-xs text-muted-foreground" title={fields}>
                  {fields || "–"}
                </TableCell>
                <TableCell onClick={(e) => e.stopPropagation()}>
                  <IconButton label="Delete collection" onClick={() => setRemove(c.name)}>
                    <Trash2 />
                  </IconButton>
                </TableCell>
              </TableRow>
            );
          })}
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
            <Input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search its text fields (typos are fine)" />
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
        title={`Delete the collection ${remove}?`}
        description="The collection, its schema and all its documents are deleted."
        word={remove ?? ""}
        action="Delete collection"
        onClose={() => setRemove(null)}
        onConfirm={async () => {
          const name = remove!;
          try {
            await commands.typesenseDeleteCollection(name, name);
            if (selected === name) pick(null);
            toast.success(`Deleted ${name}`);
          } catch (e) {
            toast.error(errorText(e));
          }
        }}
      />
    </div>
  );
}
