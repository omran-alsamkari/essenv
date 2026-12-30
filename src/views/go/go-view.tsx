import { useState } from "react";
import { toast } from "sonner";
import { GlobalPackagesTab } from "@/components/global-packages-tab";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { commands, type Overview } from "@/lib/bindings";
import { errorText } from "@/lib/queries";
import { formatBytes } from "@/lib/servers";
import { RuntimePage } from "@/views/runtime/runtime-page";
import { CachesTab } from "./caches-tab";

/** Go tools people install with `go install` (package paths: Go has no registry names). */
const POPULAR = [
  "golang.org/x/tools/gopls",
  "github.com/go-delve/delve/cmd/dlv",
  "honnef.co/go/tools/cmd/staticcheck",
  "github.com/air-verse/air",
  "golang.org/x/tools/cmd/goimports",
];

/** Go versions and Go projects. Go's caches live in Essenv\go; the last uninstall offers to delete them. */
export function GoView({ overview }: { overview: Overview }) {
  // Size of Essenv\go, asked about after the last version was uninstalled.
  const [leftover, setLeftover] = useState<number | null>(null);
  const [removing, setRemoving] = useState(false);

  const afterUninstall = async (_version: string, left: number) => {
    if (left > 0) return;
    try {
      const size = await commands.goHomeSize();
      if (size !== null && size > 0) setLeftover(size);
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  const remove = async () => {
    setRemoving(true);
    try {
      await commands.goRemoveHome();
      toast.success("Deleted Go's caches");
      setLeftover(null);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setRemoving(false);
    }
  };

  return (
    <>
      <RuntimePage
        runtime="Go"
        overview={overview}
        onUninstalled={afterUninstall}
        extraTabs={[
          {
            value: "globals",
            label: "Global packages",
            content: (
              <GlobalPackagesTab
                manager="Go"
                label="go install"
                versions={overview.installed.Go ?? []}
                defaultVersion={overview.config.default_go}
                popular={POPULAR}
                example="golang.org/x/tools/gopls or github.com/air-verse/air@1.61.7"
                emptyVersionsHint="No Go version installed yet. Install one from the Versions tab."
              />
            ),
          },
          { value: "caches", label: "Caches", content: <CachesTab /> },
        ]}
      />
      <Dialog open={leftover !== null} onOpenChange={(o) => !o && !removing && setLeftover(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Delete Go's caches too?</DialogTitle>
            <DialogDescription>
              No Go version is left. Go's downloaded modules and build cache are still in Essenv's folder (go,{" "}
              {leftover !== null ? formatBytes(leftover) : ""}). Keep them if you will install Go again soon.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" disabled={removing} onClick={() => setLeftover(null)}>
              Keep
            </Button>
            <Button variant="destructive" disabled={removing} onClick={remove} autoFocus>
              Delete
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
