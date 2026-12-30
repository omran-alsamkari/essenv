import { useEffect, useState } from "react";

/** Below this window width the sidebar collapses on its own, to leave room for the page. */
export const NARROW_QUERY = "(max-width: 1100px)";

/** True while the window is narrower than `query`. */
export function useMediaQuery(query: string) {
  const [matches, setMatches] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const mq = window.matchMedia(query);
    const onChange = () => setMatches(mq.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [query]);
  return matches;
}
