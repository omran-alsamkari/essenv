import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Download, FolderOpen, LoaderCircle } from "lucide-react";
import { toast } from "sonner";
import { BuildToolsBanner } from "@/components/build-tools-banner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { RemoveCard } from "@/components/remove-card";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { commands, type Overview, type RustStatus } from "@/lib/bindings";
import { errorText, keys, openFolder } from "@/lib/queries";
import { useTaskRunning, useTasks } from "@/lib/tasks";
import { cn } from "@/lib/utils";
import { RuntimePage } from "@/views/runtime/runtime-page";
import { useRustStatus } from "./status";
import { ConfigTab } from "./config-tab";
import { InstallsTab } from "./installs-tab";
import { PartsTab } from "./parts-tab";
import { ToolchainsTab } from "./toolchains-tab";

const SCROLL = "min-h-0 flex-1 overflow-y-auto p-6 [scrollbar-color:var(--border)_transparent] [scrollbar-width:thin]";

const size = (bytes: number | null) =>
  bytes == null ? "" : bytes >= 1073741824 ? `${(bytes / 1073741824).toFixed(1)} GB` : `${Math.round(bytes / 1048576)} MB`;

/**
 * Essenv's own Rust. Before the setup: only the setup card. After: the shared runtime page (Rust
 * projects, Versions with rustup toolchains, rustup with Remove Rust).
 */
export function RustView({ overview }: { overview: Overview }) {
  const status = useRustStatus();
  const s = status.data;
  const banner =
    s && !s.build_tools ? (
      <BuildToolsBanner
        title="Rust needs the Microsoft C++ build tools"
        text='Install "Desktop development with C++" from Visual Studio Build Tools, or cargo cannot link programs.'
      />
    ) : null;
  if (!s?.installed) {
    return (
      <Tabs value="status" className="flex min-h-0 flex-1 flex-col gap-0">
        <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-4 gap-y-2 px-6 pt-4">
          <TabsList className="max-w-full justify-start overflow-x-auto [scrollbar-width:none]">
            <TabsTrigger value="status">Rust</TabsTrigger>
          </TabsList>
        </div>
        <TabsContent value="status" className={SCROLL}>
          <div className="flex flex-col gap-5">
            {banner}
            <SetupTab status={s} error={status.isError ? errorText(status.error) : null} />
          </div>
        </TabsContent>
      </Tabs>
    );
  }
  return (
    <RuntimePage
      runtime="Rust"
      overview={overview}
      banner={banner}
      versionsTab={{ content: <ToolchainsTab /> }}
      extraTabs={[
        { value: "rustup", label: "rustup", content: <SetupTab status={s} error={null} /> },
        { value: "parts", label: "Targets & components", content: <PartsTab /> },
        { value: "installs", label: "Global packages", content: <InstallsTab /> },
        { value: "config", label: "config.toml", fill: true, content: <ConfigTab /> },
      ]}
    />
  );
}

function SetupTab({ status: s, error }: { status: RustStatus | undefined; error: string | null }) {
  const tasks = useTasks();
  const rustSize = useQuery({ queryKey: keys.rustSize, queryFn: () => commands.rustSize(), enabled: !!s?.installed });
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("rust") || acting;

  const remove = async () => {
    setBusy(true);
    try {
      await tasks.run("Remove Rust", commands.rustRemove, { scope: "rust", cancel: false });
      toast.success("Rust removed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const setup = async () => {
    setBusy(true);
    try {
      await tasks.run("Set up Rust", commands.rustSetup, { scope: "rust" });
      toast.success("Rust installed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  if (!s) {
    return error ? (
      <p className="text-sm text-destructive">{error}</p>
    ) : (
      <LoaderCircle className="size-4 animate-spin text-muted-foreground" />
    );
  }

  if (!s.installed) {
    return (
      <div className="flex flex-col gap-5">
        <p className="text-sm text-muted-foreground">
          Essenv keeps its own Rust. Setting it up runs the official rustup installer into Essenv's folder with the
          stable toolchain (about 300 MB), sets RUSTUP_HOME and CARGO_HOME and puts cargo first on your user PATH.
          New terminals then use this Rust.
        </p>
        <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="text-sm">Rust is not set up</span>
            <span className="truncate font-mono text-xs text-muted-foreground">{s.root}</span>
          </div>
          <Button size="sm" className="shrink-0" disabled={busy} onClick={setup}>
            {busy ? <LoaderCircle className="animate-spin" /> : <Download />} Set up Rust
          </Button>
        </Card>
      </div>
    );
  }

  const open = () => openFolder(s.root);
  const rows: { label: string; value: string; className?: string }[] = [
    { label: "rustup", value: s.rustup ?? "unknown" },
    { label: "Default toolchain", value: s.default_toolchain ?? "none" },
    { label: "rustc", value: s.rustc ?? "none" },
    {
      label: "RUSTUP_HOME / CARGO_HOME",
      value: s.active ? "Point to this folder" : `Point to ${s.rustup_home ?? "nothing"}`,
      className: s.active ? "text-success" : "text-warning",
    },
    {
      label: "C++ build tools",
      value: s.build_tools ? "Installed" : "Missing",
      className: s.build_tools ? "text-success" : "text-warning",
    },
    { label: "Size", value: rustSize.data == null ? "…" : size(rustSize.data) },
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
            <span className={cn("truncate font-mono text-sm", r.className)}>{r.value}</span>
          </div>
        ))}
      </Card>
      <RemoveCard
        name="Rust"
        busy={busy}
        onRemove={remove}
        help="Deletes this folder with every toolchain, cargo install and the crate cache, and removes RUSTUP_HOME, CARGO_HOME and the PATH entry. Your projects are not touched."
        confirm={`${rustSize.data == null ? "Essenv's Rust" : size(rustSize.data)} is deleted: rustup, every toolchain, cargo installs and the crate cache. RUSTUP_HOME, CARGO_HOME and cargo's PATH entry are removed. Close VS Code and terminals that use Rust first. You can set Rust up again later.`}
      />
    </div>
  );
}
