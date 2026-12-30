import React from "react";
import ReactDOM from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";
import { TaskProvider } from "@/lib/tasks";
import { initTheme } from "@/lib/theme";
import App from "./App";
import "./styles/essenv-theme.css";
import "./index.css";

// The same as Windows until the user picks one (see lib/theme.ts).
initTheme();

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // Data comes from local Rust, not a server: no need to refetch on focus, and it works offline
      // (by default a query waits for the network without a word).
      refetchOnWindowFocus: false,
      networkMode: "always",
      retry: false,
      staleTime: 30_000,
    },
    mutations: { networkMode: "always" },
  },
});

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <QueryClientProvider client={queryClient}>
      <TooltipProvider>
        <TaskProvider>
          <App />
        </TaskProvider>
        <Toaster position="bottom-right" richColors />
      </TooltipProvider>
    </QueryClientProvider>
  </React.StrictMode>,
);
