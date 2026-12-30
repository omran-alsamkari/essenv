import { useState } from "react";
import { useQuery, type QueryKey } from "@tanstack/react-query";
import { Download, LoaderCircle, RefreshCw, TriangleAlert } from "lucide-react";
import { toast } from "sonner";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { BundledToolOverview, BundledToolRow } from "@/lib/bindings";
import { errorText } from "@/lib/queries";
import { useTaskRunning, useTasks } from "@/lib/tasks";

type Props = {
  /** e.g. "Node.js" */
  runtimeLabel: string;
  /** e.g. "npm" */
  toolLabel: string;
  queryKey: QueryKey;
  load: () => Promise<BundledToolOverview>;
  /** Start installing a tool version inside a runtime version; returns the task id. */
  install: (runtimeVersion: string, toolVersion: string) => Promise<string>;
  /** Text above the table (default: "Each <runtime> version has its own <tool>..."). */
  intro?: string;
  /** First column header (default: the runtime label). */
  firstColumn?: string;
  /** Second column header (default: the tool label). */
  versionColumn?: string;
  /** Task title and success message for installing `tool` in `runtime`. */
  describe?: (runtime: string, tool: string) => { title: string; success: string };
};

/**
 * A tool bundled inside each runtime version (npm in Node.js, pip in Python): its version per
 * runtime version, and switching it to any compatible release.
 */
export function BundledToolTab(props: Props) {
  const { runtimeLabel, toolLabel, queryKey, load, intro, firstColumn, versionColumn } = props;
  const data = useQuery({ queryKey, queryFn: load, staleTime: 60_000 });

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center justify-between gap-4">
        <p className="text-sm text-muted-foreground">
          {intro ?? `Each ${runtimeLabel} version has its own ${toolLabel}. Changing it here does not touch the other versions.`}
        </p>
        <Button size="sm" variant="ghost" onClick={() => data.refetch()} disabled={data.isFetching}>
          <RefreshCw className={data.isFetching ? "animate-spin" : ""} /> Refresh
        </Button>
      </div>

      {data.data?.error && (
        <Alert>
          <TriangleAlert />
          <AlertDescription>{data.data.error}</AlertDescription>
        </Alert>
      )}

      {data.isPending ? (
        <p className="flex items-center gap-2 text-sm text-muted-foreground">
          <LoaderCircle className="size-4 animate-spin" /> Checking {toolLabel} versions…
        </p>
      ) : data.isError ? (
        <p className="text-sm text-destructive">{errorText(data.error)}</p>
      ) : data.data.rows.length === 0 ? (
        <p className="py-16 text-center text-sm text-muted-foreground">
          No {runtimeLabel} version installed yet. Install one from the Versions tab.
        </p>
      ) : (
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-36">{firstColumn ?? runtimeLabel}</TableHead>
                <TableHead>{versionColumn ?? toolLabel}</TableHead>
                <TableHead className="w-52">Change to</TableHead>
                <TableHead className="w-32" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {data.data.rows.map((row) => (
                <ToolRow key={row.runtime} row={row} {...props} />
              ))}
            </TableBody>
          </Table>
        </Card>
      )}
    </div>
  );
}

function ToolRow({ row, runtimeLabel, toolLabel, install, describe }: Props & { row: BundledToolRow }) {
  const latest = row.choices[0];
  const [target, setTarget] = useState<string>();
  const tasks = useTasks();
  const scope = `${toolLabel}-${row.runtime}`;
  const [acting, setRunning] = useState(false);
  const running = useTaskRunning(scope) || acting;
  // Nothing picked, or no longer offered after a refresh: the newest.
  const value = target && row.choices.includes(target) ? target : latest;

  const run = async () => {
    if (!value) return;
    setRunning(true);
    try {
      const text = describe?.(row.runtime, value) ?? {
        title: `${toolLabel} ${value} for ${runtimeLabel} ${row.runtime}`,
        success: `${runtimeLabel} ${row.runtime} now uses ${toolLabel} ${value}`,
      };
      await tasks.run(text.title, () => install(row.runtime, value), { scope });
      toast.success(text.success);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setRunning(false);
    }
  };

  return (
    <TableRow>
      <TableCell className="font-mono">{row.runtime}</TableCell>
      <TableCell className="font-mono">
        {row.tool ?? <span className="text-muted-foreground">missing</span>}
        {row.tool && latest && row.tool !== latest && (
          <span className="ml-2 text-xs text-warning">update available</span>
        )}
      </TableCell>
      <TableCell>
        {row.choices.length > 0 && (
          <Select value={value} onValueChange={setTarget}>
            <SelectTrigger className="w-44">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {row.choices.map((v, i) => (
                <SelectItem key={v} value={v}>
                  {v}
                  {i === 0 && <span className="text-muted-foreground">latest</span>}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
      </TableCell>
      <TableCell className="text-right">
        <Button size="sm" className="w-28" disabled={!value || value === row.tool || running} onClick={run}>
          {running ? <LoaderCircle className="animate-spin" /> : <Download />}
          {running ? "Installing…" : "Install"}
        </Button>
      </TableCell>
    </TableRow>
  );
}
