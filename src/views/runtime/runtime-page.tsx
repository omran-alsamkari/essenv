import { useState, type ReactNode } from "react";
import { Plus } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import type { Overview, Runtime, Site } from "@/lib/bindings";
import { errorText } from "@/lib/queries";
import { RUNTIME_INFO } from "@/lib/runtimes";
import { newProject } from "./new-project";
import { ProjectDialog } from "./project-dialog";
import { ProjectsTab } from "./projects-tab";
import { VersionsTab, type VersionOptions } from "./versions-tab";

export type ExtraTab = {
  value: string;
  label: string;
  content: ReactNode;
  /** Content that manages its own height (e.g. a full-height editor) instead of scrolling. */
  fill?: boolean;
};

const SCROLL = "min-h-0 flex-1 overflow-y-auto p-6 [scrollbar-color:var(--border)_transparent] [scrollbar-width:thin]";
const FILL = "flex min-h-0 flex-1 flex-col p-6";

/**
 * Shared layout for a runtime: tabs on the left (Projects, Versions, then runtime-specific ones),
 * "New Project" on the right.
 */
export function RuntimePage({
  runtime,
  overview,
  extraTabs = [],
  versionOptions,
  banner,
  versionsTab,
  projectActions,
  onUninstalled,
}: {
  runtime: Runtime;
  overview: Overview;
  extraTabs?: ExtraTab[];
  /** Runtime-specific buttons next to "Set as default" on each installed version. */
  versionOptions?: VersionOptions;
  /** Notice shown under the tab bar on every tab (e.g. a missing system dependency). Render null to hide. */
  banner?: ReactNode;
  /** Replaces the shared Versions tab (Rust: rustup toolchains). */
  versionsTab?: { label?: string; content: ReactNode };
  /** Runtime-specific buttons on each project row (Flutter: Requirements). */
  projectActions?: (site: Site) => ReactNode;
  /** After a version was uninstalled (Go: offer to delete its caches when it was the last). */
  onUninstalled?: (version: string, left: number) => void;
}) {
  const info = RUNTIME_INFO[runtime];
  const [tab, setTab] = useState("projects");
  const [editing, setEditing] = useState<{ site: Site; isNew: boolean } | null>(null);

  const create = async () => {
    try {
      setEditing({ site: await newProject(runtime, overview), isNew: true });
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  return (
    <Tabs value={tab} onValueChange={setTab} className="flex min-h-0 flex-1 flex-col gap-0">
      {/* Narrow windows: the tabs scroll sideways and New Project wraps below them. */}
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-4 gap-y-2 px-6 pt-4">
        <TabsList className="max-w-full justify-start overflow-x-auto [scrollbar-width:none]">
          <TabsTrigger value="projects">{info.name} projects</TabsTrigger>
          <TabsTrigger value="versions">{versionsTab?.label ?? "Versions"}</TabsTrigger>
          {extraTabs.map((t) => (
            <TabsTrigger key={t.value} value={t.value}>
              {t.label}
            </TabsTrigger>
          ))}
        </TabsList>
        <Button onClick={create}>
          <Plus /> New Project
        </Button>
      </div>
      {banner && <div className="shrink-0 px-6 pt-4 empty:hidden">{banner}</div>}

      <TabsContent value="projects" className={SCROLL}>
        <ProjectsTab
          runtime={runtime}
          overview={overview}
          onEdit={(site) => setEditing({ site, isNew: false })}
          onNew={create}
          rowActions={projectActions}
        />
      </TabsContent>
      <TabsContent value="versions" className={SCROLL}>
        {versionsTab?.content ?? <VersionsTab runtime={runtime} overview={overview} options={versionOptions} onUninstalled={onUninstalled} />}
      </TabsContent>
      {extraTabs.map((t) => (
        <TabsContent key={t.value} value={t.value} className={t.fill ? FILL : SCROLL}>
          {t.content}
        </TabsContent>
      ))}

      <ProjectDialog
        runtime={runtime}
        site={editing?.site ?? null}
        isNew={editing?.isNew ?? false}
        overview={overview}
        onClose={() => setEditing(null)}
      />
    </Tabs>
  );
}
