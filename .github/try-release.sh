#!/usr/bin/env bash
# Unpack the release archive of one system into an empty folder and start the program from it,
# as someone who downloaded it does: its version, a new site, an answer on its health check.
#
#     bash .github/try-release.sh <folder of the archives> <system>
set -euo pipefail

dist="$(cd "$1" && pwd)"
system="$2"
place="$(mktemp -d)"
server=""
finish() {
  if [ -n "$server" ]; then
    kill "$server" 2>/dev/null || true
    wait "$server" 2>/dev/null || true
  fi
  rm -rf "$place"
}
trap finish EXIT

cd "$place"
case "$system" in
  windows-*) unzip -q "$dist"/corlith-*-"$system".zip ;;
  *) tar -xzf "$dist"/corlith-*-"$system".tar.gz ;;
esac
cd corlith-*-"$system"
program=./corlith
if [ -f corlith.exe ]; then program=./corlith.exe; fi

# A port that is not the default one, for a run beside a site.
export CORLITH_HTTP__BIND=127.0.0.1:18741
export CORLITH_APP__BASE_URL=http://127.0.0.1:18741

"$program" --version
"$program" serve >serve.log 2>&1 &
server=$!
for _ in $(seq 60); do
  if "$program" healthcheck >/dev/null 2>&1; then
    "$program" healthcheck
    "$program" doctor
    exit 0
  fi
  kill -0 "$server" 2>/dev/null || break
  sleep 1
done
cat serve.log
echo "The program did not answer."
exit 1
