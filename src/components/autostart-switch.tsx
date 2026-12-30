import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { commands } from "@/lib/bindings";
import { keys, tell } from "@/lib/queries";

/** "Start Essenv with Windows", on the Settings page and next to the groups that start with Essenv. */
export function AutostartSwitch() {
  const qc = useQueryClient();
  const autostart = useQuery({ queryKey: keys.autostart, queryFn: () => commands.autostartStatus(), staleTime: 0 });
  const set = (on: boolean) => tell(commands.autostartSet(on).then((now) => qc.setQueryData(keys.autostart, now)));
  return (
    <div className="flex items-center gap-2">
      <Switch id="start-with-windows" checked={autostart.data?.this_exe ?? false} disabled={!autostart.data} onCheckedChange={set} />
      <Label htmlFor="start-with-windows">Start Essenv with Windows (opens in the tray)</Label>
      {autostart.data?.enabled && !autostart.data.this_exe && (
        <span className="truncate text-xs text-muted-foreground" title={autostart.data.exe ?? ""}>
          Set for another essenv.exe: switch on to use this one
        </span>
      )}
    </div>
  );
}
