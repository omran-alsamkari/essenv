import type { Overview } from "@/lib/bindings";
import { defaultVersion } from "@/lib/runtimes";
import { useServers } from "@/lib/servers";
import { DatabasesTab, POSTGRES } from "@/views/database/databases-tab";
import { OldDataCards } from "@/views/database/old-data";
import { PgAdminButton, PgAdminCard } from "@/views/database/pgadmin";
import { UsersTab } from "@/views/database/users-tab";
import { ServerPage } from "@/views/server/server-page";

/**
 * PostgreSQL: EDB's Windows binaries, Essenv's postgresql.conf / pg_hba.conf, one data folder per
 * major (older ones can be upgraded or removed), databases and users, pgAdmin from PyPI.
 */
export function PostgreSqlView({ overview }: { overview: Overview }) {
  const status = useServers().data?.postgresql;
  const running = status?.state === "Running";
  const installed = overview.installed.PostgreSQL ?? [];
  const def = defaultVersion(overview.config, "PostgreSQL");
  // The version a start uses (as in Rust): the default if installed, else the newest.
  const current = def && installed.includes(def) ? def : (installed[0] ?? null);
  return (
    <ServerPage
      runtime="PostgreSQL"
      overview={overview}
      configName="postgresql.conf"
      database
      extraTabs={[
        {
          value: "databases",
          label: "Databases",
          content: (
            <DatabasesTab
              id="postgresql"
              name="PostgreSQL"
              running={running}
              flavor={POSTGRES}
              viewer={<PgAdminButton running={running} />}
              footer={
                <>
                  <PgAdminCard />
                  <OldDataCards id="postgresql" name="PostgreSQL" running={running} current={current} />
                </>
              }
            />
          ),
        },
        { value: "users", label: "Users", content: <UsersTab id="postgresql" name="PostgreSQL" running={running} admin={POSTGRES.admin} /> },
      ]}
    />
  );
}
