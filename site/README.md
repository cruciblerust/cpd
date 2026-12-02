# cargo-cpd site

The cargo-cpd home page, adapted from cruciblephp.com. Plain HTML, CSS and JS:
no Jekyll (`.nojekyll`), no build step.

- `index.html`: the page. The demo output is real `cargo cpd` output from the
  Laravel for Rust skeleton with a copied handler, an undeclared listener and
  an unrouted page.
- `changelog.html` renders `changelog.md` in the browser.
- `docs/`: the whitepaper PDF (copy it again after `docs/paper/build.sh`).
- `assets/site.css`, `site.js`, `locale.*`, `changelog.*` are Crucible's,
  with the palette and storage keys changed; `assets/cpd.css` has the
  additions. All languages go through Google Translate (no hand-written
  `es`/`it` spans yet).

Preview: `python3 -m http.server -d site`. Check before publishing:

```sh
cd site
npm install --no-save playwright@1.62.1 && npx playwright install chromium
node scripts/check-site.mjs
```
