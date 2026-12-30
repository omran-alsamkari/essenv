import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Download, LoaderCircle, RefreshCw, Search, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { commands, type PartAction, type PartKind, type RustPart } from "@/lib/bindings";
import { errorText, keys } from "@/lib/queries";
import { useTasks } from "@/lib/tasks";

const KINDS: { id: PartKind; label: string; help: string }[] = [
  {
    id: "Target",
    label: "Targets",
    help: "Platforms this toolchain can compile for (cargo build --target <name>). Some also need that platform's linker or SDK.",
  },
  {
    id: "Component",
    label: "Components",
    help: "Tools and sources that come with the toolchain: rust-src and rust-analyzer for editors, clippy, rustfmt, offline docs.",
  },
];

/** What the common targets and components are for. Others show no description. */
const ABOUT: Record<string, string> = {
  "x86_64-pc-windows-msvc": "Windows x64 (this PC)",
  "i686-pc-windows-msvc": "32-bit Windows",
  "aarch64-pc-windows-msvc": "Windows on ARM",
  "x86_64-pc-windows-gnu": "Windows with the MinGW toolchain",
  "x86_64-unknown-linux-gnu": "Linux x64 (needs a Linux linker, or cargo zigbuild)",
  "x86_64-unknown-linux-musl": "Static Linux x64 binaries",
  "aarch64-unknown-linux-gnu": "Linux on ARM64 (Raspberry Pi 4/5, servers)",
  "wasm32-unknown-unknown": "WebAssembly for browsers (wasm-bindgen, trunk, Leptos)",
  "wasm32-wasip1": "WebAssembly for WASI runtimes (wasmtime)",
  "wasm32-wasip2": "WebAssembly components (WASI 0.2)",
  "aarch64-linux-android": "Android ARM64 phones (with the NDK)",
  "armv7-linux-androideabi": "Older 32-bit Android phones (with the NDK)",
  "x86_64-linux-android": "Android x86_64 (with the NDK)",
  "i686-linux-android": "Android x86 (with the NDK)",
  "aarch64-apple-darwin": "macOS on Apple silicon (needs the macOS SDK)",
  "x86_64-apple-darwin": "macOS on Intel (needs the macOS SDK)",
  "aarch64-apple-ios": "iOS devices (needs Xcode)",
  "thumbv7em-none-eabihf": "ARM Cortex-M4F / M7F microcontrollers",
  "thumbv6m-none-eabi": "ARM Cortex-M0 / M0+ microcontrollers (RP2040)",
  "riscv32imc-unknown-none-elf": "RISC-V microcontrollers (ESP32-C3)",
  rustc: "The compiler",
  cargo: "Package manager and build tool",
  "rust-std": "Standard library for this PC",
  clippy: "Lints (cargo clippy)",
  rustfmt: "Formatter (cargo fmt)",
  "rust-src": "Standard library source, for rust-analyzer and -Z build-std",
  "rust-analyzer": "Language server for editors",
  "rust-docs": "Offline documentation (rustup doc)",
  "llvm-tools": "LLVM tools (coverage, objdump, profdata)",
  "llvm-bitcode-linker": "Linker for GPU targets (nvptx)",
  "rust-analysis": "Old save-analysis data (not needed today)",
  miri: "Finds undefined behavior in unsafe code (nightly)",
  "rustc-dev": "Compiler internals for rustc plugins and tools (nightly)",
  "rustc-codegen-cranelift": "Faster debug builds with Cranelift (nightly)",
};

/** rustup targets and components of one toolchain, in the Installed / Not installed layout. */
export function PartsTab() {
  const tasks = useTasks();
  const toolchains = useQuery({ queryKey: keys.rustToolchains, queryFn: () => commands.rustToolchains() });
  const [picked, setPicked] = useState<string | null>(null);
  const toolchain = picked ?? toolchains.data?.find((t) => t.default)?.channel ?? toolchains.data?.[0]?.channel ?? null;
  const [kind, setKind] = useState(KINDS[0]);
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState<string | null>(null);

  const parts = useQuery({
    queryKey: [...keys.rustParts, kind.id, toolchain],
    queryFn: () => commands.rustParts(kind.id, toolchain!),
    enabled: !!toolchain,
  });

  const words = filter.trim().toLowerCase();
  const matches = (p: RustPart) =>
    !words || p.name.toLowerCase().includes(words) || (ABOUT[p.name] ?? "").toLowerCase().includes(words);
  const all = (parts.data ?? []).filter(matches);
  const installed = all.filter((p) => p.installed);
  // Described ones first: they are the ones people usually want.
  const available = all
    .filter((p) => !p.installed)
    .sort((a, b) => Number(!ABOUT[a.name]) - Number(!ABOUT[b.name]) || a.name.localeCompare(b.name));

  const run = async (action: PartAction, p: RustPart) => {
    if (!toolchain) return;
    const verb = action === "Add" ? "Add" : "Remove";
    setBusy(p.name);
    try {
      await tasks.run(`${verb} ${p.name} (${toolchain})`, () => commands.rustPart(kind.id, action, toolchain, p.name));
      toast.success(`${action === "Add" ? "Added" : "Removed"} ${p.name}`);
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const message = (text: string, spin = false) => (
    <TableRow>
      <TableCell colSpan={3} className="text-muted-foreground">
        <span className="flex items-center gap-2">
          {spin && <LoaderCircle className="size-4 animate-spin" />} {text}
        </span>
      </TableCell>
    </TableRow>
  );

  const header = (
    <TableHeader>
      <TableRow>
        <TableHead className="w-72">{kind.id === "Target" ? "Target" : "Component"}</TableHead>
        <TableHead>What it is for</TableHead>
        <TableHead className="w-32" />
      </TableRow>
    </TableHeader>
  );

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          {KINDS.map((k) => (
            <Button key={k.id} size="xs" variant={kind.id === k.id ? "default" : "secondary"} onClick={() => setKind(k)}>
              {k.label}
            </Button>
          ))}
        </div>
        <p className="text-sm text-muted-foreground">{kind.help}</p>
        <div className="flex flex-wrap items-center justify-end gap-4">
          <div className="relative w-64">
            <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Filter" className="pl-8" />
          </div>
          <Select value={toolchain ?? ""} onValueChange={setPicked}>
            <SelectTrigger className="w-44" aria-label="Toolchain">
              <SelectValue placeholder="Toolchain" />
            </SelectTrigger>
            <SelectContent>
              {(toolchains.data ?? []).map((t) => (
                <SelectItem key={t.name} value={t.channel}>
                  {t.channel}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Button size="sm" variant="ghost" onClick={() => parts.refetch()} disabled={parts.isFetching}>
            <RefreshCw className={parts.isFetching ? "animate-spin" : ""} /> Refresh
          </Button>
        </div>
      </div>

      {parts.isError && <p className="text-sm text-destructive">{errorText(parts.error)}</p>}

      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">
          Installed <span className="text-muted-foreground">{parts.isSuccess ? installed.length : ""}</span>
        </h3>
        <Card className="py-0">
          <Table>
            {header}
            <TableBody>
              {parts.isPending && message("Reading the list…", true)}
              {parts.isSuccess && installed.length === 0 && message(words ? "Nothing installed matches the filter." : "Nothing installed.")}
              {installed.map((p) => (
                <TableRow key={p.name}>
                  <TableCell className="truncate font-mono text-sm">{p.name}</TableCell>
                  <TableCell className="truncate text-muted-foreground">{ABOUT[p.name]}</TableCell>
                  <TableCell>
                    <div className="flex justify-end">
                      {p.required ? (
                        <span className="text-xs text-muted-foreground">Required</span>
                      ) : (
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          aria-label={`Remove ${p.name}`}
                          disabled={busy !== null}
                          onClick={() => run("Remove", p)}
                        >
                          {busy === p.name ? <LoaderCircle className="animate-spin" /> : <Trash2 />}
                        </Button>
                      )}
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      </section>

      <section className="flex flex-col gap-2">
        <h3 className="text-sm font-medium">
          Not installed <span className="text-muted-foreground">{parts.isSuccess ? available.length : ""}</span>
        </h3>
        <Card className="py-0">
          <Table>
            {header}
            <TableBody>
              {parts.isPending && message("Reading the list…", true)}
              {parts.isSuccess && available.length === 0 && message(words ? "Nothing matches the filter." : "Everything is installed.")}
              {available.map((p) => (
                <TableRow key={p.name}>
                  <TableCell className="truncate font-mono text-sm">{p.name}</TableCell>
                  <TableCell className="truncate text-muted-foreground">{ABOUT[p.name]}</TableCell>
                  <TableCell>
                    <div className="flex justify-end">
                      <Button size="sm" className="w-24" disabled={busy !== null} onClick={() => run("Add", p)}>
                        {busy === p.name ? <LoaderCircle className="animate-spin" /> : <Download />} Add
                      </Button>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      </section>
    </div>
  );
}
