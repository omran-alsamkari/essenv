import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Download, LoaderCircle, TriangleAlert } from "lucide-react";
import { toast } from "sonner";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { commands, type VcRuntime } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";

/**
 * Shown only when an installed version cannot start because the Microsoft Visual C++ runtime is
 * missing or too old (PHP, Apache). Offers to download and run Microsoft's installer.
 */
export function VcRuntimeBanner({
  installed,
  name = "PHP",
  check = commands.phpVcRuntime,
}: {
  installed: string[];
  name?: string;
  check?: () => Promise<VcRuntime>;
}) {
  const status = useQuery({ queryKey: [...keys.vcRuntime, name, installed.join(",")], queryFn: check, enabled: installed.length > 0 });
  const [busy, setBusy] = useState(false);

  const broken = status.data?.broken ?? [];
  if (broken.length === 0) return null;

  const install = async () => {
    setBusy(true);
    try {
      await commands.phpInstallVcRuntime();
      toast.success("Visual C++ runtime installed");
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Alert className="border-warning/40 text-warning">
      <TriangleAlert />
      <AlertTitle>Visual C++ runtime missing or too old</AlertTitle>
      <AlertDescription className="flex items-center justify-between gap-4">
        <span>
          {name} {broken.join(", ")} cannot start without Microsoft's Visual C++ Redistributable
          {status.data?.installed ? ` (installed: ${status.data.installed})` : " (not installed)"}.
        </span>
        <Button size="sm" variant="outline" disabled={busy} onClick={install} className="shrink-0">
          {busy ? <LoaderCircle className="animate-spin" /> : <Download />}
          {busy ? "Installing…" : "Install Visual C++ runtime"}
        </Button>
      </AlertDescription>
    </Alert>
  );
}
