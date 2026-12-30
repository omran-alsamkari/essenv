import { JdkBanner } from "@/components/jdk-banner";
import type { Overview } from "@/lib/bindings";
import { RuntimePage } from "@/views/runtime/runtime-page";

/** Kotlin compiler versions and Kotlin projects. Kotlin runs on the default JDK. */
export function KotlinView({ overview, onOpenJava }: { overview: Overview; onOpenJava: () => void }) {
  return (
    <RuntimePage
      runtime="Kotlin"
      overview={overview}
      banner={<JdkBanner name="Kotlin" overview={overview} onOpenJava={onOpenJava} />}
    />
  );
}
