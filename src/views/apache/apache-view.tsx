import { commands, type Overview } from "@/lib/bindings";
import { useServers } from "@/lib/servers";
import { VcRuntimeBanner } from "@/views/php/vc-runtime-banner";
import { ServerPage } from "@/views/server/server-page";
import { ModulesTab } from "./modules-tab";

/** Apache httpd: Apache Lounge's Windows builds, with Essenv's own conf / logs folder and a Modules tab. */
export function ApacheView({ overview }: { overview: Overview }) {
  const running = useServers().data?.apache?.state === "Running";
  return (
    <ServerPage
      runtime="Apache"
      overview={overview}
      configName="httpd.conf"
      sitesFile="essenv-sites.conf"
      banner={<VcRuntimeBanner installed={overview.installed.Apache ?? []} name="Apache" check={commands.apacheVcRuntime} />}
      extraTabs={[{ value: "modules", label: "Modules", content: <ModulesTab running={running} /> }]}
    />
  );
}
