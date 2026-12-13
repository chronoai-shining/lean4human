#!/usr/bin/env bash
set -euo pipefail

# Query the current judge with both fixed Git revisions and their registered inputs.
export PATH="$PWD/.chrono-harness/bin:$PATH"
jq -n --arg base "$1" --arg candidate "$2" \
  '{config: ".chrono-harness/config.json", base: $base, candidate: $candidate, scheduling: true}' |
  chrono-judge-filemap endpoint-tests |
  jq -ce '
    [.findings[] | select(.level == "error")] as $errors |
    if ($errors | length) > 0 then error($errors | tojson) else .reached end |
    if type != "array" then error("missing reached FILEMAP nodes") else . end |
    {web: (index("project:web") != null),
     api: (index("project:api") != null),
     transparency: (index("project:transparency") != null or index("project:transparency-source") != null),
     spec: (index("project:deploy-spec") != null)}
  '
