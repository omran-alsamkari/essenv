import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Eraser, RefreshCw, Search, Trash2, X } from "lucide-react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { formatBytes, useServers } from "@/lib/servers";
import { cn } from "@/lib/utils";
import { IconButton, TypedConfirmDialog } from "@/views/database/parts";

/** `keys` below is the query of the key list. */
const KEYS = keys.redisKeys;

/** "none", "45s", "12m 5s", "3h 20m", "2d 4h". */
function formatTtl(ttl: number | null) {
  if (ttl == null || ttl < 0) return "none";
  if (ttl < 60) return `${ttl}s`;
  if (ttl < 3600) return `${Math.floor(ttl / 60)}m ${ttl % 60}s`;
  if (ttl < 86400) return `${Math.floor(ttl / 3600)}h ${Math.floor((ttl % 3600) / 60)}m`;
  return `${Math.floor(ttl / 86400)}d ${Math.floor((ttl % 86400) / 3600)}h`;
}

/** Key sizes are often a few dozen bytes: below 1 KB they are shown in bytes. */
const formatSize = (n: number) => (n < 1024 ? `${n} B` : formatBytes(n));

const KIND_NAMES: Record<string, string> = { zset: "sorted set", "ReJSON-RL": "JSON", "TSDB-TYPE": "time series" };

/** Redis's keys, read from the running Redis: databases, keys by pattern, a key's value. */
export function KeysTab() {
  const qc = useQueryClient();
  const running = useServers().data?.redis?.state === "Running";
  const [db, setDb] = useState(0);
  const [pattern, setPattern] = useState("");
  const [search, setSearch] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  const [flush, setFlush] = useState(false);

  const dbs = useQuery({ queryKey: [...KEYS, "dbs"], queryFn: () => commands.redisDatabases(), enabled: running });
  const keys = useQuery({ queryKey: [...KEYS, "keys", db, search], queryFn: () => commands.redisKeys(db, search), enabled: running });
  const value = useQuery({
    queryKey: [...KEYS, "value", db, selected],
    queryFn: () => commands.redisValue(db, selected!),
    enabled: running && selected !== null,
    retry: false,
  });

  if (!running) return <p className="py-16 text-center text-sm text-muted-foreground">Start Redis to see its keys.</p>;

  const refresh = () => qc.invalidateQueries({ queryKey: KEYS });
  const act = async (what: () => Promise<unknown>, done: string) => {
    try {
      await what();
      toast.success(done);
    } catch (e) {
      toast.error(errorText(e));
    }
  };
  const list = keys.data;

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Select
          value={String(db)}
          onValueChange={(v) => {
            setDb(Number(v));
            setSelected(null);
          }}
        >
          <SelectTrigger className="w-48">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {(dbs.data ?? [{ index: db, keys: 0, expires: 0 }]).map((d) => (
              <SelectItem key={d.index} value={String(d.index)}>
                Database {d.index} · {d.keys} {d.keys === 1 ? "key" : "keys"}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <form
          className="flex min-w-64 flex-1 gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            setSearch(pattern);
            setSelected(null);
          }}
        >
          <Input value={pattern} onChange={(e) => setPattern(e.target.value)} placeholder="Pattern, e.g. user:*  (empty: all keys)" className="font-mono" />
          <Button type="submit" variant="outline">
            <Search /> Search
          </Button>
        </form>
        <Button variant="outline" disabled={keys.isFetching} onClick={refresh}>
          <RefreshCw className={cn(keys.isFetching && "animate-spin")} /> Refresh
        </Button>
        <Button variant="outline" disabled={!list?.total} onClick={() => setFlush(true)}>
          <Eraser /> Flush database
        </Button>
      </div>

      {keys.error && <p className="text-sm text-status-error-text">{errorText(keys.error)}</p>}
      <p className="text-xs text-muted-foreground">
        {list
          ? list.truncated
            ? `The first ${list.keys.length} matching keys (of ${list.total} in database ${db}). Narrow the pattern to find others.`
            : `${list.keys.length} matching ${list.keys.length === 1 ? "key" : "keys"} (${list.total} in database ${db}).`
          : "Loading keys…"}
      </p>

      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Key</TableHead>
            <TableHead className="w-28">Type</TableHead>
            <TableHead className="w-24">TTL</TableHead>
            <TableHead className="w-24">Size</TableHead>
            <TableHead className="w-14" />
          </TableRow>
        </TableHeader>
        <TableBody>
          {list?.keys.length === 0 && (
            <TableRow className="h-12">
              <TableCell colSpan={5} className="text-muted-foreground">
                No keys{search ? ` match ${search}` : ` in database ${db}`}.
              </TableCell>
            </TableRow>
          )}
          {list?.keys.map((k) => (
            <TableRow key={k.name} className={cn("h-12 cursor-pointer", selected === k.name && "bg-muted/60")} onClick={() => setSelected(k.name)}>
              <TableCell className="truncate font-mono" title={k.name}>
                {k.name}
              </TableCell>
              <TableCell>
                <Badge variant="outline">{KIND_NAMES[k.kind] ?? k.kind}</Badge>
              </TableCell>
              <TableCell className="text-muted-foreground">{formatTtl(k.ttl)}</TableCell>
              <TableCell className="text-muted-foreground">{k.size == null ? "–" : formatSize(k.size)}</TableCell>
              <TableCell onClick={(e) => e.stopPropagation()}>
                <IconButton
                  label="Delete key"
                  onClick={() =>
                    act(async () => {
                      await commands.redisDeleteKey(db, k.name);
                      if (selected === k.name) setSelected(null);
                    }, `Deleted ${k.name}`)
                  }
                >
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
            <div className="flex min-w-0 items-center gap-2">
              <span className="truncate font-mono text-sm" title={selected}>
                {selected}
              </span>
              {value.data && <Badge variant="outline">{KIND_NAMES[value.data.kind] ?? value.data.kind}</Badge>}
            </div>
            <IconButton label="Close" onClick={() => setSelected(null)}>
              <X />
            </IconButton>
          </div>
          {value.error && <p className="text-sm text-status-error-text">{errorText(value.error)}</p>}
          {value.data && <ValueView value={value.data} />}
        </Card>
      )}

      <TypedConfirmDialog
        open={flush}
        title={`Flush database ${db}?`}
        description={`Every key in database ${db} is deleted (${list?.total ?? 0} keys). The other databases are not touched.`}
        word={String(db)}
        action="Flush database"
        onClose={() => setFlush(false)}
        onConfirm={() =>
          act(async () => {
            await commands.redisFlushDb(db, String(db));
            setSelected(null);
          }, `Database ${db} flushed`)
        }
      />
    </div>
  );
}

function ValueView({ value: v }: { value: import("@/lib/bindings").RedisValue }) {
  const facts = [`TTL ${formatTtl(v.ttl)}`, v.length == null ? null : v.kind === "string" ? formatSize(v.length) : `${v.length} ${v.length === 1 ? "item" : "items"}`]
    .filter(Boolean)
    .join(" · ");
  const fieldName = { hash: "Field", zset: "Score", stream: "Entry", list: "Index" }[v.kind];
  return (
    <div className="flex flex-col gap-2">
      <span className="text-xs text-muted-foreground">
        {facts}
        {v.truncated && ` · showing the first ${v.items.length}`}
      </span>
      {v.text != null ? (
        <pre className="max-h-96 overflow-auto rounded-md bg-muted/40 p-3 font-mono text-xs whitespace-pre-wrap break-all">{v.text}</pre>
      ) : v.items.length > 0 ? (
        <div className="max-h-96 overflow-auto">
          <Table>
            <TableHeader>
              <TableRow>
                {fieldName && <TableHead className="w-48">{fieldName}</TableHead>}
                <TableHead>Value</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {v.items.map((it, i) => (
                <TableRow key={i} className="h-10">
                  {fieldName && <TableCell className="truncate font-mono text-xs text-muted-foreground">{it.field}</TableCell>}
                  <TableCell className="truncate font-mono text-xs" title={it.value}>
                    {it.value}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      ) : (
        <span className="text-sm text-muted-foreground">
          {v.length === 0 ? "Empty." : "Essenv cannot show this type's value; open the shell (Connection tab) to read it."}
        </span>
      )}
    </div>
  );
}
