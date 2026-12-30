// A project's essenv.json: the row that says it changed, what "Save essenv.json" writes, and the review before a project is set up from it.
import { useEffect } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleCheck, Download, ExternalLink, LoaderCircle, TriangleAlert } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type Change, type Need, type ProjectFileState, type Site } from "@/lib/bindings";
import { errorText, keys, useAction } from "@/lib/queries";
import { RUNTIME_INFO } from "@/lib/runtimes";
import { useTasks } from "@/lib/tasks";

/** What is different, one row each. Texts wrap: a command must be readable to its end. */
export function Changes({ changes, before, after }: { changes: Change[]; before: string; after: string }) {
  const text = (t: string | null) => (t === null ? <span className="text-muted-foreground">nothing</span> : t);
  return (
    <Table>
      <TableHeader>
        <TableRow>
          <TableHead className="w-36">What</TableHead>
          <TableHead>{before}</TableHead>
          <TableHead>{after}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {changes.map((c) => (
          <TableRow key={c.what}>
            <TableCell className="truncate align-top font-medium" title={c.what}>
              {c.what}
            </TableCell>
            <TableCell className="align-top text-xs break-words whitespace-pre-wrap text-muted-foreground">{text(c.before)}</TableCell>
            <TableCell className="align-top text-xs break-words whitespace-pre-wrap">{text(c.after)}</TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

export function Notes({ notes }: { notes: string[] }) {
  return notes.map((n) => (
    <p key={n} className="flex gap-2 text-xs text-warning">
      <TriangleAlert className="size-4 shrink-0" /> <span>{n}</span>
    </p>
  ));
}

export const Loading = ({ text }: { text: string }) => (
  <p className="flex items-center gap-2 py-6 text-sm text-muted-foreground">
    <LoaderCircle className="size-4 animate-spin" /> {text}
  </p>
);

/** The projects whose file waits for a review, by id. Looked at again when the user comes back to Essenv (from a `git pull`). */
export function useProjectFiles() {
  const qc = useQueryClient();
  useEffect(() => {
    const again = () => void qc.invalidateQueries({ queryKey: keys.projectFiles });
    window.addEventListener("focus", again);
    return () => window.removeEventListener("focus", again);
  }, [qc]);
  const query = useQuery({ queryKey: keys.projectFiles, queryFn: () => commands.projectFiles(), staleTime: 0 });
  return Object.fromEntries((query.data ?? []).map((f) => [f.id, f]));
}

/** On a project's row, in place of its folder: its file says something else. */
export function ProjectFileNotice({ file, onReview }: { file: ProjectFileState; onReview: () => void }) {
  const text = file.error ? "essenv.json has an error" : file.seen ? "essenv.json changed" : "essenv.json found";
  return (
    <button type="button" className="block max-w-full truncate text-xs text-warning hover:underline" title={file.error ?? "The project stays as it is until you review the file"} onClick={onReview}>
      {text} · Review
    </button>
  );
}

/** "Save essenv.json" on a project's row: the whole file first, then Save writes exactly that. */
export function SaveProjectFileDialog({ project, onClose }: { project: Site | null; onClose: () => void }) {
  const id = project?.id ?? "";
  const preview = useQuery({
    queryKey: keys.projectFilePreview(id),
    queryFn: () => commands.projectFilePreview(id),
    enabled: !!project,
    // The project or the file may have changed since the last time.
    staleTime: 0,
    gcTime: 0,
  });
  const save = useAction(commands.projectFileSave, { success: () => "essenv.json saved" });
  const file = preview.data;
  return (
    <Dialog open={!!project} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>Save essenv.json</DialogTitle>
          <DialogDescription>
            What {project?.name} needs, for git: a teammate opens the folder in Essenv and gets the same setup. Put no passwords in its commands.
          </DialogDescription>
        </DialogHeader>
        {preview.error ? (
          <p className="text-sm text-status-error-text">{errorText(preview.error)}</p>
        ) : !file ? (
          <Loading text="Reading the project..." />
        ) : (
          <div className="-mx-1 grid max-h-[60vh] gap-3 overflow-y-auto px-1 [scrollbar-width:thin]">
            <p className="truncate text-xs text-muted-foreground" title={file.path}>
              {file.path}
            </p>
            <Notes notes={file.notes} />
            {file.same && <p className="text-sm text-status-running-text">The file there says exactly this.</p>}
            {file.changes.length > 0 && <Changes changes={file.changes} before="In the file now" after="After saving" />}
            <pre aria-label="essenv.json" className="overflow-x-auto rounded-lg border bg-background p-3 font-mono text-xs text-syntax-plain [scrollbar-width:thin]">
              {file.text}
            </pre>
          </div>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            {file?.same ? "Close" : "Cancel"}
          </Button>
          {!file?.same && (
            <Button disabled={!file || save.isPending} onClick={() => file && save.mutate([id, file.text], { onSuccess: onClose })}>
              {file?.exists ? "Update file" : "Save"}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

const megabytes = (bytes: number) => `${Math.max(1, Math.round(bytes / 1024 / 1024))} MB`;

function NeedRow({ need }: { need: Need }) {
  const name = `${RUNTIME_INFO[need.runtime].name} ${need.version ?? need.wanted ?? ""}`.trim();
  const [icon, text] = {
    Installed: [<CircleCheck className="size-4 text-status-running-text" />, "installed"],
    Download: [<Download className="size-4 text-accent-text" />, need.size ? `is downloaded (${megabytes(need.size)})` : "is downloaded"],
    Page: [<ExternalLink className="size-4 text-warning" />, "is not installed: that is done on its own page"],
    Missing: [<TriangleAlert className="size-4 text-destructive" />, "is not in the list of versions"],
  }[need.state];
  return (
    <li className="flex items-center gap-2 text-sm">
      {icon} {name} <span className="text-muted-foreground">{text}</span>
    </li>
  );
}

const Heading = ({ children }: { children: string }) => <h3 className="text-sm font-medium">{children}</h3>;

/** The review of a folder's essenv.json. Every command is shown to its end; only Confirm does something. */
export function ReviewProjectDialog({ folder, onClose }: { folder: string | null; onClose: () => void }) {
  const tasks = useTasks();
  const query = useQuery({
    queryKey: keys.projectReview(folder ?? ""),
    queryFn: () => commands.projectFileReview(folder!),
    enabled: !!folder,
    // The file may have changed since the last time.
    staleTime: 0,
    gcTime: 0,
  });
  const review = query.data;
  const known = !!review?.project;
  const nothing = known && !review.problem && review.changes.length === 0;
  const downloads = review?.needs.some((n) => n.state === "Download");

  const keep = useAction(commands.projectFileKeep, { success: () => "Kept as it is" });

  const confirm = async () => {
    if (!review) return;
    onClose();
    try {
      await tasks.run(`${known ? "Update" : "Set up"} ${review.name}`, () => commands.projectFileApply(review.folder, review.text));
      toast.success(`${review.name} is ${known ? "updated" : "set up"}`, {
        description: known ? "What runs already keeps running as it is: restart it to use the changes." : review.group ? `Start the group ${review.group} when you want it.` : "Start it when you want it.",
      });
    } catch (e) {
      if (errorText(e) === "Cancelled") toast.info("Cancelled: no project was added or changed");
      else toast.error(errorText(e));
    }
  };

  return (
    <Dialog open={!!folder} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle>{review ? `${known ? "Update" : "Set up"} ${review.name}` : "essenv.json"}</DialogTitle>
          <DialogDescription>
            These commands run on your PC when you start the project. Continue only if you trust where it comes from. Nothing starts by itself.
          </DialogDescription>
        </DialogHeader>
        {query.error ? (
          <p className="text-sm break-words text-status-error-text">{errorText(query.error)}</p>
        ) : !review ? (
          <Loading text="Reading essenv.json and the versions it needs..." />
        ) : (
          <div className="-mx-1 grid max-h-[60vh] gap-4 overflow-y-auto px-1 [scrollbar-width:thin]">
            <p className="truncate text-xs text-muted-foreground" title={review.folder}>
              {review.folder}
            </p>
            {review.problem && <p className="text-sm break-words text-status-error-text">{review.problem}</p>}
            <Notes notes={review.notes} />
            {nothing && <p className="text-sm text-status-running-text">{review.project} is set up like this already.</p>}
            {review.changes.length > 0 && (
              <section className="grid gap-1">
                <Heading>What changes</Heading>
                <Changes changes={review.changes} before="Now" after="With the file" />
              </section>
            )}
            <section className="grid gap-1">
              <Heading>What runs</Heading>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead className="w-28">Process</TableHead>
                    <TableHead>Command</TableHead>
                    <TableHead className="w-36">With</TableHead>
                    <TableHead className="w-20">Port</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {review.commands.map((c) => (
                    <TableRow key={c.name}>
                      <TableCell className="truncate align-top font-medium" title={c.name}>
                        {c.name}
                      </TableCell>
                      <TableCell className="align-top font-mono text-xs break-all whitespace-pre-wrap">
                        {c.command}
                        {c.restart && <span className="block font-sans text-muted-foreground">starts again when it ends</span>}
                      </TableCell>
                      <TableCell className="truncate align-top text-muted-foreground">{c.language}</TableCell>
                      <TableCell className="align-top font-mono text-xs">{c.port ?? ""}</TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </section>
            <section className="grid gap-1">
              <Heading>What it needs</Heading>
              <ul className="grid gap-1">
                {review.needs.map((n) => (
                  <NeedRow key={`${n.runtime} ${n.wanted}`} need={n} />
                ))}
              </ul>
            </section>
            {review.site && (
              <section className="grid gap-1">
                <Heading>Site</Heading>
                <p className="text-sm break-words">{review.site}</p>
              </section>
            )}
            {review.group && (
              <section className="grid gap-1">
                <Heading>Group</Heading>
                <p className="text-sm">{review.group} holds all of it, to start and stop with one click.</p>
              </section>
            )}
            {review.unknown.length > 0 && <p className="text-xs break-words text-muted-foreground">Not known to this Essenv, so not used: {review.unknown.join(", ")}</p>}
          </div>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            {nothing ? "Close" : "Cancel"}
          </Button>
          {known && !nothing && (
            <Button variant="outline" disabled={keep.isPending} onClick={() => keep.mutate([review.project_id!, review.text], { onSuccess: onClose })}>
              Keep as it is
            </Button>
          )}
          {!nothing && (
            <Button disabled={!review || !!review.problem} onClick={confirm}>
              {downloads ? "Download and set up" : known ? "Update project" : "Set up"}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
