import { ConfigEditor } from "@/components/config-editor";
import { commands, type Overview } from "@/lib/bindings";
import { keys } from "@/lib/queries";
import { useServers } from "@/lib/servers";
import { ServerPage } from "@/views/server/server-page";
import { ExtensionsTab } from "./extensions-tab";

/** FrankenPHP: the official native Windows build (Caddy with its own PHP), Caddyfile, worker mode. */
export function FrankenPhpView({ overview }: { overview: Overview }) {
  const running = useServers().data?.frankenphp?.state === "Running";
  const installed = (overview.installed.FrankenPHP?.length ?? 0) > 0;
  return (
    <ServerPage
      runtime="FrankenPHP"
      overview={overview}
      configName="Caddyfile"
      sitesFile="essenv-sites.caddy"
      extraTabs={[
        { value: "extensions", label: "PHP extensions", content: <ExtensionsTab running={running} /> },
        {
          value: "php-ini",
          label: "php.ini",
          fill: true,
          content: installed ? (
            <ConfigEditor
              queryKey={keys.frankenPhpIni}
              load={() => commands.frankenphpReadIni()}
              save={(text) => commands.frankenphpWriteIni(text)}
              savedMessage={running ? "php.ini saved. Restart FrankenPHP to use it." : "php.ini saved"}
            />
          ) : (
            <p className="py-16 text-center text-sm text-muted-foreground">Install FrankenPHP first.</p>
          ),
        },
      ]}
    />
  );
}
