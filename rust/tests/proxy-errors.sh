#!/bin/sh
# Exercise the documented proxy with no access to the host network.
set -eu
cd "$(dirname "$0")/../docker"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp proxy-errors/502.html proxy-errors/503.html proxy-errors/504.html proxy-errors/error.css "$work/"
{
  echo 'server { listen 8080;'
  sed -n '/^```nginx$/,/^```$/p' README.md | sed '1d;$d'
  echo "}"
  echo 'server { listen 18080; location / { return 503; } location /down { return 444; } location /slow { return 504; } location /api/ { return 503 "api unavailable"; } }'
} > "$work/default.conf"
docker run --rm --network none -v "$work:/srv/ytmdl-errors:ro" \
  -v "$work/default.conf:/etc/nginx/conf.d/default.conf:ro" \
  --entrypoint sh nginx:stable-alpine -ec '
    nginx -t
    nginx
    check() {
      status=$(curl -sS -o /tmp/body -w "%{http_code}" "http://127.0.0.1:8080$1")
      test "$status" = "$2"
      grep -Fq "$3" /tmp/body
    }
    check /down 502 "HTTP 502"
    check / 503 "HTTP 503"
    check /slow 504 "HTTP 504"
    check /api/test 503 "api unavailable"
    check /_ytmdl_error/error.css 200 ":root"
    check /_ytmdl_error/503.html 404 "404 Not Found"
    echo "Gateway fallbacks and API isolation passed"
  '
