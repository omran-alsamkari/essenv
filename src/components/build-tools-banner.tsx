import { ExternalLink, TriangleAlert } from "lucide-react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";

const BUILD_TOOLS_URL = "https://visualstudio.microsoft.com/visual-cpp-build-tools/";

/** The Microsoft C++ build tools (linker), needed by Rust and by Flutter's Windows apps. */
export function BuildToolsBanner({ title, text }: { title: string; text: string }) {
  return (
    <Alert className="border-warning/40 text-warning">
      <TriangleAlert />
      <AlertTitle>{title}</AlertTitle>
      <AlertDescription className="flex items-center justify-between gap-4">
        <span>{text}</span>
        <Button size="sm" variant="outline" className="shrink-0" onClick={() => openUrl(BUILD_TOOLS_URL)}>
          <ExternalLink /> Get build tools
        </Button>
      </AlertDescription>
    </Alert>
  );
}
