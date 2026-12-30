import { useState } from "react";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Eraser, FolderOpen } from "lucide-react";
import { toast } from "sonner";
import { LogViewer } from "@/components/log-viewer";
import { Button } from "@/components/ui/button";
import { commands } from "@/lib/bindings";
import { errorText } from "@/lib/queries";
import { useServerLogs } from "@/lib/servers";
import { cn } from "@/lib/utils";

/** The server's log files (error.log, access.log, ...): the last 500 lines, refreshed every 2 s. */
export function LogsTab({ id }: { id: string }) {
  const logs = useServerLogs(id);
  const [picked, setPicked] = useState<string | null>(null);
  const files = logs.data ?? [];
  const log = files.find((l) => l.name === picked) ?? files[0];

  const clear = async () => {
    if (!log || !window.confirm(`Empty ${log.name}?`)) return;
    try {
      await commands.clearServerLog(id, log.name);
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex gap-1 rounded-lg bg-muted p-1">
          {files.map((l) => (
            <button
              key={l.name}
              onClick={() => setPicked(l.name)}
              className={cn(
                "h-7 rounded-md px-3 font-mono text-xs transition-colors",
                l.name === log?.name ? "bg-background text-foreground shadow-sm" : "text-muted-foreground hover:text-foreground",
              )}
            >
              {l.name}
            </button>
          ))}
        </div>
        <div className="flex gap-2">
          <Button variant="outline" disabled={!log} onClick={() => log && revealItemInDir(log.path)}>
            <FolderOpen /> Open folder
          </Button>
          <Button variant="outline" disabled={!log?.lines.length} onClick={clear}>
            <Eraser /> Clear
          </Button>
        </div>
      </div>
      <span className="truncate font-mono text-xs text-muted-foreground">{log?.path}</span>
      <LogViewer key={log?.name} lines={log?.lines ?? []} className="h-auto min-h-48 flex-1" />
    </div>
  );
}
