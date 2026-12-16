#!/bin/sh
# Turns NGINX_HSTS_MAX_AGE into the map entry the nginx configuration reads.
#
# NGINX_HSTS_MAX_AGE is the max-age of Strict-Transport-Security in seconds.
# 0 or unset sends no header. Any other value is sent only with responses to
# requests that arrived over HTTPS, which this listener learns from a trusted
# proxy's X-Forwarded-Proto (NGINX_TRUSTED_PROXIES). Read docs/security.md
# before setting it: a browser that saw the header refuses plain HTTP for this
# host name until max-age has passed.
#
# The entrypoint runs this file with "set -e" in effect, so the exit below
# stops the container instead of starting it with a value that was not applied.

set -eu

dir=/etc/nginx/ytmdl
mkdir -p "$dir"
: > "$dir/hsts.map"

value=$(printf '%s' "${NGINX_HSTS_MAX_AGE:-0}" | tr -d ' ')
case "$value" in
    ''|*[!0-9]*)
        echo "19-hsts.sh: NGINX_HSTS_MAX_AGE must be a number of seconds (0 = off), got: ${NGINX_HSTS_MAX_AGE:-}" >&2
        exit 1
        ;;
esac
# Leading zeros are dropped: the shell would read them as octal, and the
# header then reads like the backend's.
value=$(printf '%s' "$value" | sed 's/^0*//')
value=${value:-0}
# Two years at most, like the backend's MUSICDL_HSTS_MAX_AGE. Longer values
# are typos (milliseconds) and could not be taken back in time. The length
# check keeps the shell's arithmetic away from numbers it cannot hold.
if [ "${#value}" -gt 9 ] || [ "$value" -gt 63072000 ]; then
    echo "19-hsts.sh: NGINX_HSTS_MAX_AGE must be at most 63072000 (two years), got: $value" >&2
    exit 1
fi
if [ "$value" -gt 0 ]; then
    echo "https \"max-age=$value\";" > "$dir/hsts.map"
    echo "19-hsts.sh: Strict-Transport-Security max-age=$value for HTTPS requests"
fi
