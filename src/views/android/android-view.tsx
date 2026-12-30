import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Download, FolderOpen, LoaderCircle } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { RemoveCard } from "@/components/remove-card";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { commands } from "@/lib/bindings";
import { errorText, keys, openFolder } from "@/lib/queries";
import { useTaskRunning, useTasks } from "@/lib/tasks";
import { cn } from "@/lib/utils";
import { PackagesTab } from "./packages-tab";
import { useAndroidStatus } from "./status";

const SCROLL = "min-h-0 flex-1 overflow-y-auto p-6 [scrollbar-color:var(--border)_transparent] [scrollbar-width:thin]";

const size = (bytes: number | null) =>
  bytes == null ? "" : bytes >= 1073741824 ? `${(bytes / 1073741824).toFixed(1)} GB` : `${Math.round(bytes / 1048576)} MB`;

/** Essenv's own Android SDK: one folder, set up once, packages installed with sdkmanager. */
export function AndroidView() {
  const [tab, setTab] = useState("sdk");
  const installed = !!useAndroidStatus().data?.installed;
  return (
    <Tabs value={tab} onValueChange={setTab} className="flex min-h-0 flex-1 flex-col gap-0">
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-4 gap-y-2 px-6 pt-4">
        <TabsList className="max-w-full justify-start overflow-x-auto [scrollbar-width:none]">
          <TabsTrigger value="sdk">SDK</TabsTrigger>
          {installed && <TabsTrigger value="packages">Packages</TabsTrigger>}
        </TabsList>
      </div>
      <TabsContent value="sdk" className={SCROLL}>
        <SdkTab />
      </TabsContent>
      {installed && (
        <TabsContent value="packages" className={SCROLL}>
          <PackagesTab />
        </TabsContent>
      )}
    </Tabs>
  );
}

function SdkTab() {
  const tasks = useTasks();
  const status = useAndroidStatus();
  const sdkSize = useQuery({
    queryKey: keys.androidSize,
    queryFn: () => commands.androidSize(),
    enabled: !!status.data?.installed,
  });
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("android") || acting;

  const remove = async () => {
    setBusy(true);
    try {
      await tasks.run("Remove Android SDK", commands.androidRemove, { scope: "android", cancel: false });
      toast.success("Android SDK removed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const setup = async () => {
    setBusy(true);
    try {
      await tasks.run("Set up Android SDK", commands.androidSetup, { scope: "android" });
      toast.success("Android SDK command-line tools installed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const s = status.data;
  if (!s) {
    return status.isError ? (
      <p className="text-sm text-destructive">{errorText(status.error)}</p>
    ) : (
      <LoaderCircle className="size-4 animate-spin text-muted-foreground" />
    );
  }

  const open = () => openFolder(s.root);

  if (!s.installed) {
    return (
      <div className="flex flex-col gap-5">
        <p className="text-sm text-muted-foreground">
          Essenv keeps its own Android SDK. Setting it up downloads Google's command-line tools (sdkmanager, about
          150 MB), sets ANDROID_HOME and puts the SDK tools first on your user PATH. Flutter, Gradle and Android
          Studio then use this SDK.
        </p>
        <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="text-sm">Android SDK is not set up</span>
            <span className="truncate font-mono text-xs text-muted-foreground">{s.root}</span>
          </div>
          <Button size="sm" className="shrink-0" disabled={busy} onClick={setup}>
            {busy ? <LoaderCircle className="animate-spin" /> : <Download />} Set up Android SDK
          </Button>
        </Card>
      </div>
    );
  }

  const rows: { label: string; value: string; className?: string }[] = [
    { label: "Command-line tools", value: s.cmdline_tools ?? "unknown" },
    {
      label: "ANDROID_HOME",
      value: s.active ? "Points to this SDK" : `Points to ${s.android_home ?? "nothing"}`,
      className: s.active ? "text-success" : "text-warning",
    },
    { label: "Size", value: sdkSize.data == null ? "…" : size(sdkSize.data) },
  ];

  return (
    <div className="flex flex-col gap-5">
      <div className="flex min-w-0 items-center gap-2 text-sm">
        <span className="truncate font-mono text-muted-foreground">{s.root}</span>
        <Button size="icon-sm" variant="ghost" aria-label="Open folder" onClick={open}>
          <FolderOpen />
        </Button>
      </div>
      <Card className="gap-0 py-0">
        {rows.map((r) => (
          <div key={r.label} className="flex h-12 items-center justify-between gap-4 border-b px-4 last:border-b-0">
            <span className="text-sm text-muted-foreground">{r.label}</span>
            <span className={cn("truncate text-sm", r.className)}>{r.value}</span>
          </div>
        ))}
      </Card>
      <RemoveCard
        name="Android SDK"
        busy={busy}
        onRemove={remove}
        help="Deletes this folder with every package, and removes ANDROID_HOME and the SDK's PATH entries."
        confirm={`${sdkSize.data == null ? "Essenv's Android SDK" : size(sdkSize.data)} is deleted with every package (platforms, build tools, NDK). ANDROID_HOME and the PATH entries are removed. Close Android Studio and running Gradle or Flutter builds first. You can set the SDK up again later.`}
      />
    </div>
  );
}
