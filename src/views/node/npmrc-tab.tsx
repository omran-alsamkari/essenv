import { ConfigEditor } from "@/components/config-editor";
import { commands } from "@/lib/bindings";
import { keys } from "@/lib/queries";

/** Editor for the user's ~/.npmrc (registry, proxy, auth tokens...). */
export function NpmrcTab() {
  return (
    <ConfigEditor
      queryKey={keys.npmrc}
      load={() => commands.readNpmrc()}
      save={(text) => commands.writeNpmrc(text)}
      placeholder="registry=https://registry.npmjs.org/"
      savedMessage=".npmrc saved"
    />
  );
}
