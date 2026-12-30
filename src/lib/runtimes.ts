// Per-runtime text and defaults used by the shared runtime pages (projects, versions).
import type { Config, Runtime } from "./bindings";

export type RuntimeInfo = {
  name: string;
  /** Default port for new projects (the first free one from here is used). */
  defaultPort: number;
  /** Placeholder for the "script or command" field. */
  entryPlaceholder: string;
  /** Short help under the project form. */
  entryHelp: string;
  /** What "Set as default" does, shown on the Versions tab. */
  defaultHelp: string;
  /** Text for the release column when the remote list has no label. */
  source?: string;
  /** Label of the project command field. */
  entryLabel: string;
  /** The project command may be empty (PHP: no router script). */
  entryOptional?: boolean;
  /** Version parts that make a release line for the "Major versions" toggle: 1 = 22.x, 2 = 8.3.x. */
  lineParts: 1 | 2;
  /** Label of the project's version field (default: "<name> version"). */
  versionLabel?: string;
};

export const RUNTIME_INFO: Record<Runtime, RuntimeInfo> = {
  Php: {
    name: "PHP",
    defaultPort: 8000,
    entryPlaceholder: "optional, e.g. server.php or public/index.php",
    entryHelp: "Served with PHP's built-in web server from the project folder.",
    defaultHelp: "The default version is added to your user PATH, so php works in any new terminal.",
    entryLabel: "Router script",
    entryOptional: true,
    lineParts: 2,
  },
  Node: {
    name: "Node.js",
    defaultPort: 3000,
    entryPlaceholder: "server.js  or  npm run dev",
    entryHelp: "PORT and HOST are passed to the process as environment variables.",
    defaultHelp: "The default version is added to your user PATH, so node and npm work in any new terminal.",
    entryLabel: "Script or command",
    lineParts: 1,
  },
  Java: {
    name: "Java",
    defaultPort: 8080,
    entryPlaceholder: "app.jar  or  mvnw spring-boot:run",
    entryHelp: "PORT, SERVER_PORT (Spring Boot) and JAVA_HOME are passed to the process.",
    defaultHelp:
      "The default JDK is added to your user PATH and set as JAVA_HOME, so java, Maven and Gradle use it in any new terminal.",
    source: "Eclipse Temurin",
    entryLabel: "Script or command",
    lineParts: 1,
  },
  Python: {
    name: "Python",
    defaultPort: 5000,
    entryPlaceholder: "app.py  or  flask run  or  uvicorn main:app",
    entryHelp: "PORT and HOST are passed to the process as environment variables.",
    defaultHelp:
      "The default version and its Scripts folder are added to your user PATH, so python, pip and installed tools work in any new terminal.",
    entryLabel: "Script or command",
    lineParts: 2,
  },
  Kotlin: {
    name: "Kotlin",
    defaultPort: 8080,
    entryPlaceholder: "gradlew run  or  app.jar  or  script.main.kts",
    entryHelp: "Runs with your default JDK (JAVA_HOME). PORT and SERVER_PORT are passed to the process.",
    defaultHelp:
      "The default version is added to your user PATH, so kotlinc and kotlin work in any new terminal. Kotlin runs on your default JDK.",
    source: "JetBrains",
    entryLabel: "Script or command",
    lineParts: 2,
  },
  Gradle: {
    name: "Gradle",
    defaultPort: 8080,
    entryPlaceholder: "bootRun  or  run",
    entryHelp:
      "The task runs with the project's gradlew when it has one, otherwise with the selected Gradle. Runs on your default JDK; PORT and SERVER_PORT are passed.",
    defaultHelp:
      "The default version is added to your user PATH, so gradle works in any new terminal. Gradle runs on your default JDK (Gradle 9 needs JDK 17 or newer).",
    source: "Gradle",
    entryLabel: "Task",
    lineParts: 1,
  },
  Flutter: {
    name: "Flutter",
    defaultPort: 8090,
    entryPlaceholder: "empty for the web app  or  run -d windows",
    entryHelp:
      "Runs flutter with that command in the project folder. Empty serves the web app on the port (open it in a browser). Uses your default JDK and Essenv's Android SDK.",
    defaultHelp:
      "The default version is added to your user PATH, so flutter and dart work in any new terminal. Flutter is told to use your default JDK.",
    source: "Google",
    entryLabel: "Flutter command",
    entryOptional: true,
    lineParts: 2,
  },
  Nginx: {
    name: "Nginx",
    defaultPort: 80,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp:
      "Nginx starts with the default version (else the newest installed one). Its config, logs and sites stay in Essenv's servers\\nginx folder when you change the version.",
    source: "nginx.org",
    entryLabel: "",
    lineParts: 2,
  },
  Apache: {
    name: "Apache",
    defaultPort: 80,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp:
      "Apache starts with the default version (else the newest installed one). Its httpd.conf, logs and sites stay in Essenv's servers\\apache folder when you change the version. Apache Lounge keeps only the newest build online.",
    source: "Apache Lounge",
    entryLabel: "",
    lineParts: 2,
  },
  FrankenPHP: {
    name: "FrankenPHP",
    defaultPort: 80,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp:
      "FrankenPHP starts with the default version (else the newest installed one). Each version brings its own PHP. Its Caddyfile, php.ini, logs and sites stay in Essenv's servers\\frankenphp folder when you change the version.",
    source: "GitHub",
    entryLabel: "",
    lineParts: 2,
  },
  OpenLiteSpeed: {
    name: "OpenLiteSpeed",
    defaultPort: 80,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp: "OpenLiteSpeed runs in Essenv's own WSL distribution; it is installed and updated on its Distribution tab.",
    source: "LiteSpeed",
    entryLabel: "",
    lineParts: 2,
  },
  Meilisearch: {
    name: "Meilisearch",
    defaultPort: 7700,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp:
      "Meilisearch starts with the default version (else the newest installed one). Each version is one exe from Meilisearch's GitHub releases. Its config.toml, data, dumps and log stay in Essenv's servers\\meilisearch folder: a newer version upgrades the data, an older one cannot open it.",
    source: "GitHub",
    entryLabel: "",
    lineParts: 2,
  },
  Redis: {
    name: "Redis",
    defaultPort: 6379,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp: "Redis runs in Essenv's own WSL distribution (the official Linux build); it is installed and its version changed on its Distribution tab.",
    source: "packages.redis.io",
    entryLabel: "",
    lineParts: 2,
  },
  RustFS: {
    name: "RustFS",
    defaultPort: 9000,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp:
      "RustFS starts with the default version (else the newest installed one). Each version is one exe from RustFS's GitHub releases. Its rustfs.env, data and logs stay in Essenv's servers\\rustfs folder when you change the version.",
    source: "GitHub",
    entryLabel: "",
    lineParts: 2,
  },
  MinIO: {
    name: "MinIO",
    defaultPort: 9000,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp:
      "MinIO starts with the default version (else the newest installed one). MinIO no longer publishes builds, so Essenv uses Silo, Pigsty's maintained MinIO builds from GitHub. Versions are release dates. Its minio.env, data and logs stay in Essenv's servers\\minio folder when you change the version.",
    source: "GitHub (pgsty/silo)",
    entryLabel: "",
    lineParts: 2,
  },
  Typesense: {
    name: "Typesense",
    defaultPort: 8108,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp: "Typesense runs in Essenv's own WSL distribution (the official Linux build); it is installed and its version changed on its Distribution tab.",
    source: "dl.typesense.org",
    entryLabel: "",
    lineParts: 1,
  },
  MariaDB: {
    name: "MariaDB",
    defaultPort: 3306,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp:
      "MariaDB starts with the default version (else the newest installed one). Its databases, my.ini and logs stay in Essenv's servers\\mariadb folder when you change the version; a newer version upgrades the databases, an older one cannot open them.",
    source: "MariaDB",
    entryLabel: "",
    lineParts: 2,
  },
  MySQL: {
    name: "MySQL",
    defaultPort: 3306,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp:
      "MySQL starts with the default version (else the newest installed one). Its databases, my.ini and logs stay in Essenv's servers\\mysql folder when you change the version; a newer version upgrades the databases while starting, an older one cannot open them.",
    source: "MySQL",
    entryLabel: "",
    lineParts: 2,
  },
  PostgreSQL: {
    name: "PostgreSQL",
    defaultPort: 5432,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp:
      "PostgreSQL starts with the default version (else the newest installed one). Its postgresql.conf and logs stay in Essenv's servers\\postgresql folder; each major version has its own data folder (data-19), and an older one can be upgraded into the new one on the Databases tab.",
    source: "EDB",
    entryLabel: "",
    lineParts: 1,
  },
  MongoDB: {
    name: "MongoDB",
    defaultPort: 27017,
    entryPlaceholder: "",
    entryHelp: "",
    defaultHelp:
      "MongoDB starts with the default version (else the newest installed one). Only mongod.exe is downloaded (52 of the zip's 996 MB; the rest is debug symbols), mongosh comes with the first version. Its mongod.cfg and logs stay in Essenv's servers\\mongodb folder; each major version has its own data folder (data-9).",
    source: "MongoDB",
    entryLabel: "",
    lineParts: 2,
  },
  Rust: {
    name: "Rust",
    defaultPort: 8080,
    entryPlaceholder: "run  or  run --release  or  watch -x run",
    entryHelp:
      "Runs cargo with that command in the project folder. PORT and HOST are passed. Default toolchain: the project's rust-toolchain.toml, else rustup's default.",
    defaultHelp: "The default toolchain is set with rustup on the Versions tab.",
    source: "Rust",
    entryLabel: "Cargo command",
    entryOptional: true,
    lineParts: 2,
    versionLabel: "Toolchain",
  },
  Go: {
    name: "Go",
    defaultPort: 8080,
    entryPlaceholder: "go run .  or  go run ./cmd/api  or  air",
    entryHelp:
      "Runs that command in the project folder with the selected Go first on PATH (empty: go run .). PORT and HOST are passed.",
    defaultHelp:
      "The default version and its go install tools are added to your user PATH. Go keeps its module and build caches in Essenv's folder (GOPATH, GOCACHE), and GOTOOLCHAIN=local makes the picked version always run: a project asking for a newer Go says which one to install.",
    source: "go.dev",
    entryLabel: "Command",
    entryOptional: true,
    lineParts: 2,
  },
};

export const defaultVersion = (cfg: Config, rt: Runtime): string | null =>
  ({
    Php: cfg.default_php,
    Node: cfg.default_node,
    Java: cfg.default_java,
    Python: cfg.default_python,
    Kotlin: cfg.default_kotlin,
    Gradle: cfg.default_gradle,
    Go: cfg.default_go,
    Flutter: cfg.default_flutter,
    Nginx: cfg.default_nginx,
    Apache: cfg.default_apache,
    FrankenPHP: cfg.default_frankenphp,
    MariaDB: cfg.default_mariadb,
    MySQL: cfg.default_mysql,
    PostgreSQL: cfg.default_postgresql,
    MongoDB: cfg.default_mongodb,
    Rust: null, // rustup keeps the default toolchain
    OpenLiteSpeed: null, // one install, in its WSL distribution
    Redis: null, // one install, in its WSL distribution
    Typesense: null, // one install, in its WSL distribution
    Meilisearch: cfg.default_meilisearch,
    RustFS: cfg.default_rustfs,
    MinIO: cfg.default_minio,
  })[rt] ?? null;

/** Release line of a version: 1 part "21.0.5+11" -> "21", 2 parts "8.3.12" -> "8.3". */
export const lineOf = (v: string, parts: 1 | 2) => (v.match(/\d+/g) ?? []).slice(0, parts).join(".");

/** Same ordering as the Rust side: version parts padded to 6, then the `+build` number. */
const versionKey = (v: string) => {
  const [version, build = ""] = v.replace(/^v/, "").split("+");
  const nums = (s: string) => (s.match(/\d+/g) ?? []).map(Number);
  const key = nums(version);
  while (key.length < 6) key.push(0);
  return [...key, ...nums(build)];
};

export const compareVersionsDesc = (a: string, b: string) => {
  const ka = versionKey(a);
  const kb = versionKey(b);
  for (let i = 0; i < Math.max(ka.length, kb.length); i++) {
    const d = (kb[i] ?? 0) - (ka[i] ?? 0);
    if (d) return d;
  }
  return 0;
};
