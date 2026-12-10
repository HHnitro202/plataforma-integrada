# Authenticated development and application transports

Set `DATABASE_URL` for the restricted `platform_app` login in the worktree’s ignored `.env` or terminal environment. The database requires the identity migrations. Apply and test migrations in a disposable PostgreSQL 17+ database first.

## Direct HTTP on an isolated network

```bash
cd /home/dev/projects/platform-bootstrap-identity-remediation
export PLATFORM_TRANSPORT=http
export PLATFORM_DEV_HOST=192.168.0.163
export PLATFORM_CLIENTS=any
./scripts/dev-lan.sh
```

Open **http://192.168.0.163:8080** and sign in. The launcher needs Cargo, cargo-leptos and the project’s WASM build prerequisites. **Plain HTTP exposes passwords and session traffic to anyone able to intercept the connection.** Use a restricted development network with a test database and separate test credentials. Use HTTPS for payroll work.

Set `PLATFORM_DEV_HTTP_PORT` to change the port. For a direct run without the watcher, the equivalent settings are:

```bash
PLATFORM_TRANSPORT=http LEPTOS_ENV=DEV \
  LEPTOS_SITE_ADDR=0.0.0.0:8080 \
  PLATFORM_AUTH_ORIGIN=http://192.168.0.163:8080 \
  PLATFORM_CLIENTS=192.168.0.0/24 \
  cargo run --locked --bin platform-web --no-default-features --features ssr -- --dev
```

Outside development, direct HTTP also requires `PLATFORM_ALLOW_INSECURE_HTTP=1`. Use it only for explicitly isolated internal testing.

## Direct HTTPS with rustls

```bash
cd /home/dev/projects/platform-bootstrap-identity-remediation
export PLATFORM_TRANSPORT=https
export PLATFORM_DEV_HOST=192.168.0.163
export PLATFORM_CLIENTS=192.168.0.123
./scripts/dev-lan.sh
```

Open **https://192.168.0.163:8443** after trusting the development CA. The launcher uses OpenSSL to provision and reuse certificates. Set `PLATFORM_DEV_HTTPS_PORT` to change the port. For a manual or service startup, set `PLATFORM_TRANSPORT=https`, `PLATFORM_AUTH_ORIGIN` to the exact HTTPS browser origin, and `PLATFORM_TLS_CERT` and `PLATFORM_TLS_KEY` to the PEM chain and key. Choose the bind address with `PLATFORM_LISTEN_ADDR` or `LEPTOS_SITE_ADDR`. Missing or invalid TLS credentials stop startup.

## Client allowlist and hot reload

`PLATFORM_CLIENTS` accepts a space-separated list of IPs and CIDRs. `PLATFORM_DEV_CLIENTS` is accepted as a fallback. Direct modes match the real socket peer. The launcher defaults to `PLATFORM_CLIENTS=any`, which admits every reachable client in direct development mode. Each client still signs in. Use a workstation IP for the narrowest rule and include `127.0.0.1` explicitly if needed. Localhost also requires sign-in for protected pages. Direct network binds outside the launcher require an explicit client setting. Outside development, use an IP or CIDR allowlist. A direct loopback bind defaults to local IPs. Restrict the firewall to the intended clients and application port.

Use the URL printed by the launcher even if cargo-leptos logs an internal loopback address. When setting up the watcher manually, keep `LEPTOS_SITE_ADDR` on loopback and set `PLATFORM_LISTEN_ADDR` to the intended application bind on the same port. The launcher sets both automatically. `PLATFORM_DEV_RELOAD_PORT` controls its separate loopback reload port (default 8081). The app relays authenticated, same-origin reload traffic over WS for HTTP and WSS for HTTPS. Ctrl+C stops the watcher and server.

## Trusted reverse proxy

`PLATFORM_TRANSPORT=proxy` is the secure default. The backend listens on loopback and trusts forwarded information only from the configured proxy IP with the configured proof. The proxy terminates HTTPS, overwrites forwarding headers, and forwards upgrades on `/live_reload` during development. Set `PLATFORM_CLIENTS` to restrict the verified forwarded client IP, or apply your client restrictions at the proxy if this setting is omitted. [Trusted proxy setup and optional example](multi-user-identity.md#local-proxy-example)

## Session cookies

| Mode | Session cookie | CSRF cookie | Entry cookie |
| --- | --- | --- | --- |
| Direct HTTP | `platform-dev-session` | `platform-dev-csrf` | `platform-dev-entry` |
| Direct HTTPS and trusted proxy | `__Host-platform` | `__Host-platform-csrf` | `__Host-platform-entry` |

HTTPS and proxy cookies use `Secure`. The session and entry cookies use `HttpOnly` in all modes. The session cookie uses SameSite Lax, while the CSRF and entry cookies use SameSite Strict. Browser mutations still require the configured Origin and their existing independent CSRF checks. Sessions retain the same expiry, rotation and revocation behavior. HTTP-issued tokens cannot be reused as HTTPS sessions. Changing between HTTP and HTTPS requires signing in again.

## Trust the development CA on Windows

The launcher prints the path to the public CA. The default is `~/.local/state/platform-lan/native-pki/ca.crt`. Set `PLATFORM_DEV_STATE_DIR` to use a different private directory. The launcher reuses the CA and valid server certificate across restarts. The leaf certificate includes the configured IP or DNS name in its SAN and is renewed when needed. Keep the private keys on the VM.

On the VM, obtain the public CA fingerprint.

```bash
sha256sum ~/.local/state/platform-lan/native-pki/ca.crt
```

Run in Windows PowerShell and compare the hash with the VM's output before importing.

```powershell
scp dev@192.168.0.163:.local/state/platform-lan/native-pki/ca.crt "$env:TEMP\platform-dev-ca.crt"
Get-FileHash "$env:TEMP\platform-dev-ca.crt" -Algorithm SHA256
Import-Certificate -FilePath "$env:TEMP\platform-dev-ca.crt" -CertStoreLocation Cert:\CurrentUser\Root
```

Restart the browser if needed. Remove this development CA from the Windows trust store when you stop using it. Keep certificate validation enabled. A changed VM address requires relaunching with the new address so the certificate matches the new URL.

## Administrator enrollment and recovery

An installation without an administrator can create the username `admin` as part of the owner migration command. Run the following in Bash with the owner connection in `DATABASE_URL` and type a fresh temporary password at the private prompt:

```bash
(
  set +x
  read -rsp "Temporary admin password: " PLATFORM_ADMIN_BOOTSTRAP_INPUT
  echo
  printf '%s\n' "$PLATFORM_ADMIN_BOOTSTRAP_INPUT" |
    cargo run --locked --bin platform-web --no-default-features --features ssr -- --migrate --bootstrap-admin
)
```

Sign in as `admin` over HTTPS and replace the temporary password before using the platform. Rerunning the bootstrap leaves existing administrators and passwords intact. Restore the runtime account configuration before starting the web server. Use usernames for new accounts. Existing login names remain usable. Administrators can issue a one-time password reset code from **Administração de usuários**.

From a private interactive terminal on the VM, use the application runtime database configuration to run:

```bash
cd /home/dev/projects/platform-bootstrap-identity-remediation
cargo run --locked --bin platform-web --no-default-features --features ssr -- --provision-admin meu.usuario
```

Open **Ativar conta** (`/ativar-conta`), use the single-use enrollment code and set a strong passphrase. Sign in at `/entrar`. Use **Administração → Acesso às empresas** to assign **Operador** or **Leitor**. Since migration 0017, these explicit company assignments also govern an administrator’s access to payroll.

For authorized account recovery, run:

```bash
cargo run --locked --bin platform-web --no-default-features --features ssr -- --recover-admin meu.usuario
```

The command revokes existing sessions and produces a new single-use code. Keep enrollment and recovery codes out of shell transcripts and service logs.

## Administration panel

Apply migration 0016 as the database owner before launching this build. Open **Visão geral → Administração** with an administrator account. The panel shows active and idle sessions, recent login activity and security events. **Usuários e permissões** creates username-based accounts and can assign an initial company role or the platform administrator role before issuing the existing one-time activation code.

**Sessões** shows the last verified client IP, time since sign-in and time since last activity. A session is listed as idle after five minutes of inactivity. Revoking another session still requires a recent administrator sign-in. **Auditoria** filters security events, including rejected credentials, invalid activation codes, denied requests and rate-limit events. Older rows can have no recorded IP. IPs come from the verified request transport, and audits store an account reference only when the account is known. Passwords and tokens stay out of event details. Rate-limit entries are grouped per client address and action per minute.

## Optional import processor

The web app can run with only `DATABASE_URL`. Login, registry access, payroll consultation, downloads and account administration remain available. The import screen reports that background processing is unavailable when no worker is running.

To run the integrated processor, set `PLATFORM_WORKER_DATABASE_URL` in the ignored worktree `.env` with the separate `platform_worker` database login.

```dotenv
PLATFORM_WORKER_DATABASE_URL=postgresql://platform_worker:REPLACE_PASSWORD@REPLACE_DB_HOST:5432/platform?sslmode=require
```

The restricted login must have the [dedicated worker grants](../deploy/db-worker-grants.sql) on the same database as the web service. See the [worker setup and publication procedure](identity-phase22.md). Restart with `./scripts/dev-lan.sh` or run the server with `--dev` to start the integrated processor. A separate `--worker` process must use the same database and managed storage directory as the server. Check **Administração → Saúde do sistema** for processor availability. If the processor is online and an import shows **Aguardando revisão e autorização da origem**, follow the publication approval procedure for that import.

### Stopping the server

Use Ctrl+C in the terminal running the launcher. The application also handles SIGTERM. It closes the listener and the development reload connection, stops claiming imports and drains work already in progress. `PLATFORM_SHUTDOWN_SECONDS` sets the application deadline in seconds (default 15, permitted range 1–120). An interrupted import remains subject to the existing retry, reconciliation and publication rules. Use the launcher for development. It runs `cargo leptos watch` in its own session, forwards the stop to the watcher and server, and cleans up children that are still running after the deadline. This covers a cargo-leptos 0.3.12 hang reproduced with a connected reload WebSocket.
