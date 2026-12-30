import { GlobalPackagesTab } from "@/components/global-packages-tab";
import type { Overview } from "@/lib/bindings";
import { RuntimePage } from "@/views/runtime/runtime-page";
import { ConfigTab } from "./config-tab";
import { PipTab } from "./pip-tab";
import { ToolsTab } from "./tools-tab";
import { UvTab } from "./uv-tab";
import { VenvsTab } from "./venvs-tab";

const POPULAR = ["requests", "httpx", "numpy", "pandas", "ipython", "rich", "pytest", "python-dotenv"];

export function PythonView({ overview }: { overview: Overview }) {
  return (
    <RuntimePage
      runtime="Python"
      overview={overview}
      extraTabs={[
        { value: "pip", label: "pip", content: <PipTab /> },
        { value: "uv", label: "uv", content: <UvTab /> },
        {
          value: "globals",
          label: "Global packages",
          content: (
            <GlobalPackagesTab
              manager="Pip"
              label="pip"
              versions={overview.installed.Python ?? []}
              defaultVersion={overview.config.default_python ?? null}
              popular={POPULAR}
              example="requests or numpy==2.1.0 (exact name: PyPI has no search)"
              emptyVersionsHint="No Python version installed yet. Install one from the Versions tab."
            />
          ),
        },
        { value: "tools", label: "Tools", content: <ToolsTab /> },
        { value: "venvs", label: "Virtual envs", content: <VenvsTab overview={overview} /> },
        { value: "config", label: "Config", fill: true, content: <ConfigTab /> },
      ]}
    />
  );
}
