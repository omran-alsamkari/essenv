import type { Overview } from "@/lib/bindings";
import { RuntimePage } from "@/views/runtime/runtime-page";

export function JavaView({ overview }: { overview: Overview }) {
  return <RuntimePage runtime="Java" overview={overview} />;
}
