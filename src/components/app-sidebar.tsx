import { type ReactNode } from "react";
import { Moon, PanelLeftClose, PanelLeftOpen, Play, RotateCw, Settings, Square, Sun } from "lucide-react";
import logo from "@/assets/essenv-logo.svg";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { GROUPS, type Module } from "@/lib/modules";
import { version } from "../../package.json";
import { setTheme, useTheme } from "@/lib/theme";
import { cn } from "@/lib/utils";

export type ServiceAction = "start" | "stop" | "restart";

type Props = {
  collapsed: boolean;
  onToggle: () => void;
  selected: string;
  onSelect: (id: string) => void;
  /** Modules that are downloaded / configured. Others are grayed out. */
  installed: Set<string>;
  running: Set<string>;
  /** Servers starting or stopping now: amber, their buttons wait. */
  changing: Set<string>;
  onAction: (id: string, action: ServiceAction) => void;
};

// Layout note: every row keeps the same height and left padding whether the sidebar is
// collapsed or not, so the icons never move when toggling.
export function AppSidebar({ collapsed, onToggle, selected, onSelect, installed, running, changing, onAction }: Props) {
  return (
    <aside
      className={cn(
        "flex h-screen shrink-0 flex-col overflow-hidden border-r bg-sidebar text-sidebar-foreground transition-[width] duration-200",
        collapsed ? "w-14" : "w-72",
      )}
    >
      {/* Top: app icon + collapse toggle */}
      <div className={cn("flex h-14 shrink-0 items-center border-b px-3", collapsed ? "justify-center" : "justify-between")}>
        {!collapsed && (
          <div className="flex items-center gap-2 font-semibold">
            <img src={logo} alt="" className="size-7" />
            Essenv
          </div>
        )}
        <Button variant="ghost" size="icon-sm" onClick={onToggle} aria-label={collapsed ? "Expand sidebar" : "Collapse sidebar"}>
          {collapsed ? <PanelLeftOpen /> : <PanelLeftClose />}
        </Button>
      </div>

      {/* Modules */}
      <nav
        className={cn(
          "flex-1 overflow-x-hidden overflow-y-auto px-2 py-3 [scrollbar-color:var(--border)_transparent]",
          collapsed ? "[scrollbar-width:none]" : "[scrollbar-width:thin]",
        )}
      >
        {GROUPS.map((group, i) => (
          <div key={group.title} className={cn(i > 0 && "mt-3")}>
            {/* Group title. When collapsed the same height is kept, with a divider instead of text. */}
            <div className="mb-1 flex h-6 items-center px-3">
              {collapsed ? (
                <div className="w-full border-t" />
              ) : (
                <span className="truncate text-xs font-medium tracking-wide text-muted-foreground uppercase">
                  {group.title}
                </span>
              )}
            </div>
            <ul className="flex flex-col gap-0.5">
              {group.modules.map((mod) => (
                <ModuleItem
                  key={mod.id}
                  mod={mod}
                  collapsed={collapsed}
                  active={selected === mod.id}
                  available={mod.kind === "group" || installed.has(mod.id)}
                  running={running.has(mod.id)}
                  changing={changing.has(mod.id)}
                  onSelect={() => onSelect(mod.id)}
                  onAction={(a) => onAction(mod.id, a)}
                />
              ))}
            </ul>
          </div>
        ))}
      </nav>

      {/* Settings: always pinned to the bottom, with the light / dark switch */}
      <div className={cn("flex shrink-0 gap-1 border-t p-2", collapsed ? "flex-col-reverse" : "items-center")}>
        <NavButton
          collapsed={collapsed}
          label="Settings"
          active={selected === "settings"}
          onClick={() => onSelect("settings")}
          icon={<Settings />}
        />
        <ThemeButton collapsed={collapsed} />
      </div>
      {/* Release stage and version, the same height collapsed or not */}
      <div className={cn("flex h-8 shrink-0 items-center gap-2 px-3 text-xs text-muted-foreground", collapsed && "justify-center px-0")}>
        {!collapsed && <span className="rounded-sm bg-warning/15 px-1.5 py-0.5 font-medium text-warning">Beta</span>}
        <span className={cn("font-mono", collapsed && "text-[10px]")}>v{version}</span>
      </div>
    </aside>
  );
}

function ModuleItem({
  mod,
  collapsed,
  active,
  available,
  running,
  changing,
  onSelect,
  onAction,
}: {
  mod: Module;
  collapsed: boolean;
  active: boolean;
  available: boolean;
  running: boolean;
  changing: boolean;
  onSelect: () => void;
  onAction: (a: ServiceAction) => void;
}) {
  const Icon = mod.icon;
  return (
    <li className="flex items-center gap-1">
      <NavButton
        collapsed={collapsed}
        label={available ? mod.name : `${mod.name} (not installed)`}
        text={mod.name}
        active={active}
        running={running}
        changing={changing}
        muted={!available}
        onClick={onSelect}
        icon={<Icon />}
      />
      {!collapsed && mod.kind === "service" && available && (
        <div className="flex shrink-0 items-center">
          <ActionButton label="Stop" disabled={!running || changing} onClick={() => onAction("stop")}>
            <Square />
          </ActionButton>
          <ActionButton label="Restart" disabled={!running || changing} onClick={() => onAction("restart")}>
            <RotateCw />
          </ActionButton>
          <ActionButton label="Start" disabled={running || changing} onClick={() => onAction("start")}>
            <Play />
          </ActionButton>
        </div>
      )}
    </li>
  );
}

function NavButton({
  collapsed,
  label,
  text = label,
  icon,
  active,
  running = false,
  changing = false,
  muted = false,
  onClick,
}: {
  collapsed: boolean;
  /** Tooltip text when collapsed. */
  label: string;
  /** Visible text when expanded. */
  text?: string;
  icon: ReactNode;
  active: boolean;
  running?: boolean;
  changing?: boolean;
  muted?: boolean;
  onClick: () => void;
}) {
  const button = (
    <button
      onClick={onClick}
      className={cn(
        "flex h-8 min-w-0 flex-1 items-center gap-2.5 rounded-md px-3 text-sm transition-colors [&_svg]:size-4 [&_svg]:shrink-0",
        active ? "bg-sidebar-accent font-medium" : "hover:bg-sidebar-accent/60",
        changing
          ? "text-status-starting-text"
          : running
            ? "text-status-running-text"
            : muted
              ? "text-muted-foreground/60"
              : active && "text-sidebar-accent-foreground",
      )}
    >
      {icon}
      {!collapsed && <span className="truncate">{text}</span>}
    </button>
  );

  if (!collapsed) return button;
  return (
    <Tooltip>
      <TooltipTrigger asChild>{button}</TooltipTrigger>
      <TooltipContent side="right">{label}</TooltipContent>
    </Tooltip>
  );
}

function ActionButton({
  label,
  disabled,
  onClick,
  children,
}: {
  label: string;
  disabled: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button variant="ghost" size="icon-xs" disabled={disabled} onClick={onClick} aria-label={label}>
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}

function ThemeButton({ collapsed }: { collapsed: boolean }) {
  const theme = useTheme();
  const label = theme === "dark" ? "Switch to light theme" : "Switch to dark theme";
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button
          onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
          aria-label={label}
          className={cn(
            "flex h-8 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-sidebar-accent/60 hover:text-foreground [&_svg]:size-4",
            collapsed ? "w-full" : "w-8",
          )}
        >
          {theme === "dark" ? <Sun /> : <Moon />}
        </button>
      </TooltipTrigger>
      <TooltipContent side={collapsed ? "right" : "top"}>{label}</TooltipContent>
    </Tooltip>
  );
}
