import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  CircleCheck,
  CircleHelp,
  CircleX,
  ClipboardCheck,
  Coffee,
  Download,
  LoaderCircle,
  RefreshCw,
  Smartphone,
  TriangleAlert,
} from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  commands,
  type ReqState,
  type Requirement,
  type Site,
} from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useTasks } from "@/lib/tasks";
import { cn } from "@/lib/utils";

const ICON: Record<ReqState, { icon: typeof CircleCheck; className: string }> =
  {
    Ok: { icon: CircleCheck, className: "text-success" },
    Missing: { icon: CircleX, className: "text-destructive" },
    Warning: { icon: TriangleAlert, className: "text-warning" },
    Error: { icon: CircleX, className: "text-destructive" },
    Unknown: { icon: CircleHelp, className: "text-muted-foreground" },
  };

/** The Requirements button of a Flutter project row. */
export function RequirementsButton({ onClick }: { onClick: () => void }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon-sm"
          onClick={onClick}
          aria-label="Android requirements"
        >
          <ClipboardCheck />
        </Button>
      </TooltipTrigger>
      <TooltipContent>Android requirements</TooltipContent>
    </Tooltip>
  );
}

/**
 * What a Flutter project's Android build needs (from its Gradle files and its Flutter version), and
 * what is missing on this machine, with a button for each fix.
 */
export function RequirementsDialog({
  site,
  onClose,
  onOpenJava,
  onOpenAndroid,
}: {
  site: Site | null;
  onClose: () => void;
  onOpenJava: () => void;
  onOpenAndroid: () => void;
}) {
  const tasks = useTasks();
  const reqs = useQuery({
    queryKey: [...keys.flutterRequirements, site?.id],
    queryFn: () => commands.flutterRequirements(site!.id),
    enabled: !!site,
    staleTime: 0,
  });
  const [busy, setBusy] = useState<string | null>(null);

  const install = async (r: Requirement) => {
    if (!r.package) return;
    setBusy(r.package);
    try {
      await tasks.run(`Install ${r.name} ${r.needed}`, () =>
        commands.androidPackage("Install", r.package!),
      );
      toast.success(`Installed ${r.name} ${r.needed}`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const open = (go: () => void) => {
    onClose();
    go();
  };

  const fix = (r: Requirement) => {
    switch (r.fix) {
      case "InstallSdkPackage":
        return (
          <Button
            size="sm"
            variant="outline"
            disabled={!!busy}
            onClick={() => install(r)}
          >
            {busy === r.package ? (
              <LoaderCircle className="animate-spin" />
            ) : (
              <Download />
            )}{" "}
            Install
          </Button>
        );
      case "OpenAndroid":
        return (
          <Button
            size="sm"
            variant="outline"
            onClick={() => open(onOpenAndroid)}
          >
            <Smartphone /> Android SDK
          </Button>
        );
      case "OpenJava":
        return (
          <Button size="sm" variant="outline" onClick={() => open(onOpenJava)}>
            <Coffee /> Java
          </Button>
        );
      default:
        return null;
    }
  };

  const data = reqs.data;
  return (
    <Dialog open={!!site} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-4xl">
        <DialogHeader>
          <DialogTitle>Android requirements of “{site?.name}”</DialogTitle>
          <DialogDescription>
            Read from the project's Gradle files and checked against Flutter{" "}
            {data?.flutter ?? "(none installed)"}, Essenv's Android SDK, the
            Gradle home and your default JDK.
          </DialogDescription>
        </DialogHeader>

        {reqs.isLoading && (
          <div className="flex h-40 items-center justify-center text-sm text-muted-foreground">
            <LoaderCircle className="mr-2 size-4 animate-spin" /> Reading the
            project…
          </div>
        )}
        {reqs.isError && (
          <p className="text-sm text-destructive">{errorText(reqs.error)}</p>
        )}
        {data && !data.android && (
          <p className="py-10 text-center text-sm text-muted-foreground">
            This project has no android folder. Run{" "}
            <span className="font-mono">
              flutter create --platforms=android .
            </span>{" "}
            in it to add Android.
          </p>
        )}
        {data && data.android && (
          <div className="max-h-[60vh] overflow-y-auto rounded-md border">
            <Table className="table-fixed">
              <TableHeader>
                <TableRow>
                  <TableHead className="w-48">Needs</TableHead>
                  <TableHead className="w-40">Version</TableHead>
                  <TableHead>On this machine</TableHead>
                  <TableHead className="w-36" />
                </TableRow>
              </TableHeader>
              <TableBody>
                {data.items.map((r) => {
                  const { icon: Icon, className } = ICON[r.state];
                  return (
                    <TableRow key={r.name} className="h-14">
                      <TableCell className="font-medium">
                        <div className="flex items-center gap-2">
                          <Icon className={cn("size-4 shrink-0", className)} />
                          <span className="truncate">{r.name}</span>
                        </div>
                      </TableCell>
                      <TableCell
                        className="truncate font-mono text-xs"
                        title={r.needed}
                      >
                        {r.needed}
                      </TableCell>
                      <TableCell>
                        <div className="truncate">{r.found}</div>
                        {r.note && (
                          <div
                            className="truncate text-xs text-muted-foreground"
                            title={r.note}
                          >
                            {r.note}
                          </div>
                        )}
                      </TableCell>
                      <TableCell className="text-right">{fix(r)}</TableCell>
                    </TableRow>
                  );
                })}
              </TableBody>
            </Table>
          </div>
        )}
        <div className="flex justify-end">
          <Button
            size="sm"
            variant="ghost"
            disabled={reqs.isFetching || !site}
            onClick={() => reqs.refetch()}
          >
            <RefreshCw className={cn(reqs.isFetching && "animate-spin")} />{" "}
            Check again
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
