// In the tray: the page takes nearly all of Essenv's memory, so Rust (window.rs) asks after a while whether it can go.
// Rust keeps the state, so a new page shows the same. What only this page knows keeps it: `useKeepsPage`.
import { useEffect, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { commands, events } from "./bindings";
import { findModule } from "./modules";

const kept = new Set<symbol>();

/** While `when`: something is here that a new page would not have (unsaved input, a task's output). */
export function useKeepsPage(when: boolean) {
  useEffect(() => {
    if (!when) return;
    const me = Symbol();
    kept.add(me);
    return () => void kept.delete(me);
  }, [when]);
}

/** What the page that was given up showed (`#node,collapsed`, from Rust), or the start of Essenv. */
export function firstView() {
  const [page, ...rest] = location.hash.slice(1).split(",");
  return { page: page === "settings" || findModule(page) ? page : "groups", collapsed: rest.includes("collapsed") };
}

/** Answer Rust when nothing keeps the page. No answer: it asks again later. */
export function useInTray(page: string, collapsed: boolean) {
  const qc = useQueryClient();
  const view = useRef("");
  view.current = page + (collapsed ? ",collapsed" : "");
  useEffect(() => {
    const sub = events.inTray.listen(() => {
      const keeps =
        kept.size > 0 ||
        // Something was clicked and is not over: its error would be shown here.
        qc.isMutating() > 0 ||
        // Unsaved text of a settings file (config-editor.tsx), also of a page that was left.
        qc.getQueriesData({ queryKey: ["draft"] }).some(([, draft]) => draft != null) ||
        // An open form or question, an error nobody has seen.
        document.querySelector("[role=dialog], [role=alertdialog], [data-sonner-toast][data-type=error]") !== null;
      if (!keeps) void commands.giveUpPage(view.current);
    });
    return () => void sub.then((unlisten) => unlisten());
  }, [qc]);
}
