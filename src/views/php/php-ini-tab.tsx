import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Save } from "lucide-react";
import { toast } from "sonner";
import { ConfigEditor } from "@/components/config-editor";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { commands, type IniSetting } from "@/lib/bindings";
import { useKeepsPage } from "@/lib/in-tray";
import { errorText, keys } from "@/lib/queries";

type Field = { key: string; label: string; hint: string; options?: string[]; placeholder?: string };

const FIELDS: Field[] = [
  { key: "memory_limit", label: "Memory limit", hint: "e.g. 256M, 1G, -1 (no limit)", placeholder: "128M" },
  { key: "upload_max_filesize", label: "Max upload size", hint: "Largest single uploaded file", placeholder: "2M" },
  { key: "post_max_size", label: "Max POST size", hint: "Should be ≥ max upload size", placeholder: "8M" },
  { key: "max_execution_time", label: "Max execution time", hint: "Seconds, 0 = no limit", placeholder: "30" },
  { key: "display_errors", label: "Display errors", hint: "Show errors in the output", options: ["On", "Off"] },
  {
    key: "error_reporting",
    label: "Error reporting",
    hint: "Which errors are reported",
    options: ["E_ALL", "E_ALL & ~E_DEPRECATED", "E_ALL & ~E_NOTICE & ~E_DEPRECATED", "E_ERROR | E_PARSE"],
  },
  { key: "date.timezone", label: "Time zone", hint: "Default time zone for date functions", placeholder: "UTC" },
];

// All IANA time zones for the suggestions list (supported by WebView2; not in our TS lib target).
const TIME_ZONES: string[] = (() => {
  try {
    return (Intl as unknown as { supportedValuesOf(key: string): string[] }).supportedValuesOf("timeZone");
  } catch {
    return [];
  }
})();

/** php.ini of one PHP version: quick settings form on top, the full file below. */
export function PhpIniTab({ versions, defaultVersion }: { versions: string[]; defaultVersion: string | null }) {
  const [picked, setPicked] = useState<string | null>(null);
  const version = picked ?? defaultVersion ?? versions[0] ?? null;

  if (!version) {
    return (
      <p className="py-16 text-center text-sm text-muted-foreground">
        No PHP version installed yet. Install one from the Versions tab.
      </p>
    );
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      <Select value={version} onValueChange={setPicked}>
        <SelectTrigger className="w-48 shrink-0">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {versions.map((v) => (
            <SelectItem key={v} value={v}>
              {v}
              {v === defaultVersion && <span className="text-muted-foreground">default</span>}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <QuickSettings key={version} version={version} />
      <ConfigEditor
        key={`editor-${version}`}
        queryKey={[...keys.phpIni, version]}
        load={() => commands.phpReadIni(version)}
        save={(text) => commands.phpWriteIni(version, text)}
        savedMessage="php.ini saved"
      />
    </div>
  );
}

function QuickSettings({ version }: { version: string }) {
  const qc = useQueryClient();
  const settings = useQuery({
    queryKey: [...keys.phpQuickSettings, version],
    queryFn: () => commands.phpQuickSettings(version),
  });
  // Only what the user changed here: the rest follows the file.
  const [edits, setEdits] = useState<Record<string, string>>({});
  const [saving, setSaving] = useState(false);

  const loaded = (key: string) => settings.data?.find((s) => s.key === key)?.value ?? "";
  const value = (key: string) => edits[key] ?? loaded(key);

  const changed: IniSetting[] = FIELDS.filter((f) => value(f.key) !== loaded(f.key) && value(f.key).trim()).map((f) => ({
    key: f.key,
    value: value(f.key).trim(),
  }));

  useKeepsPage(changed.length > 0);

  const save = async () => {
    setSaving(true);
    try {
      await commands.phpSetQuickSettings(version, changed);
      await qc.invalidateQueries({ queryKey: [...keys.phpQuickSettings, version] });
      // Saved: these follow the file again, unless they were changed once more meanwhile.
      setEdits((now) => Object.fromEntries(Object.entries(now).filter(([k, v]) => !changed.some((c) => c.key === k && c.value === v.trim()))));
      toast.success("php.ini updated. Restart running PHP projects to apply.");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setSaving(false);
    }
  };

  const set = (key: string, v: string) => setEdits((prev) => ({ ...prev, [key]: v }));

  return (
    <Card className="shrink-0 gap-4 p-4">
      <div className="flex items-center justify-between">
        <h3 className="text-sm font-medium">Quick settings</h3>
        <Button size="sm" onClick={save} disabled={saving || changed.length === 0}>
          <Save /> Save{changed.length > 0 && ` (${changed.length})`}
        </Button>
      </div>
      <div className="grid grid-cols-2 gap-x-6 gap-y-3 lg:grid-cols-4">
        {FIELDS.map((f) => (
          <div key={f.key} className="grid gap-1">
            <Label htmlFor={`qs-${f.key}`} className="text-xs">
              {f.label}
            </Label>
            {f.options ? (
              <Select value={value(f.key) || undefined} onValueChange={(v) => set(f.key, v)}>
                <SelectTrigger id={`qs-${f.key}`} className="w-full">
                  <SelectValue placeholder="PHP default" />
                </SelectTrigger>
                <SelectContent>
                  {/* Keep a custom value from the file selectable. */}
                  {[...new Set([...(value(f.key) ? [value(f.key)] : []), ...f.options])].map((o) => (
                    <SelectItem key={o} value={o}>
                      {o}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            ) : (
              <Input
                id={`qs-${f.key}`}
                value={value(f.key)}
                onChange={(e) => set(f.key, e.target.value)}
                placeholder={f.placeholder}
                list={f.key === "date.timezone" ? "php-time-zones" : undefined}
                className="font-mono"
              />
            )}
            <span className="text-xs text-muted-foreground">{f.hint}</span>
          </div>
        ))}
      </div>
      <datalist id="php-time-zones">
        {TIME_ZONES.map((tz) => (
          <option key={tz} value={tz} />
        ))}
      </datalist>
    </Card>
  );
}
