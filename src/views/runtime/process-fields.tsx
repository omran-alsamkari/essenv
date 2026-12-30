import { Controller, useFieldArray, useWatch, type Control, type FieldErrors, type UseFormRegister } from "react-hook-form";
import { Plus, Trash2 } from "lucide-react";
import { z } from "zod";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { Overview, Process, Runtime } from "@/lib/bindings";
import { RUNTIME_INFO } from "@/lib/runtimes";

const LANGUAGES: Runtime[] = ["Php", "Node", "Python", "Go", "Rust", "Java", "Kotlin", "Gradle", "Flutter"];
/** Select items need a value: the project's language, the default version. */
const SAME = "__same";
const DEFAULT = "__default";

/** The same limits as Rust's `Process::check`, which has the last word. */
export const processesSchema = z
  .array(
    z.object({
      name: z
        .string()
        .trim()
        .min(1, "Name it")
        .max(30, "At most 30 characters")
        .regex(/^[\p{L}\p{N} ._:-]+$/u, "Letters, digits, spaces and - _ . : only")
        .refine((n) => n.toLowerCase() !== "main", "The project's own process is called main"),
      command: z.string().trim().min(1, "Enter a command"),
      runtime: z.string(),
      version: z.string(),
      port: z.number({ error: "Enter a port, or leave it empty" }).int().min(1).max(65535).nullable(),
      restart: z.boolean(),
    }),
  )
  .max(16, "At most 16 more processes")
  .superRefine((all, ctx) => {
    all.forEach((p, n) => {
      if (all.slice(0, n).some((q) => q.name.toLowerCase() === p.name.toLowerCase()))
        ctx.addIssue({ code: "custom", path: [n, "name"], message: "Another process has this name" });
    });
  });

export type ProcessValues = z.infer<typeof processesSchema>;
type WithProcesses = { processes: ProcessValues };

export const toForm = (all: Process[] | undefined): ProcessValues =>
  (all ?? []).map((p) => ({ name: p.name, command: p.command, runtime: p.runtime ?? SAME, version: p.version ?? DEFAULT, port: p.port ?? null, restart: p.restart ?? false }));

export const fromForm = (all: ProcessValues): Process[] =>
  all.map((p) => ({
    name: p.name,
    command: p.command,
    runtime: p.runtime === SAME ? null : (p.runtime as Runtime),
    version: p.runtime === SAME || p.version === DEFAULT ? null : p.version,
    port: p.port,
    restart: p.restart,
  }));

/** "More processes" of the project form: what runs next to the project's main command. */
export function ProcessFields({
  runtime,
  overview,
  control,
  register,
  errors,
}: {
  runtime: Runtime;
  overview: Overview;
  control: Control<WithProcesses>;
  register: UseFormRegister<WithProcesses>;
  errors: FieldErrors<WithProcesses>["processes"];
}) {
  const { fields, append, remove } = useFieldArray({ control, name: "processes" });
  const values = useWatch({ control, name: "processes" });
  const languages = LANGUAGES.filter((rt) => rt !== runtime && overview.installed[rt]?.length);

  return (
    <div className="grid gap-2">
      <div className="flex items-center justify-between gap-4">
        <div className="grid gap-0.5">
          <Label>More processes</Label>
          <p className="text-xs text-muted-foreground">Start and stop with the project: a queue worker, Vite, a second server.</p>
        </div>
        <Button type="button" size="sm" variant="outline" className="w-28" onClick={() => append({ name: "", command: "", runtime: SAME, version: DEFAULT, port: null, restart: false })}>
          <Plus /> Add
        </Button>
      </div>
      {errors?.root?.message && <p className="text-xs text-destructive">{errors.root.message}</p>}
      {fields.map((f, n) => {
        const language = values?.[n]?.runtime ?? SAME;
        const versions = language === SAME ? [] : (overview.installed[language as Runtime] ?? []);
        const e = errors?.[n];
        const problem = e?.name?.message ?? e?.command?.message ?? e?.port?.message;
        return (
          <div key={f.id} role="group" aria-label={`Process ${n + 1}`} className="grid gap-2 rounded-lg border p-3">
            <div className="flex gap-2">
              <Input {...register(`processes.${n}.name`)} placeholder="queue" aria-label="Process name" className="w-36" />
              <Input {...register(`processes.${n}.command`)} placeholder="php artisan queue:work" aria-label="Process command" className="flex-1 font-mono" />
              <Button type="button" size="icon" variant="ghost" aria-label="Remove process" onClick={() => remove(n)}>
                <Trash2 />
              </Button>
            </div>
            <div className="flex items-center gap-2">
              <Controller
                control={control}
                name={`processes.${n}.runtime`}
                render={({ field }) => (
                  <Select value={field.value} onValueChange={field.onChange}>
                    <SelectTrigger className="w-36" aria-label="Process language">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value={SAME}>{RUNTIME_INFO[runtime].name}</SelectItem>
                      {languages.map((rt) => (
                        <SelectItem key={rt} value={rt}>
                          {RUNTIME_INFO[rt].name}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                )}
              />
              {language === SAME ? (
                <span className="w-36 text-xs text-muted-foreground">The project's version</span>
              ) : (
                <Controller
                  control={control}
                  name={`processes.${n}.version`}
                  render={({ field }) => (
                    <Select value={field.value} onValueChange={field.onChange}>
                      <SelectTrigger className="w-36" aria-label="Process version">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value={DEFAULT}>Default</SelectItem>
                        {versions.map((v) => (
                          <SelectItem key={v} value={v}>
                            {v}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  )}
                />
              )}
              <Input
                type="number"
                {...register(`processes.${n}.port`, { setValueAs: (v) => (v === "" || v === null ? null : Number(v)) })}
                placeholder="No port"
                aria-label="Process port"
                className="w-28"
              />
            </div>
            <Controller
              control={control}
              name={`processes.${n}.restart`}
              render={({ field }) => (
                <Label className="w-fit gap-2 text-xs font-normal text-muted-foreground">
                  <Switch checked={field.value} onCheckedChange={field.onChange} aria-label="Start again when it ends" />
                  Start again when it ends (gives up after 5 times within a minute)
                </Label>
              )}
            />
            {problem && <p className="text-xs text-destructive">{problem}</p>}
          </div>
        );
      })}
    </div>
  );
}
