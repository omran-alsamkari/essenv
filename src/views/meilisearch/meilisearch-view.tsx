import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Copy, ExternalLink, Eye, EyeOff, KeyRound, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { commands, type Overview } from "@/lib/bindings";
import { useKeepsPage } from "@/lib/in-tray";
import { errorText, keys } from "@/lib/queries";
import { useServers } from "@/lib/servers";
import { TypedConfirmDialog } from "@/views/database/parts";
import { ServerPage } from "@/views/server/server-page";
import { IndexesTab } from "./indexes-tab";

/** Meilisearch: the official Windows build, one exe per version. */
export function MeilisearchView({ overview }: { overview: Overview }) {
  return (
    <ServerPage
      runtime="Meilisearch"
      overview={overview}
      configName="config.toml"
      configLanguage="ini"
      database
      extraTabs={[
        { value: "indexes", label: "Indexes", content: <IndexesTab /> },
        { value: "connection", label: "Connection", content: <ConnectionTab /> },
      ]}
    />
  );
}

function ConnectionTab() {
  const status = useQuery({ queryKey: keys.meilisearchStatus, queryFn: () => commands.meilisearchStatus() });
  const key = useQuery({ queryKey: keys.meilisearchKey, queryFn: () => commands.meilisearchMasterKey() });
  const running = useServers().data?.meilisearch?.state === "Running";
  const [show, setShow] = useState(false);
  const [newKey, setNewKey] = useState("");
  useKeepsPage(newKey !== "");
  const [busy, setBusy] = useState(false);
  const [removeData, setRemoveData] = useState(false);
  const s = status.data;
  if (!s) return null;

  const k = key.data ?? null;
  const url = `http://127.0.0.1:${s.port}`;
  const env = ["SCOUT_DRIVER=meilisearch", `MEILISEARCH_HOST=${url}`, `MEILISEARCH_KEY=${k ?? ""}`].join("\n");
  const hide = (text: string) => (k && !show ? text.split(k).join("••••••••") : text);
  const copy = (text: string, what: string) => {
    navigator.clipboard.writeText(text);
    toast.success(`${what} copied`);
  };
  const act = async (what: () => Promise<unknown>, done: string) => {
    setBusy(true);
    try {
      await what();
      toast.success(done);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex max-w-3xl flex-col gap-4">
      <p className="text-sm text-muted-foreground">
        Meilisearch listens on 127.0.0.1 only, in development mode, with its usage analytics turned off (config.toml).
      </p>
      <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-sm">URL</span>
          <span className="truncate font-mono text-sm text-muted-foreground">{url}</span>
        </div>
        <div className="flex shrink-0 gap-2">
          <Button variant="outline" size="sm" onClick={() => copy(url, "URL")}>
            <Copy /> Copy
          </Button>
          <Button variant="outline" size="sm" disabled={!running} title={running ? undefined : "Start Meilisearch first"} onClick={() => openUrl(url)}>
            <ExternalLink /> Open dashboard
          </Button>
        </div>
      </Card>
      <Card className="gap-2 px-4 py-3">
        <div className="flex items-center justify-between gap-4">
          <span className="text-sm">Laravel Scout .env</span>
          <div className="flex gap-2">
            {k && (
              <Button variant="outline" size="sm" onClick={() => setShow(!show)}>
                {show ? <EyeOff /> : <Eye />} {show ? "Hide" : "Show"}
              </Button>
            )}
            <Button variant="outline" size="sm" onClick={() => copy(env, "Lines")}>
              <Copy /> Copy
            </Button>
          </div>
        </div>
        <pre className="rounded-md bg-muted/40 p-3 font-mono text-xs">{hide(env)}</pre>
      </Card>
      <Card className="gap-2 px-4 py-3">
        <div className="flex flex-col gap-0.5">
          <span className="text-sm">Master key</span>
          <span className="text-xs text-muted-foreground">
            {k ? "Set: every request needs it (Authorization: Bearer)." : "None: anyone on this computer can use Meilisearch."} Essenv keeps it
            encrypted for your Windows user and passes it in MEILI_MASTER_KEY. Changing it restarts a running Meilisearch.
          </span>
        </div>
        <div className="flex gap-2">
          <Input type="password" placeholder="New master key (16 characters or more)" value={newKey} onChange={(e) => setNewKey(e.target.value)} className="font-mono" />
          <Button disabled={busy || newKey.length < 16} onClick={() => act(async () => { await commands.meilisearchSetMasterKey(newKey); setNewKey(""); }, "Master key set")}>
            <KeyRound /> Set key
          </Button>
          {k && (
            <Button variant="outline" disabled={busy} onClick={() => act(() => commands.meilisearchSetMasterKey(null), "Master key removed")}>
              Remove
            </Button>
          )}
        </div>
      </Card>
      <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-sm">Remove data</span>
          <span className="truncate text-xs text-muted-foreground">
            Deletes every index ({s.data_version ? `made by ${s.data_version}` : "no data yet"}). Meilisearch must be stopped.
          </span>
        </div>
        <Button size="sm" variant="outline" disabled={busy || running || !s.data_version} title={running ? "Stop Meilisearch first" : undefined} onClick={() => setRemoveData(true)}>
          <Trash2 /> Remove data
        </Button>
      </Card>
      <TypedConfirmDialog
        open={removeData}
        title="Remove Meilisearch's data?"
        description="Every index and document is deleted. config.toml and the master key stay."
        word="meilisearch"
        action="Remove data"
        onClose={() => setRemoveData(false)}
        onConfirm={() => act(() => commands.meilisearchRemoveData("meilisearch"), "Meilisearch's data removed")}
      />
    </div>
  );
}
