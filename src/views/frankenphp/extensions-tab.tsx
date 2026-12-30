import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Search } from "lucide-react";
import { toast } from "sonner";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type PhpExtension } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { cn } from "@/lib/utils";

/** The extensions of FrankenPHP's bundled PHP: built in (always on) or a DLL switched in its php.ini. */
export function ExtensionsTab({ running }: { running: boolean }) {
  const extensions = useQuery({ queryKey: keys.frankenPhpExtensions, queryFn: () => commands.frankenphpExtensions() });
  const php = useQuery({ queryKey: keys.frankenPhpVersion, queryFn: () => commands.frankenphpPhpVersion() });
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState(false);

  const list = useMemo(() => {
    const f = filter.trim().toLowerCase();
    const all = extensions.data ?? [];
    return f ? all.filter((e) => e.name.includes(f)) : all;
  }, [extensions.data, filter]);

  const toggle = async (e: PhpExtension, on: boolean) => {
    setBusy(true);
    try {
      const warning = await commands.frankenphpToggleExtension(e.name, on);
      if (warning) toast.warning(warning);
      else toast.success(`${e.name} ${on ? "on" : "off"}${running ? ". Restart FrankenPHP to use it." : ""}`);
    } catch (err) {
      toast.error(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  if (extensions.error) return <p className="py-16 text-center text-sm text-muted-foreground">{errorText(extensions.error)}</p>;

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <p className="max-w-3xl text-sm text-muted-foreground">
          FrankenPHP runs its own thread-safe PHP{php.data ? ` ${php.data}` : ""}, separate from the PHP page. Its
          extensions are switched in FrankenPHP's php.ini.
        </p>
        <div className="relative w-64">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Filter extensions" className="pl-8" />
        </div>
      </div>
      <Card className="py-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Extension</TableHead>
              <TableHead className="w-32">Kind</TableHead>
              <TableHead className="w-24">State</TableHead>
              <TableHead className="w-20" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {list.map((e) => {
              const on = e.state === "Active";
              return (
                <TableRow key={e.name} className="h-12">
                  <TableCell className={cn("font-mono text-sm", on && "text-status-running-text")}>{e.name}</TableCell>
                  <TableCell className="text-muted-foreground">{e.kind === "BuiltIn" ? "Built in" : "DLL"}</TableCell>
                  <TableCell className="text-muted-foreground">{on ? "Active" : "Inactive"}</TableCell>
                  <TableCell>
                    <div className="flex justify-end">
                      {e.kind !== "BuiltIn" && (
                        <Switch checked={on} disabled={busy} onCheckedChange={(v) => toggle(e, v)} aria-label={`${e.name} ${on ? "on" : "off"}`} />
                      )}
                    </div>
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      </Card>
    </div>
  );
}
