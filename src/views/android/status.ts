import { useQuery } from "@tanstack/react-query";
import { commands } from "@/lib/bindings";
import { keys } from "@/lib/queries";

/** Essenv's Android SDK: folder, command-line tools, ANDROID_HOME. */
export const useAndroidStatus = () => useQuery({ queryKey: keys.androidStatus, queryFn: () => commands.androidStatus() });
