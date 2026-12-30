# Databases (MariaDB, MySQL, PostgreSQL, MongoDB)

The database servers, their viewers (phpMyAdmin, pgAdmin, Compass) and export / import; the shared rules are in `servers.md`.

## Shared rules, MariaDB and MySQL

- Each database has one `impl DatabaseServer` (`servers::database`, on top of `Server`) at the end of
  its file; `commands/databases.rs` finds it by id and has no `match` per database.
- The default version and the config file can change while a server runs. What talks to the running
  server (clients, the stop command, passwords) takes a `&RunningServer`, the version and ports it
  was started with, from `Servers::running`; it never reads them from the config again. What works
  on a stopped server's files takes the version or major as a parameter.
- A database is a server (`Runtime::is_database()`, also `is_server()`) on the shared server page with
  `database` set: Stats adds a Disk tile and an hour-long chart of the data folder (`servers::db`
  disk sampler, every 30 s, also while stopped), ports are shown as `127.0.0.1:<port>`, and the
  Databases / Users tabs (`src/views/database/`) replace Sites.
- MariaDB and MySQL share `servers::mysqld`: every function takes the `Runtime`, and `Flavor` holds
  what differs (server / client / admin exe, built-in accounts, collation, MySQL's `mysqlx=OFF`).
  Add a difference there, not a second module. Both default to port 3306: running both needs one
  moved in its my.ini (the port check names the other).
- Data lives in `servers\<id>\data` (outside the version), made on the first start
  (`mariadb-install-db`; `mysqld --initialize-insecure --console` with Essenv's my.ini) and stamped
  with `essenv-version.txt`: a newer version upgrades it (`Server::after_start`: MariaDB runs
  `mariadb-upgrade`, MySQL upgrades while starting and is only re-stamped once it answers), an older
  one is refused (`db::compare_data`). A `datadir` the user puts in my.ini is followed
  (`mysqld::data_dir`; root's password is then kept in that folder). Remove data (typed name) deletes it; the next start makes a
  new one.
- The config check is the server's own: `mariadbd --help --verbose`, `mysqld --validate-config
  --console` (without `--console` MySQL writes the errors to its error.log, not to us).
- Listens on 127.0.0.1 only. The admin user has no password by default; Set root password changes
  every root account and keeps the password DPAPI-encrypted (`servers\<id>\root-password.bin`, only
  this Windows user can read it) so Essenv's own actions still log in. For PostgreSQL and MySQL it must be
  ASCII (`db::check_ascii_password`): their tools read it from the environment in the PC's code page.
- Essenv talks to the server through the version's own client (`mariadb.exe` / `mysql.exe --no-defaults`), SQL on
  stdin, the password in `MYSQL_PWD`: never on the command line. Names are checked
  (`db::check_name`: letters, digits, `_`), passwords quoted (`db::sql_string`).
- Stop is clean: `ServerSpec.stop` is a function that builds the stop command when Stop is pressed
  (`mariadb-admin` / `mysqladmin shutdown`, with the current password), then waits up to 20 s for the server to end
  before the tree is killed. A server that writes only to its own log (`log-error`) gives its exit
  reason through `Server::exit_reason`.
- MariaDB versions: the REST API (`downloads.mariadb.org`, on the download allow-list in
  `validate.rs`; it redirects to mirrors, the sha256 from the API is checked).
- MySQL versions: the mysql-server git tags (one GitHub `matching-refs` request; MySQL's download
  pages refuse scripts). Offered: every LTS line from 8.4 (`MYSQL_LTS`, add new LTS lines there) and
  the newest innovation line if newer than the newest LTS; each line's newest release whose zip
  answers a HEAD on `cdn.mysql.com/Downloads/`, else `/archives/`. No published checksum: the
  installer logs the sha256 it computed (as for any source without one).

## phpMyAdmin

- phpMyAdmin (`servers::phpmyadmin`, MariaDB and MySQL): downloaded on the first click (newest from
  `version.json`, sha256 checked) into `<data>\tools\phpmyadmin`, run as the server
  `phpmyadmin@<database>` with PHP's built-in server (`php -n`, only its extensions, deprecations
  hidden) on a free port in 8890-8989, on the default PHP (else the newest with mysqli). Its
  `config.inc.php` logs in as root from env vars (`ESSENV_DB_PORT`, `ESSENV_DB_PASSWORD`): the
  password is never written to disk. `Servers::stop(id)` also stops every `*@<id>` tool; setting the
  root password stops it so the next Open uses the new one. Update / Remove on the Databases tab.

## PostgreSQL

- PostgreSQL (`servers::postgres`): EDB's binaries zip (versions: postgresql.org `versions.json`,
  supported majors' newest minor, each HEAD-checked on `get.enterprisedb.com`, build `-2` then `-1`;
  `pgAdmin 4`, `StackBuilder`, `doc` are skipped while extracting, `runtime::skipped_entry`).
  Essenv's `postgresql.conf` and `pg_hba.conf` live in `servers\postgresql` and are passed with
  `-c config_file= -c hba_file=`; one data folder per major (`data-19`, `initdb -U postgres -E UTF8
  --no-locale --auth=trust`, that in-folder trust hba is only read by pg_upgrade). The first
  postgresql.conf takes 5432 or the next free port (a PostgreSQL Windows service often has 5432).
  pg_hba: `postgres` is `trust` until a password is set (then scram, `pg_reload_conf()`), every other
  user always needs its password. postgres's password is kept per major
  (`root-password-<major>.bin`: each folder has its own postgres). Users get `GRANT ALL ON DATABASE`
  and in it all rights on the public schema, its tables, sequences and routines, the ones postgres makes
  later too (`grants`). An import runs as postgres: afterwards what was replaced goes back to its owner
  and those rights are given again. Drop user reassigns
  what it owns to postgres in each database first. psql: `-X -q -A -t -F <0x1f>`, PGPASSWORD,
  `pg_string` (only `'` doubled: standard_conforming_strings). Config check: `postgres -C port -c
  config_file=<tmp>` against the data folder, or a throwaway `initdb` in `.check-data` when there is
  none yet. Stop: `pg_ctl stop -m fast -w`. Other majors' folders are listed on the Databases tab with
  Upgrade (`pg_upgrade`, both versions installed, the current major's folder must not exist yet; the
  old folder stays; the new data is made in `servers\postgresql\pg_upgrade` and only gets its name when all
  worked) and Remove. pg_upgrade runs in a job of its own (`ctx.run_in`): PostgreSQL makes its child
  processes suspended, and one whose server was ended before it woke it up stays for good, with the
  files in use and nothing that leads to it. A cancel stops the servers cleanly first, then closes the job.

## pgAdmin

- pgAdmin (`servers::pgadmin`, PostgreSQL): `pgadmin4` from PyPI in its own venv
  (`tools\pgadmin4\venv`) made from a Python of the Python page, like phpMyAdmin uses a PHP from the
  PHP page. Only Python 3.10-3.13 work (its pywinpty 2.0 pin has no newer Windows wheels): default
  Python if it is one, else the newest installed one, else the button says to install 3.13. pip runs
  with `--no-cache-dir` (nothing left in pip's own cache). PyPI's 9.19 shipped without its built web
  app (`static/js/generated`; the page never gets past "Loading"): install checks for
  `app.bundle.js` and steps back to older releases; an install without it counts as not installed.
  Runs in desktop mode (`PGADMIN_SERVER_MODE=OFF`, no pgAdmin login) as `pgadmin@postgresql` on
  127.0.0.1:5050-5149; `PGADMIN_INT_KEY` (random per start) protects it, Essenv opens
  `/?key=<key>` (sets its cookie; every request without it is a 401, so readiness = any answer).
  `CONFIG_DISTRO_FILE_PATH` points to `tools\pgadmin4\essenv_config.py` (DATA_DIR inside the tools
  folder, never `%APPDATA%`); Essenv's server is registered with `setup.py setup-db` and
  `load-servers --replace` before each start. pgAdmin always asks for a password unless the server
  has a passfile, so `servers.json` sets `PassFile` to `tools\pgadmin4\pgpass.conf`
  (`127.0.0.1:<port>:*:postgres:<password>`, `:` and `\` escaped), rewritten on each start and on
  every root password change.

## Export / Import

- Export / Import (Databases tab row buttons, MariaDB / MySQL / PostgreSQL; tasks with Cancel): a
  `.sql` file picked in a save / open dialog. Export runs the running version's own dump tool
  (`mariadb-dump` / `mysqldump` with `--single-transaction --routines --triggers --events --hex-blob`,
  MySQL also `--set-gtid-purged=OFF`; `pg_dump --no-owner --no-privileges --clean --if-exists`: without the last two its dump fails to
  load again over its own tables) into `<file>.part`,
  renamed only when it succeeded (`db::export_to`), so a failed or cancelled export leaves nothing
  and never half-replaces an existing file. Import asks first, then feeds the file to the client
  (`mariadb` / `mysql` on stdin; `psql -v ON_ERROR_STOP=1 -f`), stopping at the first error, which
  the task's error shows. Passwords as for the other actions (`MYSQL_PWD`, `PGPASSWORD`). MongoDB
  has none (it needs MongoDB's separate Database Tools).

## MongoDB

- MongoDB (`servers::mongo`): versions from `downloads.mongodb.org/current.json` (newest release of
  each line of the newest two majors; never the 52 MB `full.json`). Only `bin\mongod.exe` is
  downloaded: a seekable HTTP range reader (`RemoteFile`) hands the official zip to the `zip` crate,
  which reads its directory from the end and unpacks only that entry (52 of 996 MB; the rest is
  `.pdb` debug symbols and mongos), its CRC checked; MongoDB's published sha256 covers the whole zip
  and is not used (decided). Use the Content-Length header of the HEAD, not reqwest's
  `content_length()` (that is the empty body's size for a HEAD). `mongosh` (GitHub releases of
  mongodb-js/mongosh, sha256 from the release's asset digest) is shared in `tools\mongosh`, comes
  with the first MongoDB version and goes with the last (`runtime::uninstall`). Data per major
  (`data-9`), `--dbpath` on the command line (not in mongod.cfg); mongod.cfg is YAML, Windows paths
  in single quotes. Config check: `mongod --config <tmp> --outputConfig` (its refusal is printed as
  JSON log lines: only the errors' `errmsg` is shown). Databases / users / stop / Open shell go
  through mongosh `--eval`; passwords travel in `ESSENV_ROOT_PW` / `ESSENV_NEW_PW` and the script reads
  `process.env`, never the command line. Users are made in `admin` with `dbOwner` on their databases.
  No login until Set root password: it makes `root` (role root) and mongod restarts with `--auth`
  (`--auth` follows whether the password file exists); Remove drops root and restarts without it.
  New database makes an empty `essenv_init` collection (MongoDB only keeps a database with data).

## MongoDB Compass

- MongoDB Compass (`servers::compass`) is MongoDB's viewer (decided while building: every
  Mongo Express release on npm since 1.0 lacks its built web pages, `build-assets.json`, and crashes on
  start). The isolated edition's Windows zip (no telemetry or update checks; GitHub releases of
  mongodb-js/compass, 222 MB, sha256 from the asset digest) into `tools\compass\app`. A desktop app,
  not a server: Open starts `MongoDBCompassIsolatedEdition.exe <connection string>
  --user-data-dir=tools\compass\data --ignore-additional-command-line-flags` (Compass refuses flags it
  does not know without the last one) and it runs on its own; Update / Remove ask to close it first.

## Tests

- e2e group `databases`: an `e2e_*` database and user made and dropped (the user logs in with the
  server's own client outside Essenv, writes and reads a row; its old password and, once dropped, the
  user are refused), an Export / Import round trip into a second
  database plus a broken .sql refused (not MongoDB), Stats with disk, a bad config
  refused (put back if it was ever saved), clean Stop (its log's shutdown line), for MariaDB, MySQL,
  PostgreSQL and MongoDB (each skipped when not installed); phpMyAdmin logged in and pgAdmin opened with its
  key (its web app loads, 401 without the key), both stopped with their database (skipped when not
  installed). Never touches the user's databases or the root password.
