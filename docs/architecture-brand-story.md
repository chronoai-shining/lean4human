# Brand Storytelling & Discoverer Inscription Architecture

**English** · [简体中文](architecture-brand-story.zh.md)

This document pairs with the [Brand Audit, Strategy & Narrative Blueprint](brand-audit-and-strategy.md) to define the end-to-end requirements, backend data contracts, frontend information architecture, upstream template fix, and verification gates for bringing Lean4Human's brand story ("mathematical discovery is prospecting for gold; every verified proof permanently inscribes its discoverer's name") to life across the entire portal.

---

## 1. Objectives & Boundaries

### Objectives

1. **Tell the story within five seconds:** Visitors immediately grasp what Lean4Human stands for—frozen open propositions as public veins, offline Lean kernel verification as an incorruptible assay, and permanent discoverer inscription on the ledger.
2. **Elevate discoverer attribution to first-class prominence:** Surface the first verified prover/disprover (`@login`, verified date, short commit SHA, PR, CI run) on the Homepage Inscription Specimen, Homepage Inscribed Discoveries, Catalog rows, Problem Detail Inscription Plaque, Contribution page, and Account Center.
3. **Ground every claim in live verified receipts:** Zero invented metrics; all homepage telemetry and featured discoveries read directly from trusted MongoDB receipts while strictly preserving the literature-vs-Lean honesty rules in [PRD-problem-context.zh.md](PRD-problem-context.zh.md).
4. **Fix the upstream narrative break:** Update `the-omega-institute/lean4human-prover-template`'s bilingual `README.md` so every newly provisioned topic repository communicates the live first-verifier attribution and topic-maintainer rule (`#133`) and links back to the Lean4Human portal.

### Non-Goals & Concurrency Isolation

- Preserve all Lean verification invariants, frozen `Target.lean` bytes, publication review gates, and GitHub App auto-merge security rules.
- Remain orthogonal to the in-flight leaderboard PR (`#255` / `#252`): introduce dedicated `/en/story` and `/zh/story` routes, `/api/v1/problems/overview`, and an optional backwards-compatible `inscription` field on existing problem responses.
- Preserve PR `#251`'s detail-page voting (`DetailVote`) and seven-category icon taxonomy (`CategoryIcon` / `TagIcon`), harmonizing their colors with the Archival Obsidian & Engraved Gold palette.

---

## 2. System Architecture

```text
+------------------------------------------------------------------------------+
|  Browser SPA (React + TypeScript · Archival Obsidian & Engraved Gold Theme)  |
|                                                                              |
|  Header: [BrandMark Lean4Human] [Home] [Problems] [Story]  [Lang] [Account]  |
|                                                                              |
|  1. Home (/{locale}/)                                                        |
|     - Hero Masthead + Live Inscription Specimen (backed by inscription)      |
|     - Catalog ledger bar (GET /api/v1/problems/overview, 10m materialized view)|
|     - 3-Step Discovery Journey (Stake -> Lean Assay -> Permanent Name)       |
|     - Hot Frontier Veins (/api/v1/problems/hot Actor + Vote)                 |
|     - Inscribed Discoveries Gallery (proved/disproved + @discoverer plaque)  |
|                                                                              |
|  2. Story (/{locale}/story)                                                  |
|     - Manifesto + Metaphor & Honesty Boundary + Trust Chain Diagram          |
|     - Live Inscribed Discoveries Showcase + CTA to Open Veins                |
|                                                                              |
|  3. Catalog, Detail, Contribute & Account                                    |
|     - Catalog Row: Settled rows display compact "@author" inscription badge  |
|     - Detail Header: Discovery Inscription Plaque (settled) or Unclaimed     |
|       Vein callout (unproved) alongside DetailVote                           |
|     - Contribute Page: Clear first-verifier inscription & maintainer rules   |
|     - Account Page: Bind GitHub to claim your inscribed discoveries          |
+--------------------------------------+---------------------------------------+
                                       | Same-origin JSON (/api/v1/...)
                                       v
+------------------------------------------------------------------------------+
|  Rust Axum API (api/src/problems.rs, api/src/proofs.rs, catalog_policy.rs)   |
|                                                                              |
|  - with_accepted_solution() projects _id (UTC verifiedAt), verdict, proofSha, |
|    pullRequestNumber, runId, runAttempt, runUrl, author { githubId, login }  |
|  - GET /api/v1/problems          -> ProblemSummary (+ optional inscription)  |
|  - GET /api/v1/problems/{id}     -> ProblemDetail  (+ optional inscription)  |
|  - GET /api/v1/problems/overview -> catalogSnapshots / overview / published  |
|  - GET /api/v1/problems/tags|subjects -> CatalogTaxonomyBoard (Kameo Actor)  |
|  - GET /api/v1/problems/hot      -> HotProblemsBoard (Kameo Actor + Vote)    |
|  - Verus policies: api/src/catalog_policy.rs & browser_policy.rs             |
+--------------------------------------+---------------------------------------+
                                       | ReadConcern::majority()
                                       v
+------------------------------------------------------------------------------+
|  MongoDB                                                                     |
|  - proofProblems (stage="ready", proofDecision, acceptedSolution, repository) |
|  - proofRecords  (_id -> UTC verifiedAt, verdict, proofSha, PR, run, author) |
|  - catalogSnapshots (_id="overview", published counts and read time)         |
+------------------------------------------------------------------------------+

+------------------------------------------------------------------------------+
|  Upstream: the-omega-institute/lean4human-prover-template (README.md)        |
|  - Documents first-verified-proof inscription & topic-maintainer ownership   |
|  - Links back to Lean4Human portal & aligns brand casing                     |
+------------------------------------------------------------------------------+
```

---

## 3. Root Cause & API Data Contracts

### Root Cause

`proofDecision` supplies the catalog verdict from the deciding CI receipt. The existing `acceptedSolution` projection identifies the first verified proof or disproof to land on protected `main`. Showing the PR author, proof SHA, CI run and receipt timestamp from that same accepted proof links the inscription to the landed solution.

### Backwards-Compatible Extensions

1. **Optional `inscription: Option<ProofInscription>` on `ProblemSummary` and `ProblemDetail`:**
   - Exposed for settled problems with a valid repository URL and a verified `acceptedSolution` receipt. While merge evidence or author identity is pending, the field is omitted and the verification history remains available.
   - Fields: `verdict` (`proved` | `disproved`), `proofSha`, `commitUrl`, `pullRequestNumber`, `pullRequestUrl`, `runId`, `runAttempt`, `runUrl`, `author` (`{ githubId, login } | null`), and `verifiedAt` (UTC RFC3339 derived from `proofRecords._id.timestamp()`).
2. **`GET /api/v1/problems/overview` (`CatalogOverview` materialized view)**
   - Rejects unknown query parameters with HTTP `400 invalid_catalog_query`.
   - Each API replica reads the same published MongoDB document by primary key. The response contains `{ updatedAt, totalProblems, unprovedProblems, provedProblems, disprovedProblems, inscribedDiscoverers }`. A failed refresh preserves the last publication and its original time. The endpoint returns HTTP 503 before the first publication or when the read fails. [Ledger publication and recovery](architecture.md#publishing-the-catalog-ledger)
   - `with_proof_decision()` supplies status counts. `inscribedDiscoverers` deduplicates the GitHub IDs of discoverers whose accepted proofs qualify for public inscriptions and links directly to `/{locale}/leaderboard` from the catalog ledger bar.
3. **Verus Policy Proofs:**
   - `api/src/catalog_policy.rs`: verified pure helpers covering `inscription` exposure eligibility and overview total consistency.
   - `.chrono-harness/verification/browser_policy.rs` & `web/src/browserPolicy.ts`: `inscription_display(settled, has_inscription, has_author) -> Hidden | CommitOnly | Named`.

---

## 4. Upstream Fix (`the-omega-institute/lean4human-prover-template`)

Every generated Lean4Human topic repository concatenates the upstream template's `README.md`. Updating both the English and Simplified Chinese sections of `the-omega-institute/lean4human-prover-template/README.md` via an upstream Issue + PR ensures:
- Consistent `Lean4Human` brand casing;
- Clear explanation of the live first-verifier attribution and topic-maintainer ownership rule (`#133`);
- Direct portal links back to the bilingual Lean4Human catalog.

---

## 5. Roadmap Breakdown & Verification Gates

1. **Sub-issue 1 — Brand Audit, Strategy, Story & Architecture Docs** (`docs/`, `README*.md`, `spec/catalog.*`, `FILEMAP.json`).
2. **Sub-issue 2 — Upstream Prover Template Attribution & Brand Link Fix** (`the-omega-institute/lean4human-prover-template` Issue + PR + CI).
3. **Sub-issue 3 — Discovery Inscription & Ledger Overview API** (`api/src/proofs.rs`, `problems.rs`, `catalog_policy.rs`, OpenAPI, Rust unit + MongoDB integration + Verus verification).
4. **Sub-issue 4 — Brand Visual Identity, Storytelling Homepage, `/story` Page & Site-Wide Inscription UI** (`web/` theme, BrandMark, favicon/index metadata, HomePage, StoryPage, Catalog/Detail/Contribute/Account inscription plaques, bilingual copy, web tests, `verify.browser-policy`, headless browser inspection).
5. **Sub-issue 5 — Integration Landing, Live Rollout Verification & Issue Closure** (full `mise exec -- chrono-harness check`, PR into `dev`, CI green, post-merge verification, check off and close all sub-issues and roadmap issue).

---

## 6. Phase 2 Architecture Evolution: Four-Act Story & Community Honors System (Roadmap #519)

Building on live Paper Inventories (`lean4human/paper-inventories`) and the Dual Proof Leaderboard (`lean4human/proof-contributor-leaderboard`), Phase 2 extends the portal into a unified **four-act discovery narrative + multi-role community honors architecture** with zero new MongoDB truth collections and zero new Verus binaries:

- **Extended `GET /api/v1/leaderboard` (and WS `/live`):** Keeps the 10-minute Kameo `ContributorBoard` actor (`max_time(3s)`, `timeout(8s)`), adding backward-compatible optional fields: `RepresentativeSolution.{titleEn, titleZh, verifiedAt}`, `entries[].representative` (surfacing uncategorized-only discoverers), `recentHighlights` (top 3 globally via `$topN` inside `$group` and single `$facet`), and pre-truncation `totals` checked by Verus `proof_honors_totals_consistent`. Public paper showcases read `GET /api/v1/papers` directly (`credentials: 'omit'`) instead of entering the 10-minute leaderboard cache.
- **New Public Contributor Honors Profile (`GET /api/v1/contributors/{githubId}`):** Public read-only (`ReadConcern::majority()`, `max_time(3s)`), registered in `api/src/catalog.rs` (`getPublicContributorProfile`). Validates canonical positive u64 decimal IDs (`400` invalid, `404` zero accepted first solutions), queries `proofRecords` first via the shared `author.githubId` index, joins `proofProblems` (`ready` + valid `acceptedSolution`), paginates stably by `(verifiedAt DESC, problemId ASC)`, and never touches `githubBindings`, `papers`, `paperCases`, or NyxID fields.
- **New Private Personal Honors Hub (`GET /api/v1/account/honors`):** Strictly **`BrowserSession`-only** (excluded from `/api/nyxid/openapi.json`), `Cache-Control: no-store`. Double-checks GitHub binding via `catalog_policy::contribution_access` (`409 github_binding_changed` on concurrent change; `proofs.linked = false` cleanly when unbound), aggregates paper receipts/credits/limits/standing under `publication_policy::activity_context` and Verus `confirmed_objection_credit`, and derives 8 verifiable milestones with 3-way Verus-verified visibility (`public_named`, `public_pseudonymous`, `private_only`).
- **Frontend Routing & Link Safety:** Keeps `portalPages` unchanged in `web/src/locale.ts`; exports `RoutePage = Page | 'contributor'`, `validGitHubId`, `contributorHref`, `parseContributorId`; enforces `browserPolicy::contributor_link_allowed` so only confirmed first-accepted authors receive links to `/{locale}/contributors/{githubId}` (never non-first provers in `ProofHistory`).
- **Upstream Fix:** Updates `the-omega-institute/lean4human-prover-template/README.md` to replace retired `lean4human-lean4human.apps.nyxid.ai` URLs with `https://lean4human.org` and link to Story, Leaderboard, and Account (landed on `main` at `e03076b6` via [upstream #104](https://github.com/the-omega-institute/lean4human-prover-template/issues/104) and [PR #105](https://github.com/the-omega-institute/lean4human-prover-template/pull/105)).
- **Tracking:** [Roadmap #519](https://github.com/the-omega-institute/lean4human/issues/519) · [#520](https://github.com/the-omega-institute/lean4human/issues/520) · [#521](https://github.com/the-omega-institute/lean4human/issues/521) · [#522](https://github.com/the-omega-institute/lean4human/issues/522) · [#523](https://github.com/the-omega-institute/lean4human/issues/523) · [#524](https://github.com/the-omega-institute/lean4human/issues/524).

---

## 7. Phase 3 Architecture: Knowledge Graph Dual Projections, Interactive Constellation & Actionable Honors (2026-12-12)

Paired with [Brand Strategy §07](brand-audit-and-strategy.md#07--phase-3-narrative-upgrade-discovering--charting-the-human-knowledge-graph-2026-12-12-proposal) and the [Site-Wide Honors Upgrade PRD](PRD-community-honors.zh.md), Phase 3 aligns storage and consistency choices with `chrono-kameo-es` `v0.5.1` (`3aff548`) while introducing zero new truth tables, zero graph-database dependencies, and zero new Verus binaries:

- **Storage & Consistency Boundaries (`chrono-kameo-es` `3aff548` alignment):** Problem first-solutions keep `honorsAcceptedSolutions` (`MongoProjection`) + the 10-minute `ContributorBoard` Kameo actor; public paper rounds and bibliographic works remain strictly live anonymous `ReadConcern::majority()` MongoDB aggregations (`credentials: 'omit'`, never cached in the 10-minute snapshot so withdrawn/moderated rounds disappear immediately).
- **Additive Knowledge Graph & Honors Read Contracts:**
  - `GET /api/v1/papers` & `GET /api/v1/paper-works[/{id}]`: optional `edgeCounts: { create, local, external, derived }` projected directly from embedded `planResults` (zero extra `$lookup` for `external`/`derived`), optional `contributor` pseudonym (when `decisionSlot` exists) and `addressedCommentCount`, plus a bounded `topology` object on `GET /api/v1/paper-works/{id}` returning the latest verified round's directed edges (`create`, `local`, `external`, `derived` with ready problem statuses).
  - `GET /api/v1/problems/{problemId}`: optional `chartedWorks[]` derived in-place from `workSources` and `references` using the canonical `works.rs` work key (`confirmed ? id : id + "." + problemId`) for 1-click upstream work navigation, alongside explicit `first_accepted` vs `verified_followup` badges in verification history.
  - `GET /api/v1/account/honors` (`BrowserSession`-only, `Cache-Control: no-store`): optional `milestones[].evidence` (`HonorEvidenceRef`), `papers.latestEvidence`, and `papers.chartedEdges`—enforcing `has_activity_context` via Verus so restricted rounds never leak unauthorized titles.
- **Interactive Local Knowledge Constellation & Cartography Plaque (`web/src/`):** Deterministic zero-dependency SVG/Canvas astrolabe subgraph (`WorkKnowledgeGraph.tsx`) visualizing directed derivations, external library anchors, local equivalences, and open/settled nodes with full keyboard/screen-reader and `prefers-reduced-motion` support; plus `PaperWorkTrophySubject` (`kind: 'paper_work'`) in `trophyCard.ts` generating 1200×630 Black-Gold Knowledge Graph Cartography PNG plaques and academic citations.
- **Formal Verification:** Reuses `verify.publication` (`publication_policy.rs`), `verify.catalog-policy` (`catalog_policy.rs`), and `verify.browser-policy` (`.chrono-harness/verification/browser_policy.rs`).

**Tracking** [Roadmap #1000](https://github.com/the-omega-institute/lean4human/issues/1000) · [#1001](https://github.com/the-omega-institute/lean4human/issues/1001) · [#1002](https://github.com/the-omega-institute/lean4human/issues/1002) · [#1003](https://github.com/the-omega-institute/lean4human/issues/1003) · [#1004](https://github.com/the-omega-institute/lean4human/issues/1004) · [#1005](https://github.com/the-omega-institute/lean4human/issues/1005)

---

## 8. Human Knowledge Graph Cross-Disciplinary Architecture: Live Problem Counts, Anti-Starvation Ranking & Story-Page Atlas (2026-12-13)

Paired with [Brand Strategy §08](brand-audit-and-strategy.md#08--phase-4-narrative-alignment-building-the-human-knowledge-graph-founded-on-wittgensteins-logical-space-2026-12-13--roadmap-1122--1132) and aligned with `chrono-kameo-es` `v0.5.1` (`3aff548`), this architecture eliminates alphabetical subject truncation and zero-count seed pollution while keeping the Homepage clean and hosting the cross-disciplinary Human Knowledge Graph atlas on `/{locale}/story`:

The [six examples at 3aff548](https://github.com/ChronoAIProject/chrono-kameo-es/tree/3aff54898c949289df2624ac531b21a242eb3276/examples) illustrate the boundaries. As in `order` and `order_cluster`, each API replica rebuilds its own state from MongoDB. Writers acknowledge durable changes and guard backfills by document revision. Concurrent readers see a complete Kameo snapshot. Following `leaderboard` and `tournament`, keep rankings separate from live public work and round reads. As in `realtime`, Redis only signals changes. Startup and each UTC ten-minute refresh read MongoDB even when notifications fail. On refresh failure keep the last good snapshot, which can age beyond ten minutes. Return HTTP 503 until the first successful load. Rebuild after restart or a replica switch. Roll back the reader by restoring the previous deployment while retaining the original records. Follow `bench` by comparing the same dataset, concurrency, payload sizes and P95.

- **Live `problemCount` Aggregation & Verus-Proved Populated-First Ranking (`api/src/problems.rs` & `api/src/catalog_policy.rs`):**
  - `editorial_tag_rows` and `subject_rows` aggregate exact ready-problem counts (`problemCount: u64`) inside the `CatalogTaxonomyBoard` Kameo actor snapshot (zero per-request database I/O), retaining only minimal cold-start primary form seeds (`problemCount: 0` when unused) and removing synthetic zero-count CS subject seeds.
  - Exposes backward-compatible `problemCount` on `TagOption` (`GET /api/v1/problems/tags`). Verus (`verify.catalog-policy`, `--no-cheating`) proves that selected filters rank first, populated tags (`problem_count > 0`) strictly outrank zero-count cold-start seeds and sort by descending `problem_count` within `editorial_category_quota` non-starvation budgets, while the Rust handler for `GET /api/v1/problems/subjects` ranks by descending `problem_count` before its 100-item cap—preventing `M–Z` pillars (`quantum-information`, `mathematical-physics`, `statistical-mechanics`, `number-theory`, `probability`, `topology`) from ever being alphabetically truncated.
- **Expanded Scientific Work-Source Eligibility (`api/src/papers/work_sources.rs` & `api/src/publication_policy/paper_workflow.rs`):**
  - Extends Verus-checked work-bearing `source` tags to cover real production scientific sources (`research-paper`, `arxiv`, `arxiv-preprint`, `research-note`, `doctoral-dissertation`, `doctoral-thesis`, `journal-problem`, `research-dossier`, `research-preregistration`, `monograph`, `axiom-system`, plus backward-compatible specification and `doi:`/`arxiv:`/`rfc:` URL identifiers) with bounded idempotent `workSourcesRule: 3` backfill and zero changes to frozen `publication_manuscript()` SHA-256 bytes.
- **Focused Homepage & Story-Exclusive Human Knowledge Graph Atlas (`web/src/HomePage.tsx`, `web/src/StoryPage.tsx` & `web/src/LogicSpectrumAtlas.tsx`):**
  - `HomePage.tsx` omits Hero tag-statistics pills and omits `LogicSpectrumAtlas`, keeping a clean 5-section Homepage centered on **building the kernel-verified Human Knowledge Graph** with zero `/api/v1/problems/tags` request on initial load.
  - `StoryPage.tsx` (`/{locale}/story`) lazily loads `LogicSpectrumAtlas`, silently filtering to populated scientific realms (`problemCount > 0` across **Quantum Physics & Information**, **Mathematical & Statistical Physics**, **Number Theory**, **Combinatorics, Graphs & Algebra**, and **Analysis, Geometry & Information**) with Lean-4.35-verified `P` / `¬P` / `sorry`-rejected specimens and live fetched `L4H-` propositions from `/api/v1/problems`, without noisy tag-count badges.

**Tracking** [Roadmap #1122](https://github.com/the-omega-institute/lean4human/issues/1122) · [#1116](https://github.com/the-omega-institute/lean4human/issues/1116) · [#1117](https://github.com/the-omega-institute/lean4human/issues/1117) · [#1118](https://github.com/the-omega-institute/lean4human/issues/1118) · [#1119](https://github.com/the-omega-institute/lean4human/issues/1119) · [#1120](https://github.com/the-omega-institute/lean4human/issues/1120) · [#1132](https://github.com/the-omega-institute/lean4human/issues/1132)
