import { useEffect, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { FolderOpen, LoaderCircle, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { AutostartSwitch } from "@/components/autostart-switch";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands } from "@/lib/bindings";
import { errorText, keys, openFolder, tell } from "@/lib/queries";
import { formatBytes } from "@/lib/servers";
import { setTheme, useThemeChoice, type ThemeChoice } from "@/lib/theme";
import { version } from "../../../package.json";

const THEMES: Record<ThemeChoice, string> = { system: "Same as Windows", dark: "Dark", light: "Light" };

/** What the folders of the data folder hold. One without a line here shows only its name. */
const FOLDERS: Record<string, string> = {
  "android-sdk": "The Android SDK and its packages",
  composer: "Composer, with the global packages of each PHP version",
  downloads: "Downloads that are being installed",
  go: "Go's module and build caches, and its tools",
  gradle: "Gradle's caches and wrapper downloads",
  logs: "Essenv's own logs, of the last 7 days",
  rust: "rustup, the toolchains and Cargo's caches",
  servers: "The data, settings and logs of your servers and databases",
  tools: "phpMyAdmin, pgAdmin and other tools of the servers",
  uv: "uv, and the Python tools installed with it",
  versions: "Every installed version of the languages and servers",
  wsl: "The WSL distributions Essenv made for its Linux servers",
};

const useAppInfo = () => useQuery({ queryKey: keys.appInfo, queryFn: () => commands.appInfo() });

const SEEN = "essenv-crash-seen";

/** Say it once when Essenv crashed the last time it ran (subscribe once, in App). */
export function useCrashNotice(openSettings: () => void) {
  const crash = useAppInfo().data?.crash;
  useEffect(() => {
    if (!crash || localStorage.getItem(SEEN) === String(crash.at)) return;
    localStorage.setItem(SEEN, String(crash.at));
    toast.warning("Essenv crashed the last time it ran", { duration: 15_000, action: { label: "Show why", onClick: openSettings } });
  }, [crash, openSettings]);
}

/** Settings of Essenv itself. */
export function SettingsView() {
  const qc = useQueryClient();
  const theme = useThemeChoice();
  const info = useAppInfo();
  const folders = useQuery({ queryKey: keys.dataFolders, queryFn: () => commands.dataFolders(), staleTime: 5 * 60_000 });
  const total = folders.data?.reduce((sum, f) => sum + (f.size ?? 0), 0);
  const crash = info.data?.crash;

  return (
    <div className="min-h-0 flex-1 overflow-y-auto p-6 [scrollbar-color:var(--border)_transparent] [scrollbar-width:thin]">
      <div className="flex flex-col gap-6">
        <Section title="General">
          <Card className="gap-4 px-4 py-3">
            <div className="flex items-center justify-between gap-4">
              <span className="text-sm">Theme</span>
              <Select value={theme} onValueChange={(v) => setTheme(v as ThemeChoice)}>
                <SelectTrigger className="w-44" aria-label="Theme">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {Object.entries(THEMES).map(([id, name]) => (
                    <SelectItem key={id} value={id}>
                      {name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
            <AutostartSwitch />
          </Card>
        </Section>

        <Section
          title="Data folder"
          action={
            <Button size="sm" variant="ghost" disabled={folders.isFetching} onClick={() => qc.invalidateQueries({ queryKey: keys.dataFolders })}>
              <RefreshCw className={folders.isFetching ? "animate-spin" : ""} /> Refresh
            </Button>
          }
        >
          <PathCard path={info.data?.data_dir} text="Everything Essenv installs and keeps.">
            {total !== undefined ? formatBytes(total) : folders.isError ? null : <LoaderCircle className="size-4 animate-spin text-muted-foreground" />}
          </PathCard>
          {folders.isError && <p className="text-sm text-destructive">{errorText(folders.error)}</p>}
          {folders.data && (
            <Card className="py-0">
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead className="w-36">Folder</TableHead>
                    <TableHead>What it holds</TableHead>
                    <TableHead className="w-28 text-right">Size</TableHead>
                    <TableHead className="w-16" />
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {folders.data.map((f) => (
                    <TableRow key={f.name} className="h-12">
                      <TableCell className="truncate font-mono text-xs">{f.name}</TableCell>
                      <TableCell className="truncate text-muted-foreground" title={FOLDERS[f.name]}>
                        {FOLDERS[f.name]}
                      </TableCell>
                      <TableCell className="text-right">{formatBytes(f.size ?? 0)}</TableCell>
                      <TableCell>
                        <OpenButton label={`Open ${f.name}`} path={f.path} />
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </Card>
          )}
        </Section>

        <Section title="Logs">
          <PathCard path={info.data?.logs_dir} text="What Essenv did and what failed, one file per day. The contents of settings files are never logged." />
          {crash ? (
            <Card className="gap-2 px-4 py-3">
              <div className="flex items-center justify-between gap-4">
                <span className="text-sm text-destructive">Essenv crashed on {new Date(crash.at ?? 0).toLocaleString()}</span>
                <Button size="sm" variant="outline" className="w-28" onClick={() => tell(commands.forgetCrash())}>
                  Dismiss
                </Button>
              </div>
              <pre className="max-h-48 overflow-auto font-mono text-xs whitespace-pre-wrap text-muted-foreground select-text">{crash.text}</pre>
            </Card>
          ) : (
            info.data && <p className="text-xs text-muted-foreground">No crash to show.</p>
          )}
        </Section>

        <p className="font-mono text-xs text-muted-foreground">Essenv {version} (alpha)</p>
      </div>
    </div>
  );
}

function Section({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <div className="flex h-8 items-center justify-between">
        <h3 className="text-sm font-medium">{title}</h3>
        {action}
      </div>
      {children}
    </section>
  );
}

function PathCard({ path, text, children }: { path?: string; text: string; children?: ReactNode }) {
  return (
    <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className="flex items-center gap-2 text-sm">
          {children}
          <span className="truncate font-mono text-xs text-muted-foreground" title={path}>
            {path}
          </span>
        </span>
        <span className="text-xs text-muted-foreground">{text}</span>
      </div>
      <OpenButton label="Open folder" path={path} />
    </Card>
  );
}

function OpenButton({ label, path }: { label: string; path?: string }) {
  return (
    <Button size="icon-sm" variant="ghost" aria-label={label} disabled={!path} onClick={() => openFolder(path!)}>
      <FolderOpen />
    </Button>
  );
}
