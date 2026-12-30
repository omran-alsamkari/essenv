import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Trash2 } from "lucide-react";
import { toast } from "sonner";
import { ConfigEditor } from "@/components/config-editor";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { commands } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useTasks } from "@/lib/tasks";

const PLACEHOLDER = `# Settings for every cargo build on this machine, for example:
[build]
jobs = 8

[net]
git-fetch-with-cli = true

# [http]
# proxy = "http://proxy.example.com:8080"`;

const size = (bytes: number | null | undefined) =>
  bytes == null ? "…" : bytes >= 1073741824 ? `${(bytes / 1073741824).toFixed(1)} GB` : `${Math.round(bytes / 1048576)} MB`;

/** cargo's config.toml in Essenv's cargo home, plus the crate download cache. */
export function ConfigTab() {
  const tasks = useTasks();
  const cache = useQuery({ queryKey: keys.rustCacheSize, queryFn: () => commands.rustCacheSize() });
  const [confirm, setConfirm] = useState(false);

  const clean = async () => {
    try {
      await tasks.run("Clean crate cache", commands.rustCleanCache, { cancel: false });
      toast.success("Crate cache cleaned");
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <Card className="shrink-0 flex-row items-center justify-between gap-4 px-4 py-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-sm">Crate cache · {size(cache.data)}</span>
          <span className="text-xs text-muted-foreground">
            Crates and git dependencies cargo downloaded. Builds download what they need again.
          </span>
        </div>
        <Button size="sm" variant="outline" className="w-28 shrink-0" disabled={!cache.data} onClick={() => setConfirm(true)}>
          <Trash2 /> Clean
        </Button>
      </Card>
      <p className="shrink-0 text-sm text-muted-foreground">
        Applies to every cargo build on this machine. A project's own .cargo\config.toml wins over these values.
      </p>
      <ConfigEditor
        queryKey={keys.rustConfig}
        load={() => commands.rustReadConfig()}
        save={(text) => commands.rustWriteConfig(text)}
        placeholder={PLACEHOLDER}
        savedMessage="config.toml saved"
      />

      <AlertDialog open={confirm} onOpenChange={setConfirm}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Clean the crate cache?</AlertDialogTitle>
            <AlertDialogDescription>
              {size(cache.data)} of downloaded crates and git dependencies is deleted. The next build of each project
              downloads what it needs again. Built projects and installed tools are not affected.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction variant="destructive" onClick={clean}>
              Clean
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
