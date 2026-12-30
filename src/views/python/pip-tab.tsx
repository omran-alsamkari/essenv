import { BundledToolTab } from "@/components/bundled-tool-tab";
import { commands } from "@/lib/bindings";
import { keys } from "@/lib/queries";

/** The pip inside each installed Python version, and switching it. */
export function PipTab() {
  return (
    <BundledToolTab
      runtimeLabel="Python"
      toolLabel="pip"
      queryKey={keys.pip}
      load={() => commands.pipOverview()}
      install={(python, pip) => commands.installPip(python, pip)}
    />
  );
}
