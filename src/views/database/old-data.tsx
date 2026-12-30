import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowUpFromLine, LoaderCircle, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { commands, type OtherData } from "@/lib/bindings";
import { errorText } from "@/lib/queries";
import { formatBytes, serverKeys } from "@/lib/servers";
import { useTasks } from "@/lib/tasks";
import { TypedConfirmDialog } from "./parts";

/**
 * PostgreSQL and MongoDB keep one data folder per major: the other majors' folders, with Remove and
 * for PostgreSQL Upgrade (pg_upgrade into the current version, which needs that old version
 * installed too). MongoDB upgrades data one major at a time inside the server: left to the user.
 */
export function OldDataCards({ id, name, running, current }: { id: string; name: string; running: boolean; current: string | null }) {
  const canUpgrade = id === "postgresql";
  const tasks = useTasks();
  const info = useQuery({ queryKey: serverKeys.info(id), queryFn: () => commands.databaseInfo(id) });
  const [busy, setBusy] = useState<string | null>(null);
  const [removing, setRemoving] = useState<OtherData | null>(null);
  const others = info.data?.other_data ?? [];
  if (others.length === 0) return null;

  const act = async (key: string, what: () => Promise<unknown>, done: string) => {
    setBusy(key);
    try {
      await what();
      toast.success(done);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <>
      {others.map((d) => {
        const newer = current !== null && d.major < Number(current.split(".")[0]);
        const why = running
          ? `Stop ${name} first`
          : !newer
            ? "Only data of an older major can be upgraded"
            : !d.old_version
              ? `pg_upgrade needs PostgreSQL ${d.major} installed too (Versions tab)`
              : undefined;
        return (
          <Card key={d.major} className="flex-row items-center justify-between gap-4 px-4 py-3">
            <div className="flex min-w-0 flex-col gap-0.5">
              <span className="text-sm">
                {name} {d.major}'s data <span className="text-muted-foreground tabular-nums">({formatBytes(d.size ?? 0)})</span>
              </span>
              <span className="truncate text-xs text-muted-foreground" title={d.path}>
                {!newer
                  ? `Not used by the current version. ${d.path}`
                  : canUpgrade
                    ? `Not used by ${current}. Upgrade copies its databases into ${current}'s (which must have none yet); the folder stays until you remove it.`
                    : `Not used by ${current}, which starts with its own data folder. MongoDB upgrades data one major at a time (setFeatureCompatibilityVersion); the folder stays until you remove it.`}
              </span>
            </div>
            <div className="flex shrink-0 gap-2">
              {canUpgrade && (
              <Button
                size="sm"
                variant="outline"
                className="w-28"
                disabled={why !== undefined || busy !== null}
                title={why}
                onClick={() => act(`up-${d.major}`, () => tasks.run(`Upgrade PostgreSQL ${d.major}'s data`, () => commands.postgresUpgradeData(d.major)), "Data upgraded")}
              >
                {busy === `up-${d.major}` ? <LoaderCircle className="animate-spin" /> : <ArrowUpFromLine />} Upgrade
              </Button>
              )}
              <Button size="sm" variant="outline" className="w-28" disabled={busy !== null} onClick={() => setRemoving(d)}>
                {busy === `rm-${d.major}` ? <LoaderCircle className="animate-spin" /> : <Trash2 />} Remove
              </Button>
            </div>
          </Card>
        );
      })}
      <TypedConfirmDialog
        open={removing !== null}
        title={`Remove ${name} ${removing?.major}'s data?`}
        description={`Deletes ${removing?.path} with every database in it. It cannot be undone.`}
        word={`${id}-${removing?.major}`}
        action="Remove data"
        onClose={() => setRemoving(null)}
        onConfirm={() => {
          const d = removing!;
          return act(`rm-${d.major}`, () => commands.databaseRemoveOldData(id, d.major), `${name} ${d.major}'s data removed`);
        }}
      />
    </>
  );
}
