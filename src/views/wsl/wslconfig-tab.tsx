import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { ConfigEditor } from "@/components/config-editor";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { commands, type WslSettings } from "@/lib/bindings";
import { useKeepsPage } from "@/lib/in-tray";
import { errorText, keys } from "@/lib/queries";
import { shutdown } from "./status";

const NOT_SET = "__unset";

type Key = keyof WslSettings;
const FIELDS: { key: Key; label: string; placeholder: string }[] = [
  { key: "memory", label: "Memory", placeholder: "half of RAM" },
  { key: "processors", label: "Processors", placeholder: "all" },
  { key: "swap", label: "Swap", placeholder: "quarter of RAM" },
];

/** `%USERPROFILE%\.wslconfig`: the common [wsl2] settings as fields, and the whole file in the editor. */
export function WslConfigTab() {
  const qc = useQueryClient();
  const settings = useQuery({ queryKey: keys.wslSettings, queryFn: () => commands.wslSettings() });
  // Only what the user changed here: the rest follows the file.
  const [edits, setEdits] = useState<Partial<Record<Key, string>>>({});
  const [saving, setSaving] = useState(false);
  const shutdownAction = { label: "Shut down WSL", onClick: shutdown };

  const value = (k: Key) => edits[k] ?? settings.data?.[k] ?? "";
  const changed = (Object.keys(edits) as Key[]).filter((k) => value(k).trim() !== (settings.data?.[k] ?? ""));

  useKeepsPage(changed.length > 0);

  const save = async () => {
    setSaving(true);
    try {
      for (const k of changed) await commands.wslSetSetting(k, value(k).trim());
      await qc.invalidateQueries({ queryKey: keys.wslSettings });
      // Saved: these follow the file again, unless they were changed once more meanwhile.
      setEdits((now) => Object.fromEntries(Object.entries(now).filter(([k, v]) => !(changed.includes(k as Key) && v === value(k as Key)))));
      toast.success("Saved. WSL uses the settings after it shuts down.", { action: shutdownAction, duration: 10_000 });
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      <Card className="gap-3 px-4 py-3">
        <div className="grid grid-cols-2 items-end gap-3 lg:grid-cols-5">
          {FIELDS.map((f) => (
            <div key={f.key} className="grid gap-1.5">
              <Label>{f.label}</Label>
              <Input
                value={value(f.key)}
                placeholder={f.placeholder}
                onChange={(e) => setEdits((now) => ({ ...now, [f.key]: e.target.value }))}
                className="font-mono"
              />
            </div>
          ))}
          <div className="grid gap-1.5">
            <Label>Networking</Label>
            <Select value={value("networkingMode") || NOT_SET} onValueChange={(v) => setEdits((now) => ({ ...now, networkingMode: v === NOT_SET ? "" : v }))}>
              <SelectTrigger className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={NOT_SET}>Default (NAT)</SelectItem>
                <SelectItem value="NAT">NAT</SelectItem>
                <SelectItem value="mirrored">Mirrored</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <Button onClick={save} disabled={saving || changed.length === 0}>
            Save settings
          </Button>
        </div>
        <span className="text-xs text-muted-foreground">
          Sizes like 8GB or 512MB; empty leaves the setting to WSL. Mirrored networking shares Windows' network, so
          Linux servers answer on localhost and your LAN address.
        </span>
      </Card>
      <ConfigEditor
        queryKey={keys.wslConfig}
        load={() => commands.wslReadConfig()}
        save={(text) => commands.wslWriteConfig(text)}
        savedMessage="Saved. WSL uses .wslconfig after it shuts down."
        savedAction={shutdownAction}
        placeholder={"[wsl2]\nmemory=8GB\nprocessors=4"}
      />
    </div>
  );
}
