import { useState, type ReactNode } from "react";
import { LoaderCircle, Trash2 } from "lucide-react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";

type Props = {
  /** What is removed, e.g. "Rust", "Android SDK". */
  name: string;
  /** One line under the title: what goes. */
  help: ReactNode;
  /** The confirmation text. */
  confirm: ReactNode;
  busy: boolean;
  onRemove: () => void;
};

/** "Remove <name>" card for something Essenv installed, asking first. */
export function RemoveCard({ help, ...props }: Props) {
  return (
    <Card className="flex-row items-center justify-between gap-4 px-4 py-3">
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className="text-sm">Remove {props.name}</span>
        <span className="text-xs text-muted-foreground">{help}</span>
      </div>
      <RemoveButton {...props} size="sm" />
    </Card>
  );
}

type ButtonProps = Omit<Props, "help" | "busy"> & {
  busy?: boolean;
  /** Off without the spinner: something else is going on. */
  disabled?: boolean;
};

/** Just the Remove button with its confirmation, for a row that has other buttons. */
export function RemoveButton({ busy = false, disabled = false, size = "default", ...question }: ButtonProps & { size?: "sm" | "default" }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button size={size} variant="outline" className="w-28 shrink-0" disabled={busy || disabled} onClick={() => setOpen(true)}>
        {busy ? <LoaderCircle className="animate-spin" /> : <Trash2 />} Remove
      </Button>
      <Question {...question} open={open} onOpenChange={setOpen} />
    </>
  );
}

/** The trash icon of a table row, asking first. */
export function RemoveIconButton({ busy = false, disabled = false, label, ...question }: ButtonProps & { label?: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button size="icon-sm" variant="ghost" aria-label={label ?? `Remove ${question.name}`} disabled={busy || disabled} onClick={() => setOpen(true)}>
        {busy ? <LoaderCircle className="animate-spin" /> : <Trash2 />}
      </Button>
      <Question {...question} open={open} onOpenChange={setOpen} />
    </>
  );
}

function Question({
  name,
  confirm,
  onRemove,
  ...dialog
}: Pick<Props, "name" | "confirm" | "onRemove"> & { open: boolean; onOpenChange: (open: boolean) => void }) {
  return (
    <AlertDialog {...dialog}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Remove {name}?</AlertDialogTitle>
          <AlertDialogDescription>{confirm}</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction variant="destructive" onClick={onRemove}>
            Remove {name}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
