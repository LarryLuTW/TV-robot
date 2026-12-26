#!/usr/bin/env bash
set -euo pipefail

imports=$(llvm-objdump -p "$1" | grep -i 'DLL Name:')
echo "$imports"
if grep -Eiq 'DLL Name:[[:space:]]*(vcruntime|msvcp[0-9]|concrt|vcomp)' <<< "$imports"; then
  echo "The executable requires the Visual C++ Redistributable." >&2
  exit 1
fi
