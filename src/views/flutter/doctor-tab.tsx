import { useQuery } from "@tanstack/react-query";
import { CircleCheck, CircleX, Coffee, ExternalLink, LoaderCircle, Smartphone, Stethoscope, TriangleAlert } from "lucide-react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { commands, type DoctorLevel, type DoctorSection } from "@/lib/bindings";
import { errorText } from "@/lib/queries";
import { cn } from "@/lib/utils";

const ICON: Record<DoctorLevel, { icon: typeof CircleCheck; className: string }> = {
  Ok: { icon: CircleCheck, className: "text-success" },
  Warning: { icon: TriangleAlert, className: "text-warning" },
  Error: { icon: CircleX, className: "text-destructive" },
};

/** `flutter doctor -v` of the default version: each check with its details and a way to fix it. */
export function DoctorTab({ onOpenJava, onOpenAndroid }: { onOpenJava: () => void; onOpenAndroid: () => void }) {
  // Runs only when asked: it takes a few seconds and starts the flutter tool.
  const doctor = useQuery({ queryKey: ["flutter-doctor"], queryFn: () => commands.flutterDoctor(), enabled: false, retry: false });

  /** The page that fixes a section that is not ok. */
  const fix = (s: DoctorSection) => {
    if (s.level === "Ok") return null;
    if (s.title.startsWith("Android toolchain")) {
      const java = s.lines.some((l) => l.level === "Error" && /java|jdk/i.test(l.text));
      return (
        <div className="flex gap-2">
          {java && (
            <Button size="sm" variant="outline" onClick={onOpenJava}>
              <Coffee /> Open Java
            </Button>
          )}
          <Button size="sm" variant="outline" onClick={onOpenAndroid}>
            <Smartphone /> Open Android SDK
          </Button>
        </div>
      );
    }
    if (s.title.startsWith("Visual Studio")) {
      return (
        <Button size="sm" variant="outline" onClick={() => openUrl("https://visualstudio.microsoft.com/visual-cpp-build-tools/")}>
          <ExternalLink /> Get build tools
        </Button>
      );
    }
    return null;
  };

  return (
    <div className="flex flex-col gap-5">
      <div className="flex items-center justify-between gap-4">
        <p className="text-sm text-muted-foreground">
          Checks what the default Flutter version needs to build for each platform. Essenv points Flutter at your default
          JDK and its own Android SDK.
        </p>
        <Button size="sm" className="shrink-0" disabled={doctor.isFetching} onClick={() => doctor.refetch()}>
          {doctor.isFetching ? <LoaderCircle className="animate-spin" /> : <Stethoscope />} Run flutter doctor
        </Button>
      </div>

      {doctor.isError && <p className="text-sm text-destructive">{errorText(doctor.error)}</p>}
      {doctor.isFetching && !doctor.data && (
        <p className="flex items-center gap-2 text-sm text-muted-foreground">
          <LoaderCircle className="size-4 animate-spin" /> Running flutter doctor…
        </p>
      )}

      {doctor.data?.map((s) => {
        const { icon: Icon, className } = ICON[s.level];
        return (
          <Card key={s.title} className="gap-2 px-4 py-3">
            <div className="flex items-center justify-between gap-4">
              <div className="flex min-w-0 items-center gap-2">
                <Icon className={cn("size-4 shrink-0", className)} />
                <span className="truncate text-sm font-medium">{s.title}</span>
              </div>
              {fix(s)}
            </div>
            <ul className="flex flex-col gap-1 pl-6">
              {s.lines.map((l, i) => (
                <li
                  key={i}
                  className={cn(
                    "text-xs break-words whitespace-pre-line",
                    l.level === "Ok" ? "text-muted-foreground" : ICON[l.level].className,
                  )}
                >
                  {l.text}
                </li>
              ))}
            </ul>
          </Card>
        );
      })}
    </div>
  );
}
