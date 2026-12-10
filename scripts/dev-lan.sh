#!/usr/bin/env bash
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."

: "${PLATFORM_DEV_HOST:?Set PLATFORM_DEV_HOST to the VM IPv4 address or DNS name}"
export PLATFORM_CLIENTS=${PLATFORM_CLIENTS:-${PLATFORM_DEV_CLIENTS:-any}}
export PLATFORM_TRANSPORT=${PLATFORM_TRANSPORT:-https}
case $PLATFORM_TRANSPORT in
    http) port=${PLATFORM_DEV_HTTP_PORT:-8080} ;;
    https) port=${PLATFORM_DEV_HTTPS_PORT:-8443} ;;
    *) echo 'Use PLATFORM_TRANSPORT=http or https with this launcher.' >&2; exit 1 ;;
esac
reload_port=${PLATFORM_DEV_RELOAD_PORT:-8081}
host=${PLATFORM_DEV_HOST,,}

dns_label='[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?'
[[ ${#host} -le 253 && $host =~ ^$dns_label(\.$dns_label)*$ ]] ||
    { echo 'Use an IPv4 address or DNS name for PLATFORM_DEV_HOST.' >&2; exit 1; }
for check_port in "$port" "$reload_port"; do
    [[ $check_port =~ ^[1-9][0-9]{0,4}$ ]] && ((check_port >= 1024 && check_port <= 65535)) ||
        { echo 'Use ports between 1024 and 65535.' >&2; exit 1; }
    if (exec 3<>"/dev/tcp/127.0.0.1/$check_port") 2>/dev/null; then
        echo "Development port $check_port is already in use." >&2
        exit 1
    fi
done
[[ $port != "$reload_port" ]] || { echo 'Use separate application and reload ports.' >&2; exit 1; }
export PLATFORM_AUTH_ORIGIN="$PLATFORM_TRANSPORT://$host:$port"
export PLATFORM_LISTEN_ADDR="0.0.0.0:$port"
export LEPTOS_ENV=DEV
# cargo-leptos derives its reload listener IP from LEPTOS_SITE_ADDR.
export LEPTOS_SITE_ADDR="127.0.0.1:$port" LEPTOS_RELOAD_PORT="$reload_port"
printf '%s\n' "Development URL: $PLATFORM_AUTH_ORIGIN"

run_watch() {
    export PLATFORM_SHUTDOWN_SECONDS=${PLATFORM_SHUTDOWN_SECONDS:-15}
    [[ $PLATFORM_SHUTDOWN_SECONDS =~ ^[1-9][0-9]{0,2}$ ]] &&
        ((PLATFORM_SHUTDOWN_SECONDS <= 120)) ||
        { echo 'Use a shutdown deadline between 1 and 120 seconds.' >&2; exit 1; }

    # Keep watcher, build children, and server in their own session so any
    # process groups created by cargo-leptos remain under the same deadline.
    set +m
    setsid cargo leptos watch --graceful-shutdown-timeout-secs "$((PLATFORM_SHUTDOWN_SECONDS + 1))" &
    local watcher=$!

    stop_watch() {
        trap '' INT TERM
        pkill -TERM -s "$watcher" 2>/dev/null || kill -TERM "$watcher" 2>/dev/null || true
        local deadline=$((SECONDS + PLATFORM_SHUTDOWN_SECONDS + 2))
        while pgrep -s "$watcher" >/dev/null && ((SECONDS < deadline)); do
            sleep 0.1
        done
        if pgrep -s "$watcher" >/dev/null; then
            echo 'Development watcher reached its shutdown deadline; stopping the remaining processes.'
            pkill -KILL -s "$watcher" 2>/dev/null || true
        fi
        wait "$watcher" 2>/dev/null || true
    }

    trap 'stop_watch; exit 0' INT TERM
    local result=0
    wait "$watcher" || result=$?
    if pgrep -s "$watcher" >/dev/null; then
        stop_watch
    fi
    trap - INT TERM
    return "$result"
}

if [[ $PLATFORM_TRANSPORT == http ]]; then
    run_watch
    exit
fi
if [[ $host =~ ^[0-9.]+$ ]]; then
    san="IP:$host"
    verify=(-verify_ip "$host")
else
    san="DNS:$host"
    verify=(-verify_hostname "$host")
fi
command -v openssl >/dev/null || { echo 'Install openssl to provision development certificates.' >&2; exit 1; }

state=${PLATFORM_DEV_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/platform-lan}
mkdir -p -m 700 -- "$state"
[[ ! -L $state && -O $state && $(stat -c '%a' "$state") == 700 ]] ||
    { echo 'Use an owned, mode 0700 development state directory.' >&2; exit 1; }
state=$(realpath -- "$state")
pki="$state/native-pki"
mkdir -p -m 700 -- "$pki"
[[ ! -L $pki && -O $pki && $(stat -c '%a' "$pki") == 700 ]] ||
    { echo 'Use an owned, mode 0700 development certificate directory.' >&2; exit 1; }

(
    flock -x 9
    scratch=$(mktemp -d "$pki/.provision.XXXXXX")
    trap 'rm -rf -- "$scratch"' EXIT
    if [[ ! -e $pki/ca.crt && ! -e $pki/ca.key ]]; then
        openssl req -quiet -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 \
            -noenc -days 1825 -sha256 -subj '/CN=Platform Development CA' \
            -addext 'basicConstraints=critical,CA:TRUE,pathlen:0' \
            -addext 'keyUsage=critical,keyCertSign,cRLSign' \
            -keyout "$scratch/ca.key" -out "$scratch/ca.crt"
        mv -- "$scratch/ca.key" "$scratch/ca.crt" "$pki/"
    fi
    [[ -f $pki/ca.crt && -f $pki/ca.key && ! -L $pki/ca.key && $(stat -c '%a' "$pki/ca.key") == 600 ]] ||
        { echo 'The development CA is incomplete or its key is not private. Restore it or select a fresh PLATFORM_DEV_STATE_DIR.' >&2; exit 1; }
    if [[ ! -f $pki/server.key || -L $pki/server.key || $(stat -c '%a' "$pki/server.key") != 600 ]] ||
        ! openssl verify -purpose sslserver "${verify[@]}" -CAfile "$pki/ca.crt" "$pki/server.crt" >/dev/null 2>&1 ||
        ! openssl x509 -checkend 604800 -noout -in "$pki/server.crt" >/dev/null ||
        ! cmp -s <(openssl x509 -in "$pki/server.crt" -pubkey -noout) <(openssl pkey -in "$pki/server.key" -pubout); then
        openssl req -quiet -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 \
            -noenc -subj '/CN=Platform Development' -keyout "$scratch/server.key" -out "$scratch/server.csr"
        printf 'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=%s\n' "$san" > "$scratch/server.ext"
        openssl x509 -req -sha256 -days 90 -in "$scratch/server.csr" -CA "$pki/ca.crt" \
            -CAkey "$pki/ca.key" -extfile "$scratch/server.ext" -out "$scratch/server.crt"
        openssl verify -purpose sslserver "${verify[@]}" -CAfile "$pki/ca.crt" "$scratch/server.crt"
        mv -- "$scratch/server.key" "$scratch/server.crt" "$pki/"
    fi
) 9>"$pki/provision.lock"

export PLATFORM_TLS_CERT="$pki/server.crt" PLATFORM_TLS_KEY="$pki/server.key"
printf '%s\n' "Windows trust certificate: $pki/ca.crt"
run_watch
