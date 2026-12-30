import { ConfigEditor } from "@/components/config-editor";
import { commands } from "@/lib/bindings";
import { keys } from "@/lib/queries";

const PLACEHOLDER = `# Settings for every Gradle build on this machine, for example:
org.gradle.jvmargs=-Xmx2g -XX:MaxMetaspaceSize=512m
org.gradle.parallel=true
org.gradle.caching=true
# org.gradle.daemon=false
# systemProp.https.proxyHost=proxy.example.com
# systemProp.https.proxyPort=8080`;

/** The user-level gradle.properties (Gradle user home): JVM memory, parallel builds, proxy. */
export function PropertiesTab() {
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <p className="shrink-0 text-sm text-muted-foreground">
        Applies to every Gradle build on this machine. A project's own gradle.properties wins over these values.
      </p>
      <ConfigEditor
        queryKey={keys.gradleProperties}
        load={() => commands.gradleReadProperties()}
        save={(text) => commands.gradleWriteProperties(text)}
        placeholder={PLACEHOLDER}
        savedMessage="gradle.properties saved"
      />
    </div>
  );
}
