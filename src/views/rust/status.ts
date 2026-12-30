import { useQuery } from "@tanstack/react-query";
import { commands } from "@/lib/bindings";
import { keys } from "@/lib/queries";

/** Essenv's Rust: rustup, default toolchain, RUSTUP_HOME / CARGO_HOME, MSVC build tools. */
export const useRustStatus = () => useQuery({ queryKey: keys.rustStatus, queryFn: () => commands.rustStatus() });
