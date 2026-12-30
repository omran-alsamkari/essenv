import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { toast } from "sonner";
import { BundledToolTab } from "@/components/bundled-tool-tab";
import { RemoveCard } from "@/components/remove-card";
import { commands } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useTaskRunning, useTasks } from "@/lib/tasks";

/** Whether uv is installed (the Tools tab needs it). */
export function useUvStatus() {
  return useQuery({
    queryKey: keys.uvStatus,
    queryFn: () => commands.uvStatus(),
    staleTime: 5 * 60_000,
  });
}

/**
 * uv, the fast Python package manager: its version and switching to any release (like pip).
 * When installed, Essenv uses it for global packages, tools and virtual environments.
 */
export function UvTab() {
  const tasks = useTasks();
  // Same query as the table below (no extra call), so the card shows together with it.
  const overview = useQuery({ queryKey: keys.uv, queryFn: () => commands.uvOverview(), staleTime: 60_000 });
  const installed = !!overview.data?.rows[0]?.tool;
  const [acting, setBusy] = useState(false);
  const busy = useTaskRunning("uv") || acting;

  const remove = async () => {
    setBusy(true);
    try {
      await tasks.run("Remove uv", commands.uvRemove, { scope: "uv", cancel: false });
      toast.success("uv removed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex flex-col gap-5">
      <BundledToolTab
        runtimeLabel="uv"
        toolLabel="uv"
        firstColumn="Package manager"
        versionColumn="Version"
        queryKey={keys.uv}
        intro="uv is a fast Python package manager (replaces pip, venv and pipx). When installed, Essenv uses it for global packages, tools and virtual environments; uv and uvx also work in any terminal."
        load={() => commands.uvOverview()}
        install={(_, version) => commands.installUv(version)}
        describe={(_, version) => ({
          title: `Installing uv ${version}`,
          success: `uv ${version} installed`,
        })}
      />
      {installed && (
        <RemoveCard
          name="uv"
          busy={busy}
          onRemove={remove}
          help="Deletes uv and uvx, every tool installed with uv and uv's download cache. Essenv goes back to pip."
          confirm="uv and uvx are deleted and taken off your PATH, together with every tool installed with uv (Tools tab) and uv's download cache. Global packages and virtual environments use pip again. Virtual environments you already made keep working."
        />
      )}
    </div>
  );
}
