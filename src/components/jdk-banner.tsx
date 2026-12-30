import { Coffee, TriangleAlert } from "lucide-react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import type { Overview } from "@/lib/bindings";

/** Warning for runtimes that run on Java (Kotlin, Gradle) when no default JDK is installed. */
export function JdkBanner({ name, overview, onOpenJava }: { name: string; overview: Overview; onOpenJava: () => void }) {
  const jdk = overview.config.default_java;
  if (jdk && (overview.installed.Java ?? []).includes(jdk)) return null;
  return (
    <Alert className="border-warning/40 text-warning">
      <TriangleAlert />
      <AlertTitle>{name} needs a JDK</AlertTitle>
      <AlertDescription className="flex items-center justify-between gap-4">
        <span>Install Java and set it as default. {name} and its projects run on the default JDK.</span>
        <Button size="sm" variant="outline" onClick={onOpenJava} className="shrink-0">
          <Coffee /> Open Java
        </Button>
      </AlertDescription>
    </Alert>
  );
}
