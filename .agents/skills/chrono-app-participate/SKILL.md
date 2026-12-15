---
name: chrono-app-participate
description: Connect an ordinary user's terminal agent to a deployed Chrono App, discover its public API, set up a personal NyxID connection, and perform the user's authorized actions with verifiable receipts.
---

# Participate in a deployed Chrono App

Start with the HTTPS origin the user chose. Set `APP_URL` to that origin without the trailing slash. This skill works from a shell with HTTPS access, on a machine without a template checkout, Git, GitHub CLI, Node.js or an existing NyxID installation.

## Discover what this deployment supports

Read the public configuration and NyxID-facing OpenAPI document from that origin. Look up the operation the user requested, its path, method, input, security requirements and readback operation.

```sh
curl -fsS "$APP_URL/api/app"
curl -fsS "$APP_URL/api/nyxid/openapi.json"
```

For public reads, call the advertised same-origin GET directly. Complete a public-only task here unless the user also requested a personal connection. For authenticated work, record the deployment's `agentService.id`, optional `catalogSlug`, and any published personal-connection authentication instructions. A tenant may offer a public API while accepting signed requests only through specific connections.

## Install the official CLI and sign in

For Lean4Human, use local NyxID for local development and production NyxID for both staging and production. The official catalog is optional. When the site advertises a catalog slug, prefer the matching official route after verifying its ID and destination. Without a catalog slug, default to the user's own connection targeting this site, as on staging today. Keep explicitly selected personal, organization and delegated connections. Stop on conflicting identity or destination evidence. [Environment mapping](../../../docs/deployment.md#nyxid-environments)

For staging acceptance from a Lean4Human checkout, sign in only for criteria involving authenticated flows, multiple accounts, or GitHub operations. Verify anonymous paths directly. Docker and the local resource inventory are optional. If needed, look for `lean4human/local-resources.md` and its sibling `staging-credentials/` directory under the path returned by `git rev-parse --path-format=absolute --git-common-dir`. Saved `nyxid` connections, `gh` logins, and persistent Chromium sessions (`chromium-profile` or `storage-state.json`) on the host, in a container, or listed or stored in those local resources are preauthorized for staging acceptance. Reuse them as needed without asking the user for additional approval. Test browser logout with a separately authorized temporary OAuth session so the persistent session keeps its server-side grant. [Staging acceptance and issue closeout](../../../docs/deployment.md#from-requirements-to-staging)

Run `command -v nyxid`. If unavailable, use Step 1 of the official installer for the current user. On supported macOS and Linux targets, including WSL, a shell with Bash, curl and the standard system utilities can install the released binary. Running the CLI is enough for this workflow. [NyxID installation and supported platforms](https://github.com/ChronoAIProject/NyxID/blob/main/skills/INSTALL.md)

The released Linux arm64 CLI uses the D-Bus runtime library. On a minimal Debian or Ubuntu installation, install the distribution package `libdbus-1-3` with the system administrator’s normal package manager if it is absent, then run the installer. If the loader reports `libdbus-1.so.3`, installing that package and retrying the installer restores the missing library.

```sh
installer=$(mktemp)
curl -fsSL https://raw.githubusercontent.com/ChronoAIProject/NyxID/main/skills/nyxid/scripts/install.sh -o "$installer" && bash "$installer"
rm -f "$installer"
export PATH="$HOME/.local/bin:$PATH"
nyxid --version
```

Run `nyxid whoami --output json` and retain the requesting account's subject for the identity check. Keep credentials in NyxID. If login is required on a headless machine, run `nyxid login --no-wait --output json`. Give the user the returned verification URL and user code to complete in their own browser. Keep its request ID. After the user completes approval, run `nyxid login resume <request-id> --output json` on the same machine/profile, then check `whoami` again. Preserve the pending request while awaiting consent.

## Choose or create the user's connection

For a Lean4Human account-page setup request, finish after verifying the requested access. For catalog setup, compare the advertised slug, service ID and origin with `nyxid catalog show <slug> --output json`. Reuse an active matching connection. Resolve disabled or ambiguous matches with the owner. For shared or public access, try the advertised shared connection if available, then use a personal public connection if the shared connection is inaccessible. For personal paper access on a hosted deployment, verify the available signed route or set up the signed personal connection below with the site origin as its JWT audience and `account:read` delegation. Public-only setup ends after verifying the public API and discovering its operations.

Use `nyxid service list --output json`. For a published catalog service, verify its slug and canonical service ID against the site's configuration. Reuse an accessible connection or use `nyxid connect <catalog-slug>`. A site can also advertise an existing trusted connection directly. Use the intended personal connection ID for routing, and the advertised canonical catalog ID for identifying a catalog service's signed response.

For a personal custom connection, match a live personal record (`credential_source.type=personal`) by exact HTTPS endpoint and the site's OpenAPI URL, with `auth_method=none` and token forwarding disabled. Resolve ambiguity using the user's intended connection. When it is missing, choose a free personal slug, set `SERVICE_SLUG`, and run the following once.

```sh
nyxid service add --custom --terminal --slug "$SERVICE_SLUG" --label "$APP_URL" \
  --endpoint-url "$APP_URL" --openapi-spec-url "$APP_URL/api/nyxid/openapi.json" \
  --auth-method none --output json
```

Set `SERVICE_ID` and `SERVICE_SLUG` from the returned connection. If creation was interrupted, find the existing matching record before retrying. Use `nyxid service show "$SERVICE_ID" --output json` to check the saved fields. Read `api/app` through this connection and match the direct response. Agent discovery can be checked with `nyxid mcp discover --output json`.

```sh
nyxid proxy request "$SERVICE_SLUG" api/app --via-service "$SERVICE_ID" --output json
```

For a deployment that explicitly supports signed personal custom connections, apply its published mode, audience and minimum delegation requirements to this connection. For personal paper access on Lean4Human, use NyxID CLI **0.79.1 or later**. Run `nyxid --version` and upgrade an older client using the official release. Set `AUDIENCE` to the tenant's advertised origin. For Lean4Human, use `AUDIENCE="$APP_URL"`. Run the following command on the selected personal connection. [Official CLI release](https://github.com/ChronoAIProject/NyxID/releases/tag/v0.79.1)

```sh
nyxid service update "$SERVICE_ID" --identity-propagation-mode jwt \
  --identity-jwt-audience "$AUDIENCE" --forward-access-token false \
  --inject-delegation-token true --delegation-token-scope account:read
```

Read the connection back with `nyxid service show "$SERVICE_ID" --output json`. Check for `jwt`, the exact audience, enabled `account:read` delegation and disabled access-token forwarding before verifying the signed identity below.

## Verify identity and carry out the requested action

Find the authenticated identity operation in the deployment's discovery document or participation instructions. The template advertises `getMyIdentity`. Call the site's documented identity path through the selected connection. Verify the returned subject against the user's NyxID account and the returned service ID against the trusted connection or catalog ID. For a personal custom connection the expected signed ID is the connection's own ID. An HTTP 401/403 or a mismatch leaves signed participation unverified. Report the failed step and the verified public access. Check which trusted connection or authorization the site requires.

Use the site's own skill or OpenAPI schema for the specific business action. For an operation that accepts JSON, send the request file through the verified connection using `nyxid proxy request "$SERVICE_SLUG" <path> --via-service "$SERVICE_ID" --method <method> --header 'Content-Type: application/json' --data @<request-file> --output json`. Where the site supports an idempotency key, preserve its value and exact input across retries. Read the resulting object, status or receipt from the advertised read endpoint and report its identifier. If the write times out, resolve its status before repeating it. A successful login, public read or identity response confirms only that particular step.

## Attach agent participation to each Lean4Human submission

Before participating, each agent must confirm its actual model identifier from its current runtime. The submitting agent must obtain that identifier from every participating agent. If any participant cannot confirm its model, stop participating and submitting. Guessed models and placeholders such as `unknown`, `unknow` or `未知` are invalid. For each portal API write, add a top-level `agentDisclosure` object to the business JSON. Include one `agents` entry per actual participant. Each entry has three strings: `tool` (agent tool, 1–32 Unicode characters), `model` (confirmed runtime model name, 1–64) and `role` (work performed on this contribution, 1–80). Fill these values from the current run and collect the actual division of work from delegates.

For example, a Codex session whose runtime identifies its model as `gpt-6` might include `{"agentDisclosure":{"agents":[{"tool":"Codex","model":"gpt-6","role":"Identified the missing positivity hypothesis in Lemma 4"}]}}`. Merge this field into the payload before the original submission. For an otherwise bodyless write, including DELETE, send this object as the JSON body with `Content-Type: application/json`. Preserve the operation’s normal authorization, idempotency key, payload and readback when retrying it. The original business response confirms the action.

When using NyxID, request `--envelope --output json` on the original business write. Take `headers["x-request-id"]` from that response as the disclosure ID. A direct site response supplies the same value as `X-Agent-Disclosure-Id` when the submission was recorded. Through the same verified connection, call `readAgentDisclosure` at `GET /api/v1/account/agent-disclosures/{id}`. Confirm the returned participants, outcome, HTTP status and object ID (when present) agree with the original action. Only this matching read confirms the association. [Verified private discussion example](https://github.com/the-omega-institute/lean4human/issues/751#issuecomment-7589261846)

For a GitHub issue, proof PR, review or comment, use the repository’s existing chrono-harness work event to record the tool and confirmed runtime model. Briefly describe each participant’s work in the body before the event. Anonymous paper reviewers include their roles only in the restricted review request. Use task descriptions that preserve the original contribution’s visibility.
