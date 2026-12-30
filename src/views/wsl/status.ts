import { useQuery } from "@tanstack/react-query";
import { toast } from "sonner";
import { commands } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";

/** Whether WSL is installed and its versions (`wsl --version`). */
export const useWslStatus = () => useQuery({ queryKey: keys.wslStatus, queryFn: () => commands.wslStatus(), staleTime: 60_000 });

/** Shut down WSL (every distribution and the VM), with a toast. Shared by the tabs. */
export async function shutdown() {
  try {
    await commands.wslShutdown();
    toast.success("WSL shut down");
  } catch (e) {
    toast.error(errorText(e));
  }
}
