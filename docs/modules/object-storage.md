# Object storage (RustFS, MinIO)

The S3 servers and their Buckets tab; the shared rules are in `servers.md`.

## RustFS and what both share

- Object storage (`servers::objstore`, a `Flavor` per server: RustFS and MinIO; add a difference
  there, not a second module). RustFS: the official Windows build (GitHub releases,
  `rustfs-windows-x86_64-v<ver>.zip` with its sha256 digest, one `rustfs.exe`). `servers\rustfs`
  holds `rustfs.env` (the config tab: `RUSTFS_<NAME>=value` lines passed as environment
  variables; RustFS reads every option from them), `data` and `logs`. Its own `RUSTFS_*` variables
  from Windows are dropped. RustFS splits its data-folder argument on spaces (FlyEnv's finding), so
  it runs in the data folder with `server .`. Essenv's env file: 127.0.0.1, the first free pair of
  9000/9001, 9010/9011, ... (S3 API, console at `/rustfs/console/`), log level info. Essenv sets
  `RUSTFS_CHECK_UPDATE=false` (it calls version.rustfs.com on every start otherwise) and
  `RUSTFS_OBS_LOG_DIRECTORY`. Credentials: `rustfsadmin` / `rustfsadmin` (decided: the usual
  defaults) until changed on the Connection tab, then DPAPI-encrypted (`credentials.bin`), passed in
  `RUSTFS_ACCESS_KEY` / `RUSTFS_SECRET_KEY`; the env file may not set them (nor the volumes or log
  folder). Config check: Essenv's line and address checks, then a throwaway run on free ports (its
  answer = fine, else its error lines). Logs: RustFS writes only JSON lines to its own rotated
  `rustfs.log` (`RUSTFS_OBS_USE_STDOUT` changes nothing); the Logs tab shows them as text
  (`objstore::readable_line`) next to `console.log`. Stop ends the process (no stop API, Ctrl+C
  cannot reach it; strict durability, it heals after "Unclean shutdown detected"). S3 answers 503
  "waiting for storage_quorum" for a moment on the first start. e2e (`servers`): four broken env
  files refused (one by RustFS itself), signed S3 ListBuckets (AWS Signature V4, `s3()` in run.mjs)
  with the right credentials and refused with a wrong secret or none, the console page, Stats, disk,
  the readable start line, no update check, new credentials (only while the defaults are in use,
  put back), Stop frees both ports; `--downloads` starts and cancels an install. The `servers` and
  `downloads` object storage tests run for every entry of `OBJSTORES` in run.mjs (RustFS, MinIO).

## MinIO

- MinIO (`MINIO` flavor): Silo builds (`pgsty/silo`, the decided exception in `servers.md`). Versions: Silo's
  GitHub releases with `silo_<digits>.0.0_windows_amd64.zip` (sha256 digest; only the releases since
  2026-10-26, older ones are tarballs of `minio.exe`), tag `RELEASE.2026-12-07T07-00-00Z` shown as
  `2026.12.07` (`silo_version`; two on one day: the newer kept). One `silo.exe`. `servers\minio`
  holds `minio.env`, `data`, `logs`; like RustFS every setting is a `MINIO_<NAME>=value` environment
  variable, the addresses too (`MINIO_ADDRESS`, `MINIO_CONSOLE_ADDRESS`: no flags, no
  `MINIO_CONFIG_ENV_FILE`, which the file may not set, nor the volumes or the root user / password,
  old access / secret key names included). Runs `silo.exe server .` in the data folder with
  `MINIO_UPDATE=off`. Credentials `minioadmin` / `minioadmin` until changed (`MINIO_ROOT_USER` /
  `MINIO_ROOT_PASSWORD`). It logs only to its console (`console.log`; its exit reason is the status
  output); its `FATAL` lines are the config check's reason (e.g. a bad `MINIO_BROWSER`). The console
  is at `/` on the console port; it creates no `%USERPROFILE%\.minio`.

## Buckets tab

- Buckets tab (`servers::s3`, shared by every object storage server, needs it running): Essenv's
  own S3 client, AWS Signature V4 (us-east-1, path-style, checked against AWS's published example)
  with `hmac` and `roxmltree`, the root credentials, the API port from the env file. Buckets (S3's
  name rules checked in Rust), a folder's objects with ListObjectsV2 and `/` as delimiter (at most
  200), New bucket, Delete bucket (typed name, a task: deletes its objects one by one first; in a versioned
  bucket every version and delete marker by its id, a plain delete only hides them), Upload
  (open dialog, into the open folder under the file's name; one streamed PUT with
  `UNSIGNED-PAYLOAD`, up to 5 GB, progress and Cancel through atomics shared with reqwest's body),
  Download (save dialog, `<file>.part` renamed when complete), Delete object. Keys with `.` / `..`
  segments are refused. e2e: an `e2e-bucket-*` bucket, uploads of a file named with a space, `ü`
  and `+` into the root and `docs/`, the folder listing, the object read back with the test's own
  signing, a download over an existing file, bad names / folders / paths refused, the tab's tables,
  delete object, a wrong typed name refused, the non-empty bucket deleted (also in `finally`).
