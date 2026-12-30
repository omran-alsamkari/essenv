# Cache and search (Redis, Meilisearch, Typesense)

The cache and search servers with their data tabs; the shared rules are in `servers.md`.

## Redis

- Redis (`servers::redis`): the official Linux build from Redis's apt repository
  (`packages.redis.io`, signed; decided: no Windows port, no Memurai) in its own distribution
  `Essenv-Redis`. Versions come from the repository's `Packages` list for noble. One version at a
  time, installed pinned (`redis-server=<apt version>`) and held; Change version refuses to go back
  while there is data (a snapshot or append-only files), and puts dpkg in order after it failed or was
  cancelled (`REPAIR`); apt runs with `--force-confdef --force-confold` (without a terminal,
  dpkg's question about the changed redis.conf stops apt). The package's init script is blocked
  while apt installs (`policy-rc.d`). Essenv writes its own `/etc/redis/redis.conf` (the package's is kept as
  `redis.conf.dist`): `bind 127.0.0.1 -::1` (reached from Windows through WSL's localhost
  forwarding), the first free port of 6379-6388, data in `/var/lib/redis`. Config check: Redis has
  no check flag, so the text is run with `redis-server` on a copy with `port 0`, no snapshot and
  `timeout 2`; still running = fine, else the `FATAL CONFIG FILE ERROR` lines are the reason. Stop
  is SIGTERM (Redis saves its snapshot, like SHUTDOWN). Don't use `redis-cli shutdown`: it reads
  redis.conf at stop time, so a password or port changed while running kept Redis from stopping.
  A Redis left running (Essenv killed) holds its port through wslrelay, so `spec` stops it first.
  The runner starts it with `setpriv` (not `runuser`, which stays as its parent), so `$pid` is
  redis-server: Stats measure Redis itself, and the runner's trap stops only that pid. Never
  `pkill` from the trap: the previous run's runner gets its hang-up a moment after Stop and would
  kill the Redis the next start just launched.
  Password = `requirepass` in redis.conf (Set / Remove on the Connection tab restarts a running
  Redis); Open shell passes it in `REDISCLI_AUTH`. The disk chart reads `\\wsl$` only while the
  distribution runs (`server::readable_data_dir`): reading it would start WSL. e2e (`servers`): bad
  redis.conf refused, keys written and read from Windows over RESP (database 15, `e2e:*` keys
  only), INFO version, Stats, disk, the log's ready line, clean stop (`ready to exit`, `dump.rdb`),
  port freed; `--downloads` starts and cancels an install when Redis isn't installed.
- Redis Keys tab (`servers::redis_keys`, needs Redis running): Essenv's own RESP2 client
  (`servers::resp`, commands as bulk-string arrays, pipelined, bulk values cut at 512 KB) on
  127.0.0.1 with the password from redis.conf. Databases from `CONFIG GET databases` + `INFO
  keyspace`; keys by pattern with SCAN (never KEYS), at most 500, with TYPE / TTL / MEMORY USAGE;
  a value shows a string, or the first 100 items of a list / set / sorted set / hash / stream.
  JSON is shown when present, but the apt `redis-server` package has no modules (no JSON, time
  series or search). Delete key; Flush database needs the database number typed (checked in Rust
  too). e2e: keys of every type in database 15 read back through the commands, the tab's table,
  delete, a wrong typed number refused; Flush only when database 15 was empty before; e2e keys are
  always deleted afterwards.

## Meilisearch

- Meilisearch (`servers::meilisearch`): the official Windows build, one exe per version from its
  GitHub releases (`meilisearch-windows-amd64.exe`, sha256 from the asset digest; the installer
  copies a plain `.exe` download into the version folder). config.toml, data, dumps and
  `logs\meilisearch.log` live in `servers\meilisearch`; Essenv's config.toml sets development mode,
  `127.0.0.1:7700` (or the next free port) and `no_analytics = true`. Meilisearch only logs to its
  console: `ServerSpec.log_file` appends the main process's output to a file. Its own `MEILI_*`
  variables from Windows are dropped. Config check: the text is started on a copy with a throwaway
  data folder and a free port (answers = fine, else its `Error:` block). The data folder's `VERSION`
  decides: older data starts with the upgrade option of that version (`upgrade_flag`: `--upgrade-db`
  since 1.51, `--experimental-dumpless-upgrade` from 1.13; older versions cannot), newer data is
  refused by Essenv. No clean-stop step (no shutdown API; LMDB keeps
  committed writes). Master key: DPAPI-encrypted (`master-key.bin`), passed in `MEILI_MASTER_KEY`;
  Set / Remove restarts a running Meilisearch. Stats has the disk chart of its data folder. e2e
  (`servers`): bad config.toml refused, an `e2e_movies` index found with a typo, the dashboard at
  `/`, Stats, disk, the log's listening line, the master key (401 without, 200 with; set only when
  none was set, always removed), Stop frees the port; `--downloads` starts and cancels an install.
- Meilisearch Indexes tab (`servers::meilisearch_api`, needs it running): its HTTP API on
  127.0.0.1 with the master key (Bearer) when set. Indexes from `/indexes` with counts and sizes
  from `/stats`; an index's first 20 documents (`/documents`) or the hits of its own search; index
  names are checked before a URL is made (`check_uid`). Delete index needs its name typed (checked
  in Rust too) and waits for Meilisearch's task. Create dump is a task (waits for the dump task, Cancel
  stops waiting) into `servers\meilisearch\dumps`. e2e: an `e2e_books` index listed with its count and
  primary key, documents, a typo search, a bad name refused, the tab's table, a dump made (and
  deleted again), a wrong typed name refused, delete.

## Typesense

- Typesense (`servers::typesense`, replaced the sidebar's "Supercharged"): the official Linux build
  (no Windows build) in its own distribution `Essenv-Typesense`. Versions are the stable GitHub
  releases (`v30.2`, the old `v0.25.2` style too); the tarball comes from
  `dl.typesense.org/releases/<v>/typesense-server-<v>-linux-amd64.tar.gz` (no published checksum:
  the sha256 is logged), downloaded on Windows (progress, Cancel), copied in and unpacked to
  `/opt/typesense` (one version at a time; Change version refuses to go back while data exists).
  Its ini `/etc/typesense/typesense-server.ini` (Essenv's: 127.0.0.1, 8108 or the next free port,
  data `/var/lib/typesense`, log `/var/log/typesense/typesense.log`) holds the admin API key, a
  random one made inside the distribution; New key (Connection tab) restarts a running Typesense.
  Config check: Typesense ignores unknown options and bad numbers, so Essenv first checks what it
  relies on (`api-port` / `peering-port` are port numbers, `api-key` is set), then runs the text on a
  copy with other ports and a throwaway data folder until it ends or listens on its API port (at
  most 15 s; listening = fine, else its `E` lines). Every start logs "Node not ready yet" / "Peer refresh failed" as errors: not reasons
  (`is_noise`). `/health` answers 503 for about 2.5 s after start. Runner and stop like Redis
  (`setpriv`, the trap stops only its own pid, SIGTERM). e2e (`servers`): a bad port (Essenv) and a
  bad address (Typesense) refused, `/debug` version, 401 without the key, an `e2e_movies`
  collection found with a typo (deleted afterwards), Stats, disk, the log's start line, nothing left
  running, port freed; `--downloads` starts and cancels an install when it isn't installed.
- Typesense Collections tab (`servers::typesense_api`, needs it running): its HTTP API on 127.0.0.1
  with the API key from the ini (`X-TYPESENSE-API-KEY`). Collections with document counts and
  fields; a collection's first 20 documents (search `q=*`) or the hits of a search through its
  indexed text fields (`string`, `string[]`; not the `.*` of an auto schema). Collection names are
  URL-encoded path segments (Typesense allows spaces and more), only empty / control characters
  refused. Delete collection needs its name typed (checked in Rust too). e2e: an `e2e_books two`
  collection (a name that needs encoding) listed with its count and fields, documents, a typo
  search, a search by another field, a bad name refused, the tab's table, a wrong typed name
  refused, delete.
