import type { Overview } from "@/lib/bindings";
import { useServers } from "@/lib/servers";
import { DatabasesTab, MYSQL } from "@/views/database/databases-tab";
import { PhpMyAdminButton, PhpMyAdminCard } from "@/views/database/phpmyadmin";
import { UsersTab } from "@/views/database/users-tab";
import { ServerPage } from "@/views/server/server-page";

/** MySQL: official Windows zips from cdn.mysql.com, Essenv's my.ini and data folder, databases and users. */
export function MySqlView({ overview }: { overview: Overview }) {
  const running = useServers().data?.mysql?.state === "Running";
  return (
    <ServerPage
      runtime="MySQL"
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
              id="mysql"
              name="MySQL"
              running={running}
              flavor={MYSQL}
              viewer={<PhpMyAdminButton id="mysql" running={running} />}
              footer={<PhpMyAdminCard />}
            />
          ),
        },
        { value: "users", label: "Users", content: <UsersTab id="mysql" name="MySQL" running={running} admin={MYSQL.admin} /> },
      ]}
    />
  );
}
