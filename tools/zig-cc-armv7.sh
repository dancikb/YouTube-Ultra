#!/bin/sh
# Linker/compiler shim for Linux and macOS: see zigcc.py
exec python3 "$(dirname "$0")/zigcc.py" "$@"
