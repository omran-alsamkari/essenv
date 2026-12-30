import type { Overview } from "@/lib/bindings";
import { ServerPage } from "@/views/server/server-page";

/** Nginx: the official Windows build from nginx.org, with Essenv's own conf / logs folder. */
export function NginxView({ overview }: { overview: Overview }) {
  return <ServerPage runtime="Nginx" overview={overview} configName="nginx.conf" sitesFile="essenv-sites.conf" />;
}
