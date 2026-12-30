import { JdkBanner } from "@/components/jdk-banner";
import type { Overview } from "@/lib/bindings";
import { RuntimePage } from "@/views/runtime/runtime-page";
import { CacheTab } from "./cache-tab";
import { PropertiesTab } from "./properties-tab";

/** Gradle versions and Gradle projects (run with the project's wrapper when it has one). */
export function GradleView({ overview, onOpenJava }: { overview: Overview; onOpenJava: () => void }) {
  return (
    <RuntimePage
      runtime="Gradle"
      overview={overview}
      banner={<JdkBanner name="Gradle" overview={overview} onOpenJava={onOpenJava} />}
      extraTabs={[
        { value: "cache", label: "Wrapper cache", content: <CacheTab /> },
        { value: "properties", label: "gradle.properties", fill: true, content: <PropertiesTab /> },
      ]}
    />
  );
}
