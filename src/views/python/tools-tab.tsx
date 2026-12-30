import { GlobalPackagesTab } from "@/components/global-packages-tab";
import { useUvStatus } from "./uv-tab";

const POPULAR = ["ruff", "black", "poetry", "httpie", "pre-commit", "cookiecutter", "mypy", "ipython"];

/** Python command-line tools, each in its own isolated environment (`uv tool`). */
export function ToolsTab() {
  const uv = useUvStatus();
  if (uv.data && !uv.data.version) {
    return (
      <p className="py-16 text-center text-sm text-muted-foreground">
        Tools are installed with uv. Install it from the uv tab first.
      </p>
    );
  }
  return (
    <div className="flex flex-col gap-3">
      <p className="text-sm text-muted-foreground">
        Each tool gets its own environment, so tools never conflict with each other or with your packages. Their
        commands work in any new terminal.
      </p>
      <GlobalPackagesTab manager="UvTool" label="uv tool" popular={POPULAR} example="ruff or black==24.10.0" />
    </div>
  );
}
