#!/usr/bin/env bash
# Measure the pinned corpora and regenerate docs/paper/facts.tex and thresholds.tsv.
set -euo pipefail
cd "$(dirname "$0")/.."
bash bench/fetch.sh
cargo run --quiet --release --example collect_facts -- bench/corpora > docs/paper/facts.tex
python3 -I bench/density.py bench/corpora >> docs/paper/facts.tex
echo "wrote docs/paper/facts.tex and docs/paper/thresholds.tsv"
