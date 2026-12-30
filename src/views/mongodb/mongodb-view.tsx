import type { Overview } from "@/lib/bindings";
import { defaultVersion } from "@/lib/runtimes";
import { useServers } from "@/lib/servers";
import { DatabasesTab, MONGO } from "@/views/database/databases-tab";
import { CompassButton, CompassCard } from "@/views/database/compass";
import { OldDataCards } from "@/views/database/old-data";
import { UsersTab } from "@/views/database/users-tab";
import { ServerPage } from "@/views/server/server-page";

/**
 * MongoDB: only mongod.exe from MongoDB's zip, Essenv's mongod.cfg, one data folder per major,
 * databases and users through mongosh, MongoDB Compass as the viewer.
 */
export function MongoDbView({ overview }: { overview: Overview }) {
  const status = useServers().data?.mongodb;
  const running = status?.state === "Running";
  const installed = overview.installed.MongoDB ?? [];
  const def = defaultVersion(overview.config, "MongoDB");
  // The version a start uses (as in Rust): the default if installed, else the newest.
  const current = def && installed.includes(def) ? def : (installed[0] ?? null);
  return (
    <ServerPage
      runtime="MongoDB"
      overview={overview}
      configName="mongod.cfg"
      database
      extraTabs={[
        {
          value: "databases",
          label: "Databases",
          content: (
            <DatabasesTab
              id="mongodb"
              name="MongoDB"
              running={running}
              flavor={MONGO}
              viewer={<CompassButton running={running} />}
              footer={
                <>
                  <CompassCard />
                  <OldDataCards id="mongodb" name="MongoDB" running={running} current={current} />
                </>
              }
            />
          ),
        },
        { value: "users", label: "Users", content: <UsersTab id="mongodb" name="MongoDB" running={running} admin={MONGO.admin} /> },
      ]}
    />
  );
}
