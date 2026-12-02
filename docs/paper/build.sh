#!/usr/bin/env bash
# Build the whitepaper PDF. Regenerate the numbers first with bench/collect-facts.sh.
set -euo pipefail
cd "$(dirname "$0")"
for _ in 1 2; do
  pdflatex -interaction=nonstopmode -halt-on-error clone-and-orphan-detection-for-laravel-rust.tex > /dev/null
done
rm -f *.aux *.log *.out
echo "built docs/paper/clone-and-orphan-detection-for-laravel-rust.pdf"
