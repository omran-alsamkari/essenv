// Background tasks started by Rust commands (installs, updates). Rust streams their output as
// events; this keeps it per task and shows the running task in a dialog with live output.
import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { CircleCheck, CircleX, LoaderCircle } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { LogViewer } from "@/components/log-viewer";
import { commands, events, type TaskFinished } from "./bindings";
import { useKeepsPage } from "./in-tray";

const MAX_LINES = 5000;

type Status = "running" | "ok" | "error";
type TaskState = { id: string; title: string; scope?: string; cancel: boolean; lines: string[]; status: Status; error: string | null };
type Waiter = { resolve: () => void; reject: (e: Error) => void };

type TasksApi = {
  /**
   * Start a task (`start` calls the Rust command and returns the task id), show its output,
   * and resolve when it succeeds (reject with its error when it fails or is cancelled).
   * `scope`: what it works on, for `useTaskRunning`. `cancel: false`: no Cancel button, for a delete that
   * cannot stop half way.
   */
  run: (title: string, start: () => Promise<string>, options?: { scope?: string; cancel?: boolean }) => Promise<void>;
};

const TasksContext = createContext<TasksApi | null>(null);
/** The scopes of the running tasks. Its own context, so output lines do not draw the pages again. */
const RunningContext = createContext<string[]>([]);

export function useTasks() {
  const api = useContext(TasksContext);
  if (!api) throw new Error("useTasks must be used inside <TaskProvider>");
  return api;
}

/** Whether a task of this scope runs, also one that was started before the user left the page. */
export const useTaskRunning = (scope: string) => useContext(RunningContext).includes(scope);

export function TaskProvider({ children }: { children: ReactNode }) {
  const [tasks, setTasks] = useState<Record<string, TaskState>>({});
  const [shown, setShown] = useState<string | null>(null);
  const waiters = useRef(new Map<string, Waiter>());
  // Events can arrive before `run` knows the task id; keep them until it does.
  const early = useRef(new Map<string, { lines: string[]; done?: TaskFinished }>());

  const finish = (done: TaskFinished) => {
    const w = waiters.current.get(done.task);
    waiters.current.delete(done.task);
    if (done.ok) w?.resolve();
    else w?.reject(new Error(done.error ?? "Task failed"));
  };

  useEffect(() => {
    const subs = [
      events.taskOutput.listen(({ payload }) => {
        setTasks((prev) => {
          const t = prev[payload.task];
          if (!t) {
            const e = early.current.get(payload.task) ?? { lines: [] };
            e.lines.push(payload.line);
            early.current.set(payload.task, e);
            return prev;
          }
          const lines = [...t.lines, payload.line];
          return { ...prev, [t.id]: { ...t, lines: lines.length > MAX_LINES ? lines.slice(-MAX_LINES) : lines } };
        });
      }),
      events.taskFinished.listen(({ payload }) => {
        if (!waiters.current.has(payload.task)) {
          const e = early.current.get(payload.task) ?? { lines: [] };
          early.current.set(payload.task, { ...e, done: payload });
          return;
        }
        setTasks((prev) => {
          const t = prev[payload.task];
          if (!t) return prev;
          return { ...prev, [t.id]: { ...t, status: payload.ok ? "ok" : "error", error: payload.error } };
        });
        finish(payload);
      }),
    ];
    return () => subs.forEach((p) => p.then((unlisten) => unlisten()));
  }, []);

  const run: TasksApi["run"] = async (title, start, options) => {
    const id = await start();
    const buffered = early.current.get(id);
    early.current.delete(id);
    const done = buffered?.done;
    setTasks((prev) => ({
      ...prev,
      [id]: {
        id,
        title,
        scope: options?.scope,
        cancel: options?.cancel ?? true,
        lines: buffered?.lines ?? [],
        status: done ? (done.ok ? "ok" : "error") : "running",
        error: done?.error ?? null,
      },
    }));
    setShown(id);
    return new Promise<void>((resolve, reject) => {
      waiters.current.set(id, { resolve, reject });
      if (done) finish(done);
    });
  };

  const task = shown ? tasks[shown] : undefined;
  const close = () => {
    // Forget finished tasks; a running one keeps going in the background.
    if (task && task.status !== "running") {
      setTasks(({ [task.id]: _, ...rest }) => rest);
    }
    setShown(null);
  };

  // Hidden tasks: one that ended well is forgotten; the others get a button to open them again.
  useEffect(() => {
    setTasks((prev) => {
      const left = Object.values(prev).filter((t) => t.status !== "ok" || t.id === shown);
      return left.length === Object.keys(prev).length ? prev : Object.fromEntries(left.map((t) => [t.id, t]));
    });
  }, [tasks, shown]);
  // Their output is only here, also of one that failed and was not looked at.
  useKeepsPage(Object.keys(tasks).length > 0);
  const hidden = Object.values(tasks).filter((t) => t.id !== shown && t.status !== "ok");

  // `run` only uses refs and setters: one object for good.
  const [api] = useState<TasksApi>({ run });
  const scopes = Object.values(tasks)
    .filter((t) => t.status === "running" && t.scope)
    .map((t) => t.scope)
    .join(" ");
  const running = useMemo(() => scopes.split(" "), [scopes]);

  return (
    <TasksContext.Provider value={api}>
      <RunningContext.Provider value={running}>{children}</RunningContext.Provider>
      {hidden.length > 0 && (
        <div className="fixed bottom-4 left-1/2 z-40 flex -translate-x-1/2 flex-col gap-2">
          {hidden.map((t) => (
            <Button key={t.id} variant="outline" className="max-w-lg bg-popover shadow-md dark:bg-popover" onClick={() => setShown(t.id)}>
              <StatusIcon status={t.status} />
              <span className="truncate">{t.title}</span>
              <span className="text-muted-foreground">{t.status === "running" ? "Show" : "Failed: show"}</span>
            </Button>
          ))}
        </div>
      )}
      <Dialog open={!!task} onOpenChange={(o) => !o && close()}>
        <DialogContent className="sm:max-w-3xl">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              {task && <StatusIcon status={task.status} />}
              {task?.title}
            </DialogTitle>
            <DialogDescription className={task?.status === "error" ? "text-destructive" : undefined}>
              {task?.status === "running"
                ? "Running… You can hide this window; the task keeps going, and a button at the bottom opens it again."
                : task?.status === "ok"
                  ? "Done."
                  : task?.error}
            </DialogDescription>
          </DialogHeader>
          <LogViewer lines={task?.lines ?? []} />
          <DialogFooter>
            {task?.status === "running" && task.cancel && (
              <Button variant="outline" onClick={() => commands.cancelTask(task.id)}>
                Cancel task
              </Button>
            )}
            <Button onClick={close}>{task?.status === "running" ? "Hide" : "Close"}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </TasksContext.Provider>
  );
}

function StatusIcon({ status }: { status: Status }) {
  if (status === "running") return <LoaderCircle className="size-4 animate-spin text-muted-foreground" />;
  return status === "ok" ? <CircleCheck className="size-4 text-success" /> : <CircleX className="size-4 text-destructive" />;
}
