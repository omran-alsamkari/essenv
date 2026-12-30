import { GlobalPackagesTab } from "@/components/global-packages-tab";
import type { Overview } from "@/lib/bindings";
import { RuntimePage } from "@/views/runtime/runtime-page";
import { NpmTab } from "./npm-tab";
import { NpmrcTab } from "./npmrc-tab";

const POPULAR = [
  "pnpm",
  "yarn",
  "typescript",
  "@nestjs/cli",
  "@angular/cli",
  "@vue/cli",
  "nodemon",
  "pm2",
  "eslint",
  "vercel",
];

export function NodeView({ overview }: { overview: Overview }) {
  return (
    <RuntimePage
      runtime="Node"
      overview={overview}
      extraTabs={[
        { value: "npm", label: "npm", content: <NpmTab /> },
        {
          value: "globals",
          label: "Global packages",
          content: (
            <GlobalPackagesTab
              manager="Npm"
              label="npm"
              versions={overview.installed.Node ?? []}
              defaultVersion={overview.config.default_node}
              popular={POPULAR}
              example="typescript or pnpm@9"
              emptyVersionsHint="No Node.js version installed yet. Install one from the Versions tab."
            />
          ),
        },
        { value: "npmrc", label: ".npmrc", content: <NpmrcTab />, fill: true },
      ]}
    />
  );
}
