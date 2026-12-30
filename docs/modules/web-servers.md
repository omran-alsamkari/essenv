# Web servers (Nginx, Apache, FrankenPHP, OpenLiteSpeed)

Sites and what is special about each web server; the shared rules are in `servers.md`. Nginx has no rules of its own.

## Sites

- Sites (`ServerSite` in config.json) are written only into an included file (`essenv-sites.conf`);
  the main config is the user's. A PHP site's version gets a pool of 4 `php-cgi -b` processes
  (`servers::sites`, `PHP_FCGI_MAX_REQUESTS=0`), started and stopped with the server. A site change
  restarts a running server. Suggest `*.localhost` domains (no hosts entry needed).
  The hosts file is read and written through `textfile.rs`: it keeps the encoding it is saved in.

## Apache

- Apache runs as `httpd -d <version folder> -f <Essenv's httpd.conf>` (modules from the version).
  PHP goes through `balancer://<pool>/` (trailing slash needed) with `ProxyFCGISetEnvIf` fixing
  SCRIPT_FILENAME: through a balancer Apache sends `proxy:fcgi://host:port/C:/...`, which php-fpm
  strips but php-cgi does not ("No input file specified").

## FrankenPHP

- FrankenPHP (official Windows zip from GitHub) brings its own thread-safe PHP: no php-cgi pools, PHP
  sites use `php: "bundled"`. It runs `frankenphp run --adapter caddyfile` with `PHPRC` /
  `PHP_INI_SCAN_DIR` pointing to its prefix folder (php.ini there, `conf.d\essenv.ini` sets the
  version's extension_dir), so its PHP never touches the PHP page's versions. The default site is
  `http://:<port>` (any host no site claims). A worker must be a .php file inside the folder the site
  serves. Caddy logs to its file, so `Servers::status` takes an exit reason from the log's last error.

## OpenLiteSpeed

- OpenLiteSpeed has no Windows build: it runs in Essenv's own WSL distribution `Essenv-OpenLiteSpeed`
  (`servers::openlitespeed`), imported from Ubuntu 24.04's official WSL image (sha256 checked) into
  `Essenv\wsl\Essenv-OpenLiteSpeed`, with `wsl.conf` set to no systemd and root. OpenLiteSpeed and
  lsphp 8.4 come from LiteSpeed's apt repository. Its "Distribution" tab replaces Versions (install,
  update, terminal, files, WebAdmin password, remove = unregister the distribution). Files inside are
  reached through `\\wsl$\Essenv-OpenLiteSpeed\...`; site roots on Windows become `/mnt/c/...`.
  Sites are `virtualhost essenv-*` / `listener essenv-*` blocks in httpd_config.conf (the rest is
  the user's). PHP sites use `php: "bundled"` (its lsphp).
