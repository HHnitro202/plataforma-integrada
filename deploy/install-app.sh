#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $EUID -eq 0 ]] || { echo 'Run as root (sudo).' >&2; exit 1; }
bin=target/release/platform-web
if [[ ! -x $bin ]]; then bin=target/server/release/platform-web; fi
[[ -x $bin && -d target/site/pkg ]] || { echo 'Run cargo leptos build --release first.' >&2; exit 1; }
[[ -f /etc/platform/runtime.env ]] || { echo 'Create /etc/platform/runtime.env first (see README).' >&2; exit 1; }
credential=/etc/platform/credentials/worker-database-url
[[ -f $credential && ! -L $credential && $(stat -c '%U:%a' "$credential") == root:600 ]] || {
  echo 'Provision a root-owned mode 0600 worker database credential first (see docs/identity-phase22.md).' >&2
  exit 1
}
getent group platform-esocial >/dev/null || groupadd --system platform-esocial
for service_user in platform-web platform-worker; do
  if ! id "$service_user" >/dev/null 2>&1; then
    useradd --system --user-group --no-create-home --shell /usr/sbin/nologin "$service_user"
  fi
done
retained=/var/lib/platform/esocial
if [[ ! -e $retained && ! -L $retained ]]; then
  install -d -o platform-web -g platform-esocial -m 2770 "$retained"
fi
[[ -d $retained && ! -L $retained && $(stat -c '%G:%a' "$retained") == platform-esocial:2770 ]] || {
  echo 'Prepare the retained storage group and mode during a maintenance window (see docs/identity-phase22.md).' >&2
  exit 1
}
# Stop services before replacing binary or assets. Restart only after successful install.
for service in platform-web platform-worker; do
  if systemctl is-active --quiet "$service"; then systemctl stop "$service"; fi
done
install -d -m 0755 /opt/platform
install -m 0755 "$bin" /opt/platform/platform-web
# Dedicated directory, regenerated from the build only.
rm -rf /opt/platform/site
cp -a target/site /opt/platform/site
chmod -R a+rX /opt/platform/site
chown -R root:root /opt/platform/site
install -m 0644 deploy/platform-web.service deploy/platform-worker.service /etc/systemd/system/
chown root:root /etc/platform/runtime.env
chmod 0600 /etc/platform/runtime.env
systemctl daemon-reload
systemctl enable --now platform-web platform-worker
