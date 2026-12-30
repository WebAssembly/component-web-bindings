#!/bin/bash
set -euo pipefail

OUT=crates/webidl-wit/src/MDN_DOCS.json
URL=https://developer.mozilla.org/en-US/metadata.json

cd "$(dirname "$0")"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

curl -sSfL "$URL" -o "$tmp/metadata.json"

jq --sort-keys '
  # JS builtins that are part of our output.
  def builtin: test("^(Object|Error|Promise|ArrayBuffer|DataView|TypedArray|Uint8ClampedArray|(Big)?(Int|Uint|Float)[0-9]+Array)(/|$)");

  # Converts an MDN path to a WebIDL-style name, or null if not relevant.
  def key:
    if startswith("Web/API/") then
      ltrimstr("Web/API/")
    elif startswith("WebAssembly/Reference/JavaScript_interface/") then
      ltrimstr("WebAssembly/Reference/JavaScript_interface/")
      | if test("^[^/]+_static$") then "WebAssembly/" + . else . end
    elif startswith("Web/JavaScript/Reference/Global_Objects/") then
      ltrimstr("Web/JavaScript/Reference/Global_Objects/")
      | if builtin then . else null end
    else
      null
    end;

  # Summaries are plain text, so `<canvas>` would be treated as actual HTML when
  # rendered as Markdown.
  def escape_tags: gsub("(?<tag></?[A-Za-z][^<>]*>)"; "`\(.tag)`");

  {
    commit: (max_by(.modified).source.last_commit_url | sub(".*/commit/"; "")),
    pages: (
      map(
        select(.pageType != "guide" and .pageType != "web-api-overview")
        | (.mdn_url | ltrimstr("/en-US/docs/")) as $path
        | ($path | key) as $key
        | select($key != null)
        | { key: $key, value: { path: $path, summary: (.summary | escape_tags) } }
      )
      | (group_by(.key) | map(select(length > 1) | .[0].key)) as $dupes
      | if $dupes != [] then error("multiple pages for \($dupes)") else . end
      | from_entries
    )
  }
' "$tmp/metadata.json" > "$tmp/out.json"

mv "$tmp/out.json" "$OUT"

echo "Downloaded to $OUT"
