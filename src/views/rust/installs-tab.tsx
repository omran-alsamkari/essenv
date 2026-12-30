import { GlobalPackagesTab } from "@/components/global-packages-tab";

const POPULAR = ["cargo-watch", "cargo-edit", "cargo-expand", "sqlx-cli", "trunk", "wasm-pack", "ripgrep", "tokei"];

/** Rust command-line tools built with `cargo install` into Essenv's cargo\bin (on PATH). */
export function InstallsTab() {
  return (
    <div className="flex flex-col gap-3">
      <p className="text-sm text-muted-foreground">
        Tools from crates.io, built from source with your default toolchain (installing can take a few minutes). Their
        commands are in Essenv's cargo\bin, so they work in any new terminal.
      </p>
      <GlobalPackagesTab manager="Cargo" label="cargo" popular={POPULAR} example="cargo-watch or ripgrep@14.1.0" />
    </div>
  );
}
