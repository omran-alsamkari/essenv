import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Search } from "lucide-react";
import { toast } from "sonner";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type ApacheModule } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { cn } from "@/lib/utils";

/** Apache's modules as switches: each one is a `LoadModule` line in httpd.conf, checked with httpd -t. */
export function ModulesTab({ running }: { running: boolean }) {
  const modules = useQuery({ queryKey: keys.apacheModules, queryFn: () => commands.apacheModules() });
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState<string | null>(null);

  const list = useMemo(() => {
    const f = filter.trim().toLowerCase();
    const all = modules.data ?? [];
    const shown = f ? all.filter((m) => m.name.includes(f) || m.note?.toLowerCase().includes(f)) : all;
    // Active first, then the ones with a note (the common ones), then the rest.
    const rank = (m: ApacheModule) => (m.active ? 0 : m.note ? 1 : 2);
    return [...shown].sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name));
  }, [modules.data, filter]);

  const toggle = async (m: ApacheModule, on: boolean) => {
    setBusy(m.name);
    try {
      await commands.setApacheModule(m.name, on);
      toast.success(`${m.name} ${on ? "on" : "off"}${running ? ". Restart Apache to use it." : ""}`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  if (modules.error) return <p className="py-16 text-center text-sm text-muted-foreground">{errorText(modules.error)}</p>;

  const active = (modules.data ?? []).filter((m) => m.active).length;

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <p className="text-sm text-muted-foreground">
          {active} of {modules.data?.length ?? 0} modules on. Each switch edits a <span className="font-mono">LoadModule</span> line
          in httpd.conf, after Apache's own check passed.
        </p>
        <div className="relative w-64">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Filter modules" className="pl-8" />
        </div>
      </div>
      <Card className="py-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead className="w-52">Module</TableHead>
              <TableHead>What it does</TableHead>
              <TableHead className="w-20">State</TableHead>
              <TableHead className="w-20" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {list.map((m) => (
              <TableRow key={m.name} className="h-12">
                <TableCell className={cn("font-mono text-sm", m.active && "text-status-running-text")}>{m.name}</TableCell>
                <TableCell className="text-muted-foreground">{m.note ?? ""}</TableCell>
                <TableCell className="text-muted-foreground">{m.active ? "On" : "Off"}</TableCell>
                <TableCell>
                  <div className="flex justify-end">
                    <Switch
                      checked={m.active}
                      disabled={busy !== null}
                      onCheckedChange={(on) => toggle(m, on)}
                      aria-label={`${m.name} ${m.active ? "on" : "off"}`}
                    />
                  </div>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </Card>
    </div>
  );
}
