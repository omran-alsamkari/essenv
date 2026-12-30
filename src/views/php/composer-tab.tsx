import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowUpCircle, Download, LoaderCircle } from "lucide-react";
import { toast } from "sonner";
import { ConfigEditor } from "@/components/config-editor";
import { RemoveButton } from "@/components/remove-card";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { commands, type ComposerChannel } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useTaskRunning, useTasks } from "@/lib/tasks";
import { cn } from "@/lib/utils";

const FILES = [
  { name: "config.json", hint: "Global settings and repositories" },
  { name: "auth.json", hint: "Tokens for private repositories" },
];

/** Composer: install / self-update / v1-v2 switch, and each PHP version's config files. */
export function ComposerTab({ versions, defaultVersion }: { versions: string[]; defaultVersion: string | null }) {
  const tasks = useTasks();
  const status = useQuery({ queryKey: keys.composerStatus, queryFn: () => commands.composerStatus() });
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("composer") || acting;
  const [channel, setChannel] = useState<ComposerChannel>("V2");
  const [file, setFile] = useState(FILES[0].name);
  const [picked, setPicked] = useState<string | null>(null);
  const configVersion = picked ?? defaultVersion ?? versions[0] ?? null;

  const s = status.data;
  const major = s?.version?.split(".")[0];

  const run = async (what: string, fn: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await fn();
      toast.success(what);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const install = () =>
    run("Composer installed. Open a new terminal to use the composer command.", () => commands.composerInstall(channel));
  const update = (to?: ComposerChannel) =>
    run(to ? `Switched to Composer ${to === "V1" ? "1" : "2"}` : "Composer is up to date", () =>
      tasks.run(to ? `Switching Composer to ${to === "V1" ? "v1" : "v2"}` : "Composer self-update", () =>
        commands.composerSelfUpdate(to ?? null),
        { scope: "composer" },
      ),
    );

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      <Card className="shrink-0 flex-row items-center justify-between gap-4 p-4">
        {status.isPending ? (
          <LoaderCircle className="size-4 animate-spin text-muted-foreground" />
        ) : !s?.installed ? (
          <>
            <div className="grid gap-0.5">
              <span className="text-sm font-medium">Composer is not installed</span>
              <span className="text-xs text-muted-foreground">
                {s?.php
                  ? `It will run with your default PHP ${s.php} and be added to your PATH.`
                  : "Install a PHP version and set it as default first."}
              </span>
            </div>
            <div className="flex items-center gap-2">
              <ChannelSelect value={channel} onChange={setChannel} />
              <Button disabled={busy || !s?.php} onClick={install}>
                {busy ? <LoaderCircle className="animate-spin" /> : <Download />} Install Composer
              </Button>
            </div>
          </>
        ) : (
          <>
            <div className="grid gap-0.5">
              <span className="text-sm font-medium">
                Composer <span className="font-mono">{s.version ?? "?"}</span>
              </span>
              <span className="text-xs text-muted-foreground">
                {s.php ? `Runs with PHP ${s.php} (the default version).` : "No default PHP version: set one on the Versions tab."}
              </span>
            </div>
            <div className="flex items-center gap-2">
              <ChannelSelect
                value={major === "1" ? "V1" : "V2"}
                onChange={(c) => c !== (major === "1" ? "V1" : "V2") && update(c)}
                disabled={busy || !s.php}
              />
              <Button variant="outline" disabled={busy || !s.php} onClick={() => update()}>
                {busy ? <LoaderCircle className="animate-spin" /> : <ArrowUpCircle />} Self-update
              </Button>
              <RemoveButton
                name="Composer"
                busy={busy}
                onRemove={() => run("Composer removed", () => tasks.run("Remove Composer", commands.composerRemove, { scope: "composer", cancel: false }))}
                confirm="composer.phar and the composer command are deleted and taken off your PATH. Each PHP version keeps its Composer settings and global packages; they work again when you reinstall Composer."
              />
            </div>
          </>
        )}
      </Card>

      <div className="flex shrink-0 items-center gap-2">
        {configVersion && (
          <Select value={configVersion} onValueChange={setPicked}>
            <SelectTrigger size="sm" className="w-36">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {versions.map((v) => (
                <SelectItem key={v} value={v}>
                  PHP {v}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
        {FILES.map((f) => (
          <Button
            key={f.name}
            size="xs"
            variant={file === f.name ? "default" : "secondary"}
            onClick={() => setFile(f.name)}
            className="font-mono"
          >
            {f.name}
          </Button>
        ))}
        <span className={cn("text-xs text-muted-foreground")}>{FILES.find((f) => f.name === file)?.hint}</span>
      </div>
      <p className="-mt-2 shrink-0 text-xs text-muted-foreground">
        Each PHP version has its own Composer settings and global packages.
      </p>
      {configVersion && (
      <ConfigEditor
        key={`${configVersion}-${file}`}
        queryKey={[...keys.composerConfig, configVersion, file]}
        load={() => commands.composerReadConfig(configVersion, file)}
        save={(text) => commands.composerWriteConfig(configVersion, file, text)}
        placeholder={file === "auth.json" ? '{\n  "github-oauth": { "github.com": "token" }\n}' : '{\n  "config": {}\n}'}
        savedMessage={`${file} saved`}
        language="json"
      />
      )}
    </div>
  );
}

function ChannelSelect({
  value,
  onChange,
  disabled,
}: {
  value: ComposerChannel;
  onChange: (c: ComposerChannel) => void;
  disabled?: boolean;
}) {
  return (
    <Select value={value} onValueChange={(v) => onChange(v as ComposerChannel)} disabled={disabled}>
      <SelectTrigger className="w-36">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value="V2">Composer 2</SelectItem>
        <SelectItem value="V1">Composer 1 (legacy)</SelectItem>
      </SelectContent>
    </Select>
  );
}
