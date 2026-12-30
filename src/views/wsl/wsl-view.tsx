import { useEffect, useState } from "react";
import { Download, LoaderCircle, Power, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { commands } from "@/lib/bindings";
import { errorText } from "@/lib/queries";
import { useTaskRunning, useTasks } from "@/lib/tasks";
import { StatsTab } from "@/views/server/stats-tab";
import { DistrosTab } from "./distros-tab";
import { shutdown, useWslStatus } from "./status";
import { WslConfigTab } from "./wslconfig-tab";

const SCROLL = "min-h-0 flex-1 overflow-y-auto p-6 [scrollbar-color:var(--border)_transparent] [scrollbar-width:thin]";
const FILL = "flex min-h-0 flex-1 flex-col p-6";

/** WSL itself: its distributions, what its VM costs, the tool and `.wslconfig`. */
export function WslView() {
  const status = useWslStatus();
  const installed = !!status.data?.installed;
  const [tab, setTab] = useState<string | null>(null);
  const current = tab ?? (installed ? "distros" : "wsl");

  // Measure the WSL VM while this page is open.
  useEffect(() => {
    if (!installed) return;
    commands.wslWatchStats(true);
    return () => void commands.wslWatchStats(false);
  }, [installed]);

  if (status.isPending) return null;
  return (
    <Tabs value={current} onValueChange={setTab} className="flex min-h-0 flex-1 flex-col gap-0">
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-4 gap-y-2 px-6 pt-4">
        <TabsList className="max-w-full justify-start overflow-x-auto [scrollbar-width:none]">
          {installed && <TabsTrigger value="distros">Distributions</TabsTrigger>}
          {installed && <TabsTrigger value="stats">Stats</TabsTrigger>}
          <TabsTrigger value="wsl">wsl</TabsTrigger>
          {installed && <TabsTrigger value="wslconfig">.wslconfig</TabsTrigger>}
        </TabsList>
      </div>
      {installed && (
        <TabsContent value="distros" className={SCROLL}>
          <DistrosTab />
        </TabsContent>
      )}
      {installed && (
        <TabsContent value="stats" className={SCROLL}>
          <StatsTab id="wsl" name="WSL" idle="WSL is not running. Its virtual machine starts with the first distribution." />
        </TabsContent>
      )}
      <TabsContent value="wsl" className={SCROLL}>
        <ToolTab />
      </TabsContent>
      {installed && (
        <TabsContent value="wslconfig" className={FILL}>
          <WslConfigTab />
        </TabsContent>
      )}
    </Tabs>
  );
}

function ToolTab() {
  const tasks = useTasks();
  const status = useWslStatus();
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("wsl") || acting;
  const [restart, setRestart] = useState(false);
  const data = status.data;

  const run = async (title: string, start: () => Promise<string>, done: string) => {
    setBusy(true);
    try {
      await tasks.run(title, start, { scope: "wsl" });
      toast.success(done);
      return true;
    } catch (e) {
      toast.error(errorText(e));
      return false;
    } finally {
      setBusy(false);
    }
  };

  if (!data) return null;
  if (!data.installed)
    return (
      <div className="flex max-w-3xl flex-col gap-4">
        <p className="text-sm text-muted-foreground">
          WSL (Windows Subsystem for Linux) runs Linux next to Windows. Essenv uses it for OpenLiteSpeed, which has no
          Windows build. Installing asks for administrator rights once; Windows needs a restart afterwards.
        </p>
        <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="text-sm">WSL is not installed</span>
            <span className="text-xs text-muted-foreground">
              {restart ? "Restart Windows to finish installing WSL." : "Runs wsl --install --no-distribution (no Linux distribution yet)."}
            </span>
          </div>
          <Button
            disabled={busy}
            onClick={async () => {
              if (await run("Install WSL", commands.wslInstall, "WSL installed. Restart Windows to finish.")) setRestart(true);
            }}
          >
            {busy ? <LoaderCircle className="animate-spin" /> : <Download />} Install WSL
          </Button>
        </Card>
      </div>
    );

  return (
    <div className="flex max-w-3xl flex-col gap-4">
      <p className="text-sm text-muted-foreground">
        WSL is installed. Windows owns it, so Essenv does not uninstall it; it only removes the distributions you pick.
        New distributions use WSL {data.default_version}.
      </p>
      <Card className="gap-0 py-0">
        {data.versions.map(([k, v]) => (
          <div key={k} className="flex h-10 items-center justify-between gap-4 border-b px-4 text-sm last:border-b-0">
            <span className="text-muted-foreground">{k}</span>
            <span className="truncate font-mono">{v}</span>
          </div>
        ))}
      </Card>
      <div className="flex flex-wrap gap-2">
        <Button variant="outline" disabled={busy} onClick={() => run("Update WSL", commands.wslUpdate, "WSL is up to date")}>
          {busy ? <LoaderCircle className="animate-spin" /> : <RefreshCw />} Update
        </Button>
        <Button variant="outline" disabled={busy} onClick={shutdown}>
          <Power /> Shut down WSL
        </Button>
      </div>
      <p className="text-xs text-muted-foreground">Shut down stops every distribution and frees the memory of WSL's virtual machine.</p>
    </div>
  );
}
