import { lazy, Suspense, useState } from "react";
import { skipToken, useQuery, useQueryClient, type QueryKey } from "@tanstack/react-query";
import { RefreshCw, Save } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import type { CodeLanguage } from "@/components/code-editor";
import { errorText } from "@/lib/queries";

// CodeMirror is only downloaded when an editor is first shown.
const CodeEditor = lazy(() => import("@/components/code-editor"));

export type ConfigFile = { path: string; text: string };

/** Unsaved text of a file, and the file's text it was made from. */
type Draft = { text: string; base: string };

// Line endings do not count as a change (the editor keeps the file's own).
const sameText = (a: string, b: string) => a.replace(/\r\n/g, "\n") === b.replace(/\r\n/g, "\n");

/**
 * Editor for one settings file (.npmrc, php.ini, pip.ini, ...): shows the path, Reload and Save,
 * marks unsaved changes and saves with Ctrl+S. Reload asks before throwing away unsaved edits.
 * Unsaved text is kept per file (in the query cache) until it is saved or discarded: leaving the
 * tab, a save that is still running or the file changing underneath never throws it away.
 */
export function ConfigEditor({
  queryKey,
  load,
  save,
  placeholder,
  savedMessage = "Saved",
  savedAction,
  language = "ini",
}: {
  /** A button on the "saved" toast, e.g. Shut down WSL so the settings take effect. */
  savedAction?: { label: string; onClick: () => void };
  queryKey: QueryKey;
  load: () => Promise<ConfigFile>;
  save: (text: string) => Promise<unknown>;
  placeholder?: string;
  savedMessage?: string;
  /** Syntax highlighting: INI (php.ini, .npmrc) or JSON (Composer). */
  language?: CodeLanguage;
}) {
  const qc = useQueryClient();
  const file = useQuery({ queryKey, queryFn: load, staleTime: 0 });
  const draftKey = ["draft", ...queryKey];
  const draft = useQuery<Draft | null>({ queryKey: draftKey, queryFn: skipToken, initialData: null, staleTime: Infinity, gcTime: Infinity }).data;
  const [saving, setSaving] = useState(false);

  const current = file.data?.text ?? "";
  const text = draft?.text ?? current;
  const dirty = file.data !== undefined && !sameText(text, current);
  // Changed by something else (the quick settings, another program) since the first unsaved edit.
  const changedOutside = dirty && draft != null && !sameText(draft.base, current);

  const edit = (next: string) =>
    qc.setQueryData<Draft | null>(draftKey, (old) => (sameText(next, current) ? null : { text: next, base: old?.base ?? current }));

  const doSave = async () => {
    if (!dirty || saving) return;
    if (changedOutside && !window.confirm("The file changed since you started editing. Save your text over those changes?")) return;
    setSaving(true);
    try {
      await save(text);
      qc.setQueryData<ConfigFile>(queryKey, (old) => old && { ...old, text });
      // What was typed while it was saving stays unsaved.
      qc.setQueryData<Draft | null>(draftKey, (now) => (now && !sameText(now.text, text) ? { text: now.text, base: text } : null));
      toast.success(savedMessage, savedAction ? { action: savedAction, duration: 10_000 } : undefined);
      await qc.invalidateQueries({ queryKey });
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setSaving(false);
    }
  };

  const reload = () => {
    if (dirty && !window.confirm("Discard your unsaved changes and reload the file?")) return;
    qc.setQueryData<Draft | null>(draftKey, null);
    file.refetch().then((r) => r.isError && toast.error(errorText(r.error)));
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <div className="flex items-center justify-between gap-4">
        <span className="flex min-w-0 items-center gap-2 text-xs">
          <span className="truncate font-mono text-muted-foreground">{file.data?.path}</span>
          {dirty && <span className="shrink-0 text-warning">● unsaved{changedOutside && ", the file changed meanwhile"}</span>}
        </span>
        <div className="flex shrink-0 gap-2">
          <Button variant="outline" onClick={reload}>
            <RefreshCw /> Reload
          </Button>
          <Button onClick={doSave} disabled={!dirty || saving}>
            <Save /> Save
          </Button>
        </div>
      </div>
      {file.isError && !file.data ? (
        <p className="text-sm text-destructive">Could not read the file: {errorText(file.error)}</p>
      ) : !file.data ? (
        // Not an empty editor that is filled later: Ctrl+Z would empty the file again.
        <div className="min-h-64 flex-1 rounded-md border" />
      ) : (
        <Suspense fallback={<div className="min-h-64 flex-1 rounded-md border" />}>
          <CodeEditor key={JSON.stringify(queryKey)} value={text} onChange={edit} language={language} placeholder={placeholder} onSave={doSave} />
        </Suspense>
      )}
    </div>
  );
}
