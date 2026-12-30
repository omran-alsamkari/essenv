// Optional per-version PHP features, shown next to "Set as default" on the Versions tab.
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Bug, BugOff, Eraser, LoaderCircle, ScrollText, ShieldCheck, ShieldPlus } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { LogViewer } from "@/components/log-viewer";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { commands, type PhpOptions } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";

/** Keyed by the installed versions, so it reloads when a version is installed or removed. */
export function usePhpOptions(installed: string[]) {
  return useQuery({ queryKey: [...keys.phpOptions, installed.join(",")], queryFn: () => commands.phpOptions() });
}

export function PhpVersionOptions({ version, installed }: { version: string; installed: string[] }) {
  const all = usePhpOptions(installed);
  const opts = all.data?.find((o) => o.version === version);
  if (!opts) return null;
  return (
    <>
      <CertificateButton opts={opts} />
      <XdebugButton opts={opts} />
      <ErrorLogButton opts={opts} />
    </>
  );
}

function ErrorLogButton({ opts }: { opts: PhpOptions }) {
  const [open, setOpen] = useState(false);

  const show = async () => {
    if (!opts.error_log) {
      try {
        await commands.phpEnableErrorLog(opts.version);
        toast.success(`PHP ${opts.version} now logs errors. Restart running PHP projects to apply.`);
      } catch (e) {
        toast.error(errorText(e));
        return;
      }
    }
    setOpen(true);
  };

  return (
    <>
      <Tooltip>
        <TooltipTrigger asChild>
          <Button size="icon-sm" variant="ghost" onClick={show} aria-label="Error log">
            <ScrollText />
          </Button>
        </TooltipTrigger>
        <TooltipContent className="max-w-64">
          {opts.error_log ? "Show the PHP error log." : "Turn on error logging to a file and show it."}
        </TooltipContent>
      </Tooltip>
      {open && <ErrorLogDialog version={opts.version} onClose={() => setOpen(false)} />}
    </>
  );
}

function ErrorLogDialog({ version, onClose }: { version: string; onClose: () => void }) {
  // Re-read the file every second while the dialog is open.
  const log = useQuery({ queryKey: [...keys.phpErrorLog, version], queryFn: () => commands.phpErrorLog(version), refetchInterval: 1000 });

  const clear = async () => {
    try {
      await commands.phpClearErrorLog(version);
    } catch (e) {
      toast.error(errorText(e));
    }
  };

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-3xl">
        <DialogHeader className="flex-row items-center justify-between pr-8">
          <div className="grid gap-1">
            <DialogTitle>PHP {version} error log</DialogTitle>
            <DialogDescription>Live: new errors appear as PHP writes them.</DialogDescription>
          </div>
          <Button size="sm" variant="outline" onClick={clear}>
            <Eraser /> Clear
          </Button>
        </DialogHeader>
        <LogViewer lines={log.data ?? []} />
      </DialogContent>
    </Dialog>
  );
}

function XdebugButton({ opts }: { opts: PhpOptions }) {
  const [busy, setBusy] = useState(false);

  const toggle = async () => {
    setBusy(true);
    const on = !opts.xdebug;
    try {
      const warning = await commands.phpSetXdebug(opts.version, on);
      if (warning) toast.warning(`Xdebug ${on ? "enabled" : "disabled"}, but PHP reports: ${warning}`);
      else toast.success(`Xdebug ${on ? "on" : "off"} for PHP ${opts.version}. Restart running PHP projects to apply.`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          size="icon-sm"
          variant="ghost"
          disabled={busy}
          onClick={toggle}
          aria-label={opts.xdebug ? "Xdebug on" : "Xdebug off"}
          className={opts.xdebug ? "text-success" : "text-muted-foreground"}
        >
          {busy ? <LoaderCircle className="animate-spin" /> : opts.xdebug ? <Bug /> : <BugOff />}
        </Button>
      </TooltipTrigger>
      <TooltipContent className="max-w-64">
        <span className="font-medium">{opts.xdebug ? "Xdebug on" : "Xdebug off"}.</span>{" "}
        {opts.xdebug
          ? "Debugging is on (port 9003, starts on XDEBUG_TRIGGER). Click to turn it off; Xdebug slows PHP down."
          : "Click to turn on step debugging. Downloads Xdebug the first time."}
      </TooltipContent>
    </Tooltip>
  );
}

function CertificateButton({ opts }: { opts: PhpOptions }) {
  const [busy, setBusy] = useState(false);

  const install = async () => {
    setBusy(true);
    try {
      await commands.phpInstallCertificate(opts.version);
      toast.success(`CA certificate ${opts.certificate ? "updated" : "installed"} for PHP ${opts.version}`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          size="icon-sm"
          variant="ghost"
          disabled={busy}
          onClick={install}
          aria-label={opts.certificate ? "Certificate" : "Install certificate"}
          className={opts.certificate ? "text-success" : "text-muted-foreground"}
        >
          {busy ? <LoaderCircle className="animate-spin" /> : opts.certificate ? <ShieldCheck /> : <ShieldPlus />}
        </Button>
      </TooltipTrigger>
      <TooltipContent className="max-w-64">
        <span className="font-medium">{opts.certificate ? "Certificate installed." : "No CA certificate."}</span>{" "}
        {opts.certificate
          ? "CA certificates are installed. Click to download the latest bundle."
          : "Downloads Mozilla's CA bundle and sets curl.cainfo / openssl.cafile. Fixes \"SSL certificate problem\" in Composer and curl."}
      </TooltipContent>
    </Tooltip>
  );
}
