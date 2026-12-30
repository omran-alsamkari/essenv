import { useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Controller, useForm, useWatch, type Control, type UseFormRegister } from "react-hook-form";
import { zodResolver } from "@hookform/resolvers/zod";
import { z } from "zod";
import { toast } from "sonner";
import { FolderOpen } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { commands, type Overview, type Runtime, type Site } from "@/lib/bindings";
import { RUNTIME_INFO } from "@/lib/runtimes";
import { ReviewProjectDialog } from "@/components/project-file";
import { errorText, keys, useAction } from "@/lib/queries";
import { fromForm, ProcessFields, processesSchema, toForm, type ProcessValues } from "./process-fields";

const DEFAULT_VERSION = "__default";

const makeSchema = (entryOptional: boolean) =>
  z.object({
    name: z.string().trim().min(1, "Name is required"),
    root: z.string().trim().min(1, "Pick the project folder"),
    version: z.string(),
    entry: entryOptional ? z.string().trim() : z.string().trim().min(1, "Enter a script or command"),
    port: z.number({ error: "Enter a port" }).int().min(1).max(65535),
    processes: processesSchema,
  });

type FormValues = z.infer<ReturnType<typeof makeSchema>>;

/** Create or edit a project of one runtime. `site` is null when closed. */
export function ProjectDialog({
  runtime,
  site,
  isNew,
  overview,
  onClose,
}: {
  runtime: Runtime;
  site: Site | null;
  isNew: boolean;
  overview: Overview;
  onClose: () => void;
}) {
  const info = RUNTIME_INFO[runtime];
  const schema = useMemo(() => makeSchema(!!info.entryOptional), [info.entryOptional]);
  const { register, control, handleSubmit, setValue, getValues, reset, formState } = useForm<FormValues>({
    resolver: zodResolver(schema),
  });
  const errors = formState.errors;
  const versions = overview.installed[runtime] ?? [];

  useEffect(() => {
    if (site) reset({ ...site, version: site.version ?? DEFAULT_VERSION, processes: toForm(site.processes) });
  }, [site, reset]);

  const save = useAction(commands.saveSite);

  // A folder with an essenv.json: offer to set the project up from it instead.
  const [reviewing, setReviewing] = useState<string | null>(null);
  const root = (useWatch({ control, name: "root" }) ?? "").trim();
  const file = useQuery({ queryKey: keys.projectFileIn(root), queryFn: () => commands.projectFileIn(root), enabled: !!site && isNew && !!root, staleTime: 0 });

  const browse = async () => {
    const dir = await open({ directory: true });
    if (typeof dir === "string") {
      setValue("root", dir, { shouldValidate: true });
      if (!getValues("name")) setValue("name", dir.split(/[\\/]/).pop() ?? "");
    }
  };

  const onSubmit = (v: FormValues) => {
    const payload: Site = {
      ...site!,
      ...v,
      runtime,
      version: v.version === DEFAULT_VERSION ? null : v.version,
      hosts_entry: false,
      processes: fromForm(v.processes),
    };
    save.mutate([payload], {
      onSuccess: (warning) => {
        if (warning) toast.warning(warning);
        else toast.success(isNew ? "Project added" : "Project saved");
        onClose();
      },
    });
  };

  return (
    <>
      <ReviewProjectDialog folder={reviewing} onClose={() => setReviewing(null)} />
      <Dialog open={!!site} onOpenChange={(o) => !o && onClose()}>
        <DialogContent className="sm:max-w-xl">
          <DialogHeader>
            <DialogTitle>{isNew ? `New ${info.name} project` : "Edit project"}</DialogTitle>
            <DialogDescription>A project folder and what runs in it.</DialogDescription>
          </DialogHeader>

          <form id="project-form" onSubmit={handleSubmit(onSubmit)} className="-mx-1 grid max-h-[65vh] gap-4 overflow-y-auto px-1 [scrollbar-width:thin]">
            <Field label="Project folder" error={errors.root?.message}>
              <div className="flex gap-2">
                <Input {...register("root")} className="flex-1" />
                <Button type="button" variant="outline" onClick={browse}>
                  <FolderOpen /> Browse
                </Button>
              </div>
            </Field>

            {isNew && (file.data || file.error) && (
              <div className="flex items-center justify-between gap-4 rounded-lg border bg-muted p-3">
                <p className="min-w-0 text-sm break-words">{file.data ? `This folder has an essenv.json: ${file.data}` : errorText(file.error)}</p>
                {file.data && (
                  <Button
                    type="button"
                    size="sm"
                    onClick={() => {
                      setReviewing(root);
                      onClose();
                    }}
                  >
                    Set up from the file
                  </Button>
                )}
              </div>
            )}

            <Field label="Name" error={errors.name?.message}>
              <Input {...register("name")} />
            </Field>

            <Field label={info.entryOptional ? `${info.entryLabel} (optional)` : info.entryLabel} error={errors.entry?.message}>
              <Input {...register("entry")} placeholder={info.entryPlaceholder} className="font-mono" />
            </Field>

            <div className="grid grid-cols-2 gap-4">
              <Field label={info.versionLabel ?? `${info.name} version`}>
                <Controller
                  control={control}
                  name="version"
                  render={({ field }) => (
                    <Select value={field.value} onValueChange={field.onChange}>
                      <SelectTrigger className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value={DEFAULT_VERSION}>Default</SelectItem>
                        {versions.map((v) => (
                          <SelectItem key={v} value={v}>
                            {v}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  )}
                />
              </Field>
              <Field label="Port" error={errors.port?.message}>
                <Input type="number" {...register("port", { valueAsNumber: true })} />
              </Field>
            </div>
            <p className="-mt-2 text-xs text-muted-foreground">
              {info.entryHelp}
            </p>
            <ProcessFields
              runtime={runtime}
              overview={overview}
              control={control as unknown as Control<{ processes: ProcessValues }>}
              register={register as unknown as UseFormRegister<{ processes: ProcessValues }>}
              errors={errors.processes}
            />
          </form>

          <DialogFooter>
            <Button variant="outline" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" form="project-form" disabled={save.isPending}>
              Save
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}

function Field({ label, error, children }: { label: string; error?: string; children: React.ReactNode }) {
  return (
    <div className="grid gap-1.5">
      <Label>{label}</Label>
      {children}
      {error && <p className="text-xs text-destructive">{error}</p>}
    </div>
  );
}
