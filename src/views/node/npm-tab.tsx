import { BundledToolTab } from "@/components/bundled-tool-tab";
import { commands } from "@/lib/bindings";
import { keys } from "@/lib/queries";

/** The npm inside each installed Node.js version, and switching it. */
export function NpmTab() {
  return (
    <BundledToolTab
      runtimeLabel="Node.js"
      toolLabel="npm"
      queryKey={keys.npm}
      load={() => commands.npmOverview()}
      install={(node, npm) => commands.installNpm(node, npm)}
    />
  );
}
