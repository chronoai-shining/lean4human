# Engineering tools for template maintainers

**English** · [简体中文](USAGE.zh.md)

Run `mise trust` and `mise run harness-setup` from the repository root. The default `pinned` policy uses the committed versions and platform SHA-256 checksums in the [mise recipe](../.config/mise/conf.d/chrono-harness.toml). Clean CI installs the same tools. After a temporary channel override, run the default setup again to restore the committed selection.

## Open the first configuration PR

After setup in a new repository with a single parentless commit, create its first integration worktree from the remote default branch.

```sh
mise exec -- chrono-worktree start --host-root . --config .chrono-harness/worktree.json --kind integration --name first-setup --path ../first-setup
cd ../first-setup
mise trust
mise run harness-setup
```

Commit the generated host configuration in that worktree and open the PR against the repository's default branch. After the first commit gains a successor, worktree creation follows the registered workflow target.

## Update the upstream template

The application upstream for Lean4Human is the dev branch of Chrono App Template. Copier manages the tool choices in `template-answers.yml`. This repository maintains its own [application file registry](FILEMAP.json). [Upstream template](https://github.com/ChronoAIProject/chrono-app-template)

For a template update, start an integration branch from the latest application `dev` and run the following in that branch. Review changes against the application’s repository binding, required `check`, translations and npm/Cargo dependency updates. Run the setup below and land the PR with a merge commit so the next update can reuse the shared Git history.

```sh
git fetch --no-tags https://github.com/ChronoAIProject/chrono-app-template.git dev
git merge --no-ff FETCH_HEAD
mise run harness-setup
```

## Save tool versions

After initial setup, update a clean checkout with Copier. This example selects preview releases for the repository, the latest stable `chrono-pr` and exactly `v0.1.0` of `chrono-diagnostics`.

```sh
uvx --from copier==9.19.1 copier update --defaults --vcs-ref :current: \
  --answers-file .chrono-harness/template-answers.yml \
  -d tool_install_channels=preview \
  -d 'tool_versions={"chrono-pr":"stable","chrono-diagnostics":"v0.1.0"}'
mise run harness-setup
```

Commit the updated answers and generated files together. Clean CI uses the same installer and channel selection. Keys in `tool_versions` are executable names. Values can be `stable`, `preview` or an exact tag. The repository-wide `tool_install_channels` also accepts `pinned` to use the fixed recipe. [Pinned tool configuration](../.config/mise/conf.d/chrono-harness.toml)

Set `CHRONO_TOOL_CHANNEL=preview` for a single `mise run harness-setup` to temporarily select previews for all selected organization tools. The next normal run uses the saved channels. This override also accepts `stable` or an exact tag available for every selected tool. Inspect installed versions with `mise current`. To disable a tool, set e.g. `disable_tools = ["http:chrono-cache"]` in the mise `[settings]` and rerun setup.

Initial setup uses Git, mise and system commands. It reads the GitHub repository and default branch from origin and runs `prepare-template` with the verified `chrono-host-bootstrap`. With that tool disabled, setup temporarily installs a copy from the pinned recipe, verifies it and removes it after use.

## Work in this repository

The checkout adopts all upstream rules by default. Use `.chrono-harness/rules.json` to select rule IDs. The repository uses Simplified Chinese as its default working language. [Default working instructions](../CLAUDE.md) · [English edition](../CLAUDE.en.md) · [Application registry](FILEMAP.json)

Use `mise exec -- chrono-pr pr-status --pr NUMBER --head-sha SHA` to query GitHub for a specific candidate. When this repository has other local PR reminders, PR commands include a single line on stderr. No separate lookup is needed.

The origin supplies the repository. The platform event or remote HEAD determines the target branch. Configure required checks and timeouts in `.chrono-harness/pr-policy.json`.

Open a GitHub issue to use the included roadmap. Issue and milestone workflows follow the current repository default branch. A `version` entry in `.chrono-harness/release.json` groups issues by release.

## Retain local check artifacts

Repositories that store original check results in the runner can enable retention after the first setup and host configuration commit. Run the following command at the repository root, rerun `mise run harness-setup` and commit the generated policy.

```sh
uvx --from copier==9.19.1 copier update --defaults --vcs-ref :current: --answers-file .chrono-harness/template-answers.yml -d local_check_retention=true
```

To expire the last successful full check report too, add `-d 'expire_local_check_slots=[".chrono-harness/state/collection/check.json"]'` to the same command and replace the example with the registered report path. The default list is empty. Move results requiring longer retention to durable storage before expiry.

<a id="rust-verus"></a>

## Rust business proofs

The registered check runs `validate.api-rust-contracts` and `validate.deploy-spec-rust-contracts` for the selected production units. Changes to the file map, project registry or check configuration select `validate.rust-contract-inventory` to check all registered Rust production sources and test edges. Run these operations through `mise exec -- chrono-harness check`.

For every Rust business decision, identify the outcomes its caller can observe on success, rejection and boundary inputs. State those outcomes as `ensures` clauses on the production function that makes the decision. For example, the pagination contract requires an empty page and no cursor when the page size is zero. Pass facts obtained from HTTP, the database or external services into the verified decision. Use behavior tests to check how the caller obtains those facts and uses the result.

Bind the production source to its proof root and test plan in `.chrono-harness/FILEMAP.json`. Register the Verus operation with `--no-cheating` and `--no-external-by-default` in `.chrono-harness/projects.json` and schedule it in the production project or script’s test plan. Reuse an existing operation when its proof root covers the function. Run `mise exec -- chrono-harness check` on the committed candidate. Report each changed production function, the business outcome it guarantees, its verification operation and the observed passing result.

For `missing a production Verus ensures contract`, open the reported file, line and function. Use `#[cfg_attr(verus_keep_ghost, verus_spec(...))]` on the production function or write native `ensures` clauses inside `verus! { ... }`. For `register the production source`, check the links between that function’s source, proof root, Verus operation and test plan.

For a function limited to external calls, protocol conversion or framework forwarding, place `// verus-boundary <sha256> <reason>` beside the declaration. Use the digest from the function’s CI diagnostic and name the external operation or verified decision it calls. For example, the annotation on `Store::threads` describes creation of the discussion indexes through the MongoDB driver. When the function changes, review its business decisions and behavior tests before updating the digest.

List handlers pass ordered rows and a page size to `api/src/pagination.rs`. The registered `verify.pagination` action proves that the function keeps the prefix of that size and returns its last index when the prefix is nonempty and more rows exist. A zero page size yields an empty page and no cursor. Threads and comments use a page size of 20 and read the ID at the returned index. The API behavior tests cover MongoDB ordering and HTTP responses.

Service account grants use the registered `verify.proxy-condition` operation and the production functions in `api/src/permissions/decision.rs`. The proof covers the personal administrator decision, candidate and revision requirements, and an update to one account list entry. It assumes the site has authenticated the NyxID signature, replay check and delegated responses, looked up the same action and subject in its policy, and applied a MongoDB revision check when persisting. The HTTP tests exercise those boundaries.

## Dependency updates

Dependabot checks GitHub Actions, npm packages in `/web` and Cargo dependencies in `/api` on weekdays against `dev`. npm updates have a three-day cooldown except for the Assistant SDK. Copier generates the [scan configuration](../.github/dependabot.yml) from the saved answers.

This repository enables both `dependabot_auto_merge` and `dependabot_compatible_only`. Keep `check` required on `dev` before enabling GitHub's **Allow auto-merge**. The [workflow](../.github/workflows/dependabot-auto-merge.yml) requests a merge only for one verified direct npm or Cargo update in a single signed Dependabot commit from this repository. Both versions must be stable and share a nonzero major version. Only manifests and lockfiles in the corresponding directory qualify. GitHub enforces the expected head and branch requirements.

Agents handle Actions, groups, 0.x, major upgrades, maintainer changes and ambiguous updates. Prioritize security fixes. Review the exact commit, release notes, consumers and affected tests. Fix failures and recheck the original case. For external blockers, link an issue with the impact, failure and recovery condition. Verify the landed commit on `dev` and [applicable staging results](../docs/deployment.zh.md). To pause, disable auto-merge and check pending requests. Disabling only `dependabot_compatible_only` broadens eligibility.

**Verifying a bot merge.** A merge made with a workflow token may omit the `push` run. The maintaining agent reads the merge commit from the merged PR and checks that its second parent is the tested head. Find the [Publish Nyx app](../.github/workflows/publish.yml) run for the merge commit. Reuse that run and its receipt. A passing PR check alone does not establish deployment.

When the landing run is missing and deployment is required, follow the [deployment recovery procedure](../docs/deployment.zh.md) on `dev`. Set `candidate` to the full SHA of the current `dev` tip, `base` to the first parent of the upgrade merge and `initial` to false. Use the values of the repository variables `CD_PROJECT`, `CD_APP` and `STAGING_CD_ORG` for `project`, `app` and `org_id` respectively. Although the form allows an empty `org_id`, `dev` requires the staging organization. If the branch has advanced, verify the upgrade is present in the newer revision and check the affected behavior there. Verify `check` and the `staging-verified` receipt.

Run `mise run harness-setup` once and commit the repository and branch settings before changing dependency updates. Copier's `dependabot_updates` accepts native v2 update entries with `package-ecosystem`, `directory` or `directories`, and `schedule`. For a weekly schedule, use `schedule.interval: weekly`. Put the full desired list under the top-level key `dependabot_updates` in a YAML data file, then apply it with the following command.

```sh
uvx --from copier==9.19.1 copier update --defaults --vcs-ref :current: --answers-file .chrono-harness/template-answers.yml --data-file updates.yml
```

Set `dependabot_auto_merge: false` for manual merges or `dependabot_updates: []` to disable scheduled updates. Review and commit `.github/dependabot.yml`, `.github/workflows/dependabot-auto-merge.yml` and the answers file together. GitHub's security updates are managed separately in repository settings.
