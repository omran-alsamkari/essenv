import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ExternalLink, Smartphone, TriangleAlert } from "lucide-react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { BuildToolsBanner } from "@/components/build-tools-banner";
import { GlobalPackagesTab } from "@/components/global-packages-tab";
import { JdkBanner } from "@/components/jdk-banner";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { commands, type Overview, type Site } from "@/lib/bindings";
import { keys } from "@/lib/queries";
import { RuntimePage } from "@/views/runtime/runtime-page";
import { DoctorTab } from "./doctor-tab";
import { RequirementsButton, RequirementsDialog } from "./requirements-dialog";

const POPULAR = ["flutterfire_cli", "very_good_cli", "melos", "dart_frog_cli", "mason_cli"];

/**
 * Flutter versions and Flutter projects. What a build needs from outside Flutter (JDK, Android SDK,
 * C++ build tools, Git) comes from the other pages; banners point there when something is missing.
 */
export function FlutterView({
  overview,
  onOpenJava,
  onOpenAndroid,
}: {
  overview: Overview;
  onOpenJava: () => void;
  onOpenAndroid: () => void;
}) {
  const status = useQuery({ queryKey: keys.flutterStatus, queryFn: () => commands.flutterStatus() });
  const s = status.data;
  const [reqsFor, setReqsFor] = useState<Site | null>(null);
  const banners = (
    <div className="flex flex-col gap-2 empty:hidden">
      {s && !s.git && (
        <Warning
          title="Flutter needs Git"
          text="The flutter tool runs git. Install Git for Windows, then open Essenv again."
          action={
            <Button size="sm" variant="outline" className="shrink-0" onClick={() => openUrl("https://git-scm.com/download/win")}>
              <ExternalLink /> Get Git
            </Button>
          }
        />
      )}
      <JdkBanner name="Flutter" overview={overview} onOpenJava={onOpenJava} />
      {s && !s.android_sdk && (
        <Warning
          title="Android apps need the Android SDK"
          text="Set up the Android SDK in Essenv to build and run Flutter apps on Android. Web and Windows apps work without it."
          action={
            <Button size="sm" variant="outline" className="shrink-0" onClick={onOpenAndroid}>
              <Smartphone /> Open Android SDK
            </Button>
          }
        />
      )}
      {s && !s.build_tools && (
        <BuildToolsBanner
          title="Windows apps need the Microsoft C++ build tools"
          text='Install "Desktop development with C++" from Visual Studio Build Tools to build Flutter apps for Windows.'
        />
      )}
    </div>
  );
  return (
    <>
      <RuntimePage
        runtime="Flutter"
        overview={overview}
        banner={banners}
        projectActions={(site) => <RequirementsButton onClick={() => setReqsFor(site)} />}
        extraTabs={[
          {
            value: "globals",
            label: "Global packages",
            content: (
              <div className="flex flex-col gap-3">
                <p className="text-sm text-muted-foreground">
                  Dart command-line tools from pub.dev (dart pub global activate). Each Flutter version has its own; the
                  default version's are on your PATH.
                </p>
                <GlobalPackagesTab
                  manager="Pub"
                  label="dart pub"
                  versions={overview.installed.Flutter ?? []}
                  defaultVersion={overview.config.default_flutter}
                  popular={POPULAR}
                  example="melos or melos@6.3.2"
                  emptyVersionsHint="No Flutter version installed yet. Install one from the Versions tab."
                />
              </div>
            ),
          },
          {
            value: "doctor",
            label: "Doctor",
            content: <DoctorTab onOpenJava={onOpenJava} onOpenAndroid={onOpenAndroid} />,
          },
        ]}
      />
      <RequirementsDialog
        site={reqsFor}
        onClose={() => setReqsFor(null)}
        onOpenJava={onOpenJava}
        onOpenAndroid={onOpenAndroid}
      />
    </>
  );
}

function Warning({ title, text, action }: { title: string; text: string; action: React.ReactNode }) {
  return (
    <Alert className="border-warning/40 text-warning">
      <TriangleAlert />
      <AlertTitle>{title}</AlertTitle>
      <AlertDescription className="flex items-center justify-between gap-4">
        <span>{text}</span>
        {action}
      </AlertDescription>
    </Alert>
  );
}
