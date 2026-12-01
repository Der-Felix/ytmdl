#!/bin/sh
# Turns NGINX_TRUSTED_PROXIES into the two lists the nginx configuration reads.
#
# Behind your own reverse proxy, this container sees that proxy's address for
# every browser. The backend then counts all sign-in attempts against one
# address, and cannot tell that the browser used HTTPS. Naming the proxy here
# lets nginx take the browser's address and the scheme from the proxy's
# X-Forwarded-For and X-Forwarded-Proto headers. From any other peer those
# headers stay ignored, as before.
#
# NGINX_TRUSTED_PROXIES is a comma-separated list of addresses or CIDR ranges,
# for example "192.168.1.20" or "10.0.0.0/24,fd00::/64". Empty trusts nobody.
#
# The entrypoint runs this file with "set -e" in effect, so the exit below
# stops the container instead of starting it with a list that was not applied.

set -eu

dir=/etc/nginx/ytmdl
mkdir -p "$dir"
: > "$dir/trusted-proxies.realip"
: > "$dir/trusted-proxies.geo"

list=$(printf '%s' "${NGINX_TRUSTED_PROXIES:-}" | tr ',' ' ')
for entry in $list; do
    # Only what an address or range can consist of may reach the configuration.
    case "$entry" in
        *[!0-9a-fA-F:./]*)
            echo "18-trusted-proxies.sh: NGINX_TRUSTED_PROXIES has an entry that is not an address or CIDR range: $entry" >&2
            exit 1
            ;;
    esac
    echo "set_real_ip_from $entry;" >> "$dir/trusted-proxies.realip"
    echo "$entry 1;" >> "$dir/trusted-proxies.geo"
done

if [ -s "$dir/trusted-proxies.geo" ]; then
    echo "18-trusted-proxies.sh: forwarded headers are accepted from: $list"
fi
