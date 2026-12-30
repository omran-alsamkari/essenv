import { commands, type Overview, type Runtime, type Site } from "@/lib/bindings";
import { RUNTIME_INFO } from "@/lib/runtimes";

/** A blank project for a runtime, on the first free port from the runtime's usual port. */
export async function newProject(runtime: Runtime, overview: Overview): Promise<Site> {
  const site = await commands.newSite();
  const used = new Set(overview.config.sites.map((s) => s.port));
  let port = RUNTIME_INFO[runtime].defaultPort;
  while (used.has(port)) port++;
  return { ...site, runtime, port };
}
