#!/usr/bin/env bash
# Frees disk space on a CI runner: the tests are some two hundred programs with everything they
# use linked in. Removes toolchains that come with the runner and that nothing here uses.
set -euo pipefail
sudo rm -rf /usr/local/lib/android /usr/share/dotnet /opt/ghc /usr/local/.ghcup \
  /usr/share/swift /opt/hostedtoolcache/CodeQL
df -h /
