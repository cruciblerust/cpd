"""Tokens per code line for Rust and PHP with one shared approximate tokenizer.

The scanner's own lexer is Rust-only, so a cross-language comparison needs an
instrument that treats both languages alike. This one counts identifiers
(a PHP `$name` as one token, as PHP's own tokenizer does), numbers, string
literals, the common multi-character operators and single punctuation, after
removing comments. Prints LaTeX \\newcommand lines.
"""
import os, re, sys

TOKEN = re.compile(r"""\$?[A-Za-z_]\w*|\d[\w.]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|::|->|=>|==|!=|<=|>=|&&|\|\||\?->|\.\.|\S""")

def measure(root, ext):
    tokens = lines = 0
    for d, _, files in os.walk(root):
        for f in files:
            if not f.endswith(ext):
                continue
            src = open(os.path.join(d, f), encoding="utf-8", errors="replace").read()
            src = re.sub(r"/\*.*?\*/", "", src, flags=re.S)
            for line in src.split("\n"):
                line = re.sub(r"//.*$", "", line).strip()
                if line:
                    lines += 1
                    tokens += len(TOKEN.findall(line))
    return tokens / max(lines, 1)

base = sys.argv[1]
for name, path, ext in [
    ("Framework", "framework/crates", ".rs"),
    ("Admin", "admin/crates", ".rs"),
    ("PhpcpdNext", "phpcpdnext/src", ".php"),
]:
    print("\\newcommand{\\factRegexDensity%s}{%.2f}" % (name, measure(os.path.join(base, path), ext)))
