import type { Overview } from "@/lib/bindings";
import { useServers } from "@/lib/servers";
import { DatabasesTab, MARIADB } from "@/views/database/databases-tab";
import { PhpMyAdminButton, PhpMyAdminCard } from "@/views/database/phpmyadmin";
import { UsersTab } from "@/views/database/users-tab";
import { ServerPage } from "@/views/server/server-page";

/** MariaDB: official Windows zips, Essenv's my.ini and data folder, databases and users. */
export function MariaDbView({ overview }: { overview: Overview }) {
  const running = useServers().data?.mariadb?.state === "Running";
  return (
    <ServerPage
      runtime="MariaDB"
      overview={overview}
      configName="my.ini"
      configLanguage="ini"
      database
      extraTabs={[
        {
          value: "databases",
          label: "Databases",
          content: (
            <DatabasesTab
              id="mariadb"
              name="MariaDB"
              running={running}
              flavor={MARIADB}
              viewer={<PhpMyAdminButton id="mariadb" running={running} />}
              footer={<PhpMyAdminCard />}
            />
          ),
        },
        { value: "users", label: "Users", content: <UsersTab id="mariadb" name="MariaDB" running={running} admin={MARIADB.admin} /> },
      ]}
    />
  );
}
