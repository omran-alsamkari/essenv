import type { Overview } from "@/lib/bindings";
import { RuntimePage } from "@/views/runtime/runtime-page";
import { GlobalPackagesTab } from "@/components/global-packages-tab";
import { ComposerTab } from "./composer-tab";
import { ExtensionsTab } from "./extensions-tab";
import { PhpIniTab } from "./php-ini-tab";
import { PhpVersionOptions } from "./php-options";
import { VcRuntimeBanner } from "./vc-runtime-banner";

/** Popular global Composer tools. WP-CLI is the WordPress installer (`wp core download`). */
const POPULAR = [
  "laravel/installer",
  "wp-cli/wp-cli-bundle",
  "phpstan/phpstan",
  "friendsofphp/php-cs-fixer",
  "psy/psysh",
  "squizlabs/php_codesniffer",
];

export function PhpView({ overview }: { overview: Overview }) {
  return (
    <RuntimePage
      runtime="Php"
      overview={overview}
      versionOptions={(version) => <PhpVersionOptions version={version} installed={overview.installed.Php ?? []} />}
      banner={<VcRuntimeBanner installed={overview.installed.Php ?? []} />}
      extraTabs={[
        {
          value: "extensions",
          label: "Extensions",
          content: <ExtensionsTab versions={overview.installed.Php ?? []} defaultVersion={overview.config.default_php} />,
        },
        {
          value: "ini",
          label: "php.ini",
          fill: true,
          content: <PhpIniTab versions={overview.installed.Php ?? []} defaultVersion={overview.config.default_php} />,
        },
        {
          value: "composer",
          label: "Composer",
          fill: true,
          content: <ComposerTab versions={overview.installed.Php ?? []} defaultVersion={overview.config.default_php} />,
        },
        {
          value: "globals",
          label: "Global packages",
          content: (
            <GlobalPackagesTab
              manager="Composer"
              label="composer"
              versions={overview.installed.Php ?? []}
              defaultVersion={overview.config.default_php}
              popular={POPULAR}
              example="laravel/installer or phpstan/phpstan:^2"
              emptyVersionsHint="No PHP version installed yet. Install one from the Versions tab."
            />
          ),
        },
      ]}
    />
  );
}
