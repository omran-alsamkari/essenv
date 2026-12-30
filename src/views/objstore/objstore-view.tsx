import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Copy, ExternalLink, Eye, EyeOff, KeyRound, RotateCcw, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { commands, type Overview, type Runtime } from "@/lib/bindings";
import { useKeepsPage } from "@/lib/in-tray";
import { errorText, keys } from "@/lib/queries";
import { useServers } from "@/lib/servers";
import { TypedConfirmDialog } from "@/views/database/parts";
import { ServerPage } from "@/views/server/server-page";
import { BucketsTab } from "./buckets-tab";

/** What differs between the object storage pages. */
type Info = { runtime: Runtime; id: string; name: string; envFile: string; consolePath: string };

export const RUSTFS: Info = { runtime: "RustFS", id: "rustfs", name: "RustFS", envFile: "rustfs.env", consolePath: "/rustfs/console/" };
export const MINIO: Info = { runtime: "MinIO", id: "minio", name: "MinIO", envFile: "minio.env", consolePath: "/" };

/** An object storage server (RustFS, MinIO): S3 API and web console, on the shared server page. */
export function ObjstoreView({ info, overview }: { info: Info; overview: Overview }) {
  return (
    <ServerPage
      runtime={info.runtime}
      overview={overview}
      configName={info.envFile}
      configLanguage="ini"
      database
      extraTabs={[
        { value: "buckets", label: "Buckets", content: <BucketsTab runtime={info.runtime} id={info.id} name={info.name} /> },
        { value: "connection", label: "Connection", content: <ConnectionTab info={info} /> },
      ]}
    />
  );
}

function ConnectionTab({ info }: { info: Info }) {
  const status = useQuery({ queryKey: [...keys.objstoreStatus, info.id], queryFn: () => commands.objstoreStatus(info.runtime) });
  const creds = useQuery({ queryKey: [...keys.objstoreCredentials, info.id], queryFn: () => commands.objstoreCredentials(info.runtime) });
  const running = useServers().data?.[info.id]?.state === "Running";
  const [show, setShow] = useState(false);
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  useKeepsPage(user !== "" || password !== "");
  const [busy, setBusy] = useState(false);
  const [removeData, setRemoveData] = useState(false);
  const s = status.data;
  const c = creds.data;
  if (!s || !c) return null;

  const api = `http://127.0.0.1:${s.port}`;
  const consoleUrl = `http://127.0.0.1:${s.console_port}${info.consolePath}`;
  const env = [
    "FILESYSTEM_DISK=s3",
    `AWS_ACCESS_KEY_ID=${c.user}`,
    `AWS_SECRET_ACCESS_KEY=${c.password}`,
    "AWS_DEFAULT_REGION=us-east-1",
    "AWS_BUCKET=",
    `AWS_ENDPOINT=${api}`,
    "AWS_USE_PATH_STYLE_ENDPOINT=true",
  ].join("\n");
  const hide = (text: string) => (show ? text : text.split(c.password).join("••••••••"));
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
        {info.name} listens on 127.0.0.1 only. Apps talk to its S3 API like to Amazon S3 (path-style addresses); the web console manages buckets,
        users and policies.
      </p>
      <Card className="gap-0 py-0">
        {[
          ["S3 API", api],
          ["Console", consoleUrl],
        ].map(([label, url]) => (
          <div key={label} className="flex h-14 items-center justify-between gap-4 border-b px-4 last:border-b-0">
            <div className="flex min-w-0 flex-col gap-0.5">
              <span className="text-sm">{label}</span>
              <span className="truncate font-mono text-sm text-muted-foreground">{url}</span>
            </div>
            <div className="flex shrink-0 gap-2">
              {label === "Console" && (
                <Button variant="outline" size="sm" disabled={!running} title={running ? undefined : `Start ${info.name} first`} onClick={() => openUrl(url)}>
                  <ExternalLink /> Open console
                </Button>
              )}
              <Button variant="outline" size="sm" onClick={() => copy(url, label)}>
                <Copy /> Copy
              </Button>
            </div>
          </div>
        ))}
      </Card>
      <Card className="gap-2 px-4 py-3">
        <div className="flex items-center justify-between gap-4">
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="text-sm">Access key and secret</span>
            <span className="text-xs text-muted-foreground">
              {s.default_credentials ? `${info.name}'s usual defaults.` : "Changed (kept encrypted by Essenv)."} They also log in to the console. Changing them
              restarts a running {info.name}.
            </span>
          </div>
          <div className="flex shrink-0 gap-2">
            <Button variant="outline" size="sm" onClick={() => setShow(!show)}>
              {show ? <EyeOff /> : <Eye />} {show ? "Hide" : "Show"}
            </Button>
            <Button variant="outline" size="sm" onClick={() => copy(c.password, "Secret")}>
              <Copy /> Copy secret
            </Button>
          </div>
        </div>
        <div className="flex gap-6 font-mono text-sm text-muted-foreground">
          <span className="truncate">{c.user}</span>
          <span className="truncate">{show ? c.password : "••••••••"}</span>
        </div>
        <div className="flex gap-2">
          <Input placeholder="New access key" value={user} onChange={(e) => setUser(e.target.value)} className="font-mono" />
          <Input type="password" placeholder="New secret (8+ characters)" value={password} onChange={(e) => setPassword(e.target.value)} className="font-mono" />
          <Button
            disabled={busy || !user || !password}
            onClick={() =>
              act(async () => {
                await commands.objstoreSetCredentials(info.runtime, { user, password });
                setUser("");
                setPassword("");
              }, "Credentials changed")
            }
          >
            <KeyRound /> Change
          </Button>
          {!s.default_credentials && (
            <Button variant="outline" disabled={busy} title="Back to the defaults" onClick={() => act(() => commands.objstoreSetCredentials(info.runtime, null), "Back to the default credentials")}>
              <RotateCcw /> Defaults
            </Button>
          )}
        </div>
      </Card>
      <Card className="gap-2 px-4 py-3">
        <div className="flex items-center justify-between gap-4">
          <span className="text-sm">Laravel .env (s3 disk)</span>
          <Button variant="outline" size="sm" onClick={() => copy(env, "Lines")}>
            <Copy /> Copy
          </Button>
        </div>
        <pre className="rounded-md bg-muted/40 p-3 font-mono text-xs">{hide(env)}</pre>
      </Card>
      <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="text-sm">Remove data</span>
          <span className="text-xs text-muted-foreground">Deletes every bucket and object. {info.name} must be stopped.</span>
        </div>
        <Button size="sm" variant="outline" disabled={busy || running} title={running ? `Stop ${info.name} first` : undefined} onClick={() => setRemoveData(true)}>
          <Trash2 /> Remove data
        </Button>
      </Card>
      <TypedConfirmDialog
        open={removeData}
        title={`Remove ${info.name}'s data?`}
        description={`Every bucket and object is deleted. ${info.envFile} and the credentials stay.`}
        word={info.id}
        action="Remove data"
        onClose={() => setRemoveData(false)}
        onConfirm={() => act(() => commands.objstoreRemoveData(info.runtime, info.id), `${info.name}'s data removed`)}
      />
    </div>
  );
}
