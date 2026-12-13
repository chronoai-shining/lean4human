# Lean4Human Brand Audit, Strategy & Narrative Blueprint

**English** · [简体中文](brand-audit-and-strategy.zh.md)

This report applies the open-source [Brand-building-skills](https://github.com/arnabbagxd/Brand-building-skills) methodology (`brand-audit`, `brand-strategy`, `brand-story`, `brand-positioning`, `brand-messaging`, `brand-manifesto`, `brand-identity`) together with the three-question copywriting gate (picturable, falsifiable, competitor swap test) from [copywriting](https://github.com/coreyhaines31/marketingskills/blob/main/skills/copywriting/SKILL.md). Every finding is grounded in the current `the-omega-institute/lean4human` trunk (`9f4d51d`), live production catalog data (`lean4human.org`), and the upstream topic template (`the-omega-institute/lean4human-prover-template`).

---

## 01 — Brand Health Scorecard

| Dimension | Score | Status | Core Diagnosis |
| --- | :---: | :---: | --- |
| Positioning Clarity | **2.0 / 5** | 🔴 Needs work | The homepage headline ("Problem atlas") and intro ("Find a Lean statement to prove or disprove.") read like a generic exercise index; within five seconds a visitor cannot tell that Lean4Human is an open discovery frontier with permanent discoverer inscription. |
| Visual Identity Consistency | **2.0 / 5** | 🔴 Needs work | Uses the default `nyx` purple template preset (`#5a2af1`) with no downstream brand layer in `web/src/theme.css`; `web/index.html` retains a stale light `theme-color: #f7f6f1` on a dark site and lacks a favicon and meta/OG descriptions; the trefoil illustration is decorative and disconnected from mathematical discovery or inscription. |
| Messaging Consistency | **2.0 / 5** | 🔴 Needs work | The platform's defining promise—that the first verified proof or disproof merged to `main` permanently inscribes its discoverer's GitHub identity and grants topic maintainership—is buried inside step 3 of `/contribute` and deep spec prose, absent from the homepage, catalog rows, account center, and upstream topic repository READMEs. |
| Voice & Tone | **2.5 / 5** | 🟡 Developing | Scientifically honest and precise (a genuine asset worth keeping), but bureaucratic and flat, lacking narrative stakes or recognition of the people who settle propositions. |
| Audience Alignment | **2.5 / 5** | 🟡 Developing | Written from an internal maintainer's lens ("Awaiting Lean verification", muted gray `PR submitted by @loning` buried in the sidebar) rather than speaking to mathematicians, formalizers, AI-prover engineers, and readers seeking verifiable discovery provenance. |
| Competitive Differentiation | **2.0 / 5** | 🔴 Needs work | Lean4Human's real moat—one permanently numbered repository per frozen Lean target, offline kernel verification, permanent first-verifier inscription with topic maintainership, and strict separation of literature history from Lean results—remains largely invisible to first-time visitors. |

**Overall Score: 13.0 / 30 (2.17 / 5)** — Trust-grade engineering is already live, while brand narrative, visual identity, and discoverer prominence lag far behind the actual product.

---

## 02 — Brand Strategy & Metaphor Boundary

### Brand Truth

> **Mathematical discovery is prospecting for gold. Every open proposition is an exposed vein; the Lean kernel is an incorruptible assay; and the first person to land a verified proof or disproof has their name permanently inscribed on the proposition's ledger and repository.**

### Where the Metaphor Holds — and Where It Stops

Following `communication.plain-language` and [PRD-problem-context.zh.md](PRD-problem-context.zh.md):

- **Where the metaphor matches (verifiable mechanics):**
  1. **Open veins:** Every published proposition carries a permanent `L4H-` identifier, mathematical source, and dedicated GitHub repository whose `Target.lean` bytes are frozen and publicly readable.
  2. **Incorruptible assay:** Anyone—working solo or with a coding agent—can submit a PR proving `P` or `¬P`. Offline trusted CI checks the exact proposition through Lean's kernel and NanoDa, rejecting `sorry`, new axioms, and target modifications.
  3. **Permanent inscription:** The first verified proof or disproof to settle the proposition binds the discoverer's immutable numeric GitHub ID, commit SHA, PR number, and CI run attempt onto the public ledger and grants topic maintainership on protected `main`.
- **Where the metaphor stops (mathematical honesty boundary):**
  1. **Never conflate "first verified on Lean4Human" with "first proof in history":** When a paper or classic book already holds a written proof, cards and plaques always show literature provenance alongside the Lean4Human first-verifier inscription. Both original authors and formalizers receive honest credit.
  2. **No hype or speculative aesthetics:** No crypto-style gloss or exaggerated claims. The visual and verbal register is archival, monumental, and scholarly—like an engraved bronze plaque in an observatory or mathematical press.

### Core Values

1. **Kernel-Verified Truth:** Neither authority nor popularity settles a claim. Only a verified Lean kernel receipt against frozen bytes moves a proposition from open to proved or disproved.
2. **Permanent Attribution:** Discovery deserves a lasting record. Discoverers are bound by numeric GitHub ID, commit hash, and original CI run so attribution survives renames, reruns, and subsequent PRs.
3. **Honest Provenance:** Literature history and formal verification remain distinct, auditable chains. Copy never outruns evidence.
4. **Open to Humans and Agents:** Solo mathematicians and coding-agent builders compete on the same frozen target, same pull-request workflow, and same offline kernel standard.

### Target Personas

1. **Research Mathematicians & Formalizers** — Want crisp, high-value open questions and unformalized conjectures where a verified proof or counterexample yields permanent, citable credit.
2. **AI-Proving & Coding-Agent Builders** — Need uncontaminated, real-world mathematical targets with copyable agent prompts and independent offline kernel receipts.
3. **Mathematical Readers & Reviewers** — Want to tell in five seconds whether a result resolved an open problem or formalized an existing paper proof, and whose name is inscribed on the verified solution.

---

## 03 — Competitive Positioning

- **vs. Mathlib:** Mathlib builds general reusable foundations; Lean4Human stakes individual frontier propositions in dedicated repositories with permanent first-discoverer inscription.
- **vs. Erdős Problems / paper lists:** Natural-language catalogs lack a machine-checked verdict engine; Lean4Human pairs literature citations with frozen `Target.lean` targets and offline kernel receipts.
- **vs. arXiv / journals:** Peer review takes months and cannot rule out subtle gaps; Lean4Human provides deterministic kernel verification with auditable artifacts.
- **vs. Leaderboard-only competitions:** Points fade; Lean4Human turns every settled proposition into an enduring, shareable monument inscribed with its discoverer's name.

**Positioning Statement:** For mathematicians, formalizers, and AI-assisted provers, **Lean4Human** is the open mathematical discovery ledger where every frozen Lean proposition is an open vein, the Lean kernel assays every claim without bias, and the first verified proof or disproof permanently inscribes its discoverer’s name alongside immutable cryptographic and CI evidence.

---

## 04 — Brand Story, Manifesto & Messaging Architecture

### Messaging Hierarchy

- **Headline (Hero):** `Every open proposition is a vein waiting for a name` (Eyebrow: `LEAN4HUMAN · MATHEMATICAL DISCOVERY LEDGER`)
- **Supporting Statement:** `Mathematical discovery is prospecting for gold. Each proposition is frozen in its own Lean repository; prove P or ¬P under offline kernel verification, and the first accepted solution permanently inscribes your name on the ledger.`
- **Three-Stage Journey:**
  1. **01 · Stake an open vein** — Permanent `L4H-` ID, mathematical provenance, and frozen `Target.lean` repository.
  2. **02 · Pass the Lean assay** — Prove `P` or `¬P` by hand or with a coding agent; offline CI rejects `sorry`, extra axioms, and target edits.
  3. **03 · Inscribe your name** — The first verified solution settles the claim, inscribes your GitHub identity on the ledger, and grants topic maintainership.
- **Live Proof Points (zero fabricated numbers):** Real-time telemetry from `GET /api/v1/problems/overview`, recent first-solution highlights and honest totals from `GET /api/v1/leaderboard`, live anonymous public paper rounds from `GET /api/v1/papers`, and permanent public discoverer profiles at `/{locale}/contributors/{githubId}`.

---

## 06 — Phase 2 Full-Lifecycle Story & Multi-Role Honors Upgrade (2026-12-09 · Roadmap #519)

Grounded in live production telemetry on 2026-12-09 (`879` published propositions, `4` inscribed discoverers, `4` public paper rounds) and a 3-seat independent architecture review, Lean4Human upgrades its narrative from a 3-step single-problem arc to a **4-act full-lifecycle story with real non-linear branches and 4 distinct community roles**:

1. **01 · Chart Papers (Inventory & Public Corrections):** Survey a full paper in source order against Lean4Human and Mathlib. Record new targets, existing-catalog reuses, external library reuses, and direct corollaries honestly without forcing redundant repositories. Any member can post grounded public corrections credited by later rounds.
2. **02 · Blind Review (Randomized Anonymous Verification):** Independent reviewers claim random 2-hour assignments to verify source SHA-256, extracted statements, and exact `Target.lean` bytes. Objections trigger independent second review; supporting reviews on passing selected rounds and confirmed objections that return a round for revision earn private credit while reviewers remain strictly anonymous.
3. **03 · Kernel Assay (Frozen Repository & Offline Verification):** Approved targets freeze into permanent `L4H-` repositories. Humans and coding agents submit `P` or `¬P` pull requests; offline Lean and NanoDa reject `sorry`, extra axioms, and target edits.
4. **04 · Inscribe Names (Honors Hall, Permanent Profiles & Reviewable Governance):** The first verified solution merged to protected `main` binds the discoverer's numeric GitHub ID, commit SHA, PR, and CI run into a permanent public profile (`/{locale}/contributors/{githubId}`) and grants topic maintainership. Subsequent verified proofs remain traceable in proof history and the private personal honors hub (`/{locale}/account`). Literature credit and moderation decisions remain reviewable and appealable.

- **Footer Tagline & Navigation:** `Charted papers · Blind review · Kernel assay · Inscribed names`, linking `Story`, `Problems`, `Papers`, `Leaderboard`, and `GitHub`. See [Community Honors PRD](PRD-community-honors.zh.md) and [Roadmap #519](https://github.com/the-omega-institute/lean4human/issues/519).

### Things Not To Say

- State the claim directly. Avoid formulaic negation followed by a correction and marketing clichés such as "world-class", "revolutionary" and "seamless".
- Never inflate a formalized prior proof into an original mathematical resolution; keep `PRD-problem-context.zh.md` evidence tags front and center.
- Never fabricate statistics or placeholder author handles when attribution is absent.

---

## 05 — Visual Identity System (Archival Obsidian & Engraved Gold)

Lean4Human adds a downstream brand layer in `web/src/theme.css` (after `@layer presets`, preserving `app.config.json` preset support):

- **Ground & Surfaces:** Deep archival obsidian `--bg: #0b0c0f` (synced to `web/index.html` `theme-color`), warm stone `--panel: #13151a`, elevated plaque surface `--panel-raised: #1b1e25`, crisp `--line: #292d38`.
- **Ink:** Warm ivory `--fg: #f5f2eb`, muted stone `--muted: #aca89e`, subtle metadata `--subtle: #87837a`.
- **Engraved Gold Accent:** `--accent: #d4a24c` with dark obsidian `--on-accent: #0b0c0f` (>8.5:1 contrast), bright inscription gold `--text-accent: #e7c278` (>10.5:1 on obsidian), subtle gold plaque tint `--gold-soft`.
- **Semantic Status Harmony (aligned with PR #251):** `--positive: #6cd4a0` (proved), `--danger: #f59384` (disproved), warm gold for open veins and inscribed discoverer badges.
- **Custom BrandMark & Favicon:** Geometric octagonal assay seal containing a stylized turnstile/prism mark (`BrandMark.tsx` & `web/public/favicon.svg`), replacing the generic bookshelf icon.
- **Hero Discovery Inscription Plate:** Replaces the unrelated trefoil illustration with a live-data-backed Discovery Inscription Specimen card displaying the latest verified proposition's `L4H-` ID, verdict, inscribed discoverer `@login`, verified date, and short commit SHA (gracefully falling back to the 3-step Assay Blueprint when no verified discovery is loaded yet).

---

## 07 — Phase 3 Narrative Upgrade: Discovering & Charting the Human Knowledge Graph (2026-12-12 Proposal)

Co-designed with the [Site-Wide Honors Upgrade Master Proposal](PRD-community-honors.zh.md) using `deanpeters/Product-Manager-Skills` (`positioning-workshop`, `problem-framing-canvas`, `storyboard`, `jobs-to-be-done`, `prd-development`, `roadmap-planning`), Phase 3 elevates Lean4Human's overarching story from prospecting isolated veins to **discovering and charting a kernel-verified human mathematical knowledge graph**:

1. **Positioning Evolution (Inheriting Visual Identity Without Churn):** Across three completed public paper rounds (`51` verified items), `46` items weave knowledge edges (`10` local equivalences, `17` external library anchors, `19` logical derivations) while `5` open new problem nodes. Framing the mission around the **Human Knowledge Graph** unites the existing 3D astrolabe (`MathObservatory3D`), the 60-cell Frontier Mosaic (`FrontierMosaic`), and Archival Obsidian & Engraved Gold aesthetics with whole-paper cartography (`#969` `paper-works`)—turning a zero-new-problem paper from an apparent "empty vein" into a first-class monument that adds 14 verified edges to the map.
2. **Core Message House (Zero AI Clichés, Strictly Falsifiable):**
   - **North Star:** *Discover open nodes. Chart the human knowledge graph.*
   - **Home Hero:** Eyebrow `Lean4Human · Verified Knowledge Graph`; Headline `Discover open propositions. Chart a kernel-verified knowledge graph.`
   - **Story Manifesto & Four Acts:** *Islands woven into a graph. Truth settled by the kernel. Every advance recorded.* — **01 Chart Literature into Edges** (`create / local / external / derived`) → **02 Blind Cartographic Verification** (`findings-v1` anonymous 2h review) → **03 Kernel Assay on Open Nodes** (frozen `Target.lean` + offline Lean/NanoDa) → **04 Inscribe Coordinates & Propagate** (permanent node discoverer inscription, follow-up proof history, and upstream work impact propagation).
   - **Footer Tagline:** `Charted works · Blind review · Kernel assay · Inscribed nodes`.
3. **Metaphor Honesty Boundaries:** (a) Charted subset ≠ all human knowledge (`identityConfirmed: false` stays explicitly labeled; zero unverified LLM-hallucinated edges); (b) Lean4Human node settlement ≠ historical first proof (original literature authors always stand alongside site contributors); (c) Four distinct completions (inventory charting, target readiness, first Lean solution, historical priority) keep separate receipts; (d) Zero decorative unreadable force-directed hairballs—every edge exists for 1-click verification (`Work ⇄ 4 Edge Dispositions ⇄ Proposition Node ⇄ Verified PR`); (e) Public graph, strictly `PrivateOnly` blind reviewers.

---

## 08 — Phase 4 Narrative Alignment: Building the Human Knowledge Graph Founded on Wittgenstein's *Logical Space* (2026-12-13 · Roadmap #1122 / #1132)

Paired with [Architecture §8](architecture-brand-story.md#8-human-knowledge-graph-cross-disciplinary-architecture-live-problem-counts-anti-starvation-ranking--story-page-atlas-2026-12-13) and grounded in an empirical census of live `https://lean4human.org` (**4,890** published propositions: **2,049** proved, **964** disproved, **1,877** unproved across **180+** disciplines and **200+** works), this revision locks a clear three-tier narrative hierarchy—keeping **Building the Kernel-Verified Human Knowledge Graph** as the overarching North-Star Vision, grounding cross-disciplinary unity in **Wittgenstein's *Logical Space*** (*Tractatus Logico-Philosophicus*, §§1.13, 4.116, 7), and keeping the Homepage clean and uncluttered:

The [original audit](https://github.com/the-omega-institute/lean4human/issues/1116) counted 4,890 published problems. The [overview](https://lean4human.org/api/v1/problems/overview) showed 4,891 on 2026-12-12 at 16:58 UTC. A claim from any discipline can enter the catalog as a closed Lean `Prop` with explicit assumptions. The original verdicts partition the total into 2,049 proved, 964 disproved and 1,877 unproved. A problem can carry several subjects, so subject totals overlap. The [English list](https://lean4human.org/api/v1/problems/subjects?locale=en) ended at Linear optics after 100 entries even though direct queries returned number theory, quantum information, mathematical physics and statistical mechanics. In the [regression case](../api/tests/community_honors.rs), 192 singleton A–L subjects would crowd out all four. Counting each ready problem once per key before truncation puts those four first with 25, 12, 9 and 8 problems.

1. **North-Star Vision & Philosophical Foundation:** Lean4Human's overarching vision is **discovering open propositions and building the kernel-verified Human Knowledge Graph**. Why can mathematics, quantum physics, statistical mechanics, and every axiomatic science share one graph? Because every intelligible structure has a logic—whatever law or conjecture states its assumptions clearly becomes a node `Target.lean : Prop` in that human knowledge graph where the offline Lean 4 kernel settles `P` or counterexample `¬P`, while ill-posed unverifiable questions remain honestly outside the graph.
2. **Empirical Root-Cause Fix (Ending Alphabetical Truncation & Zero-Count Tag Pollution):** On `lean4human.org`, alphabetical sorting without problem counts previously cut `/api/v1/problems/subjects` off at `linear-optics` (`L`) and hid high-volume `M–Z` pillars—including **`quantum-information`**, **`mathematical-physics`**, **`statistical-mechanics`**, **`number-theory`**, **`probability`**, and **`topology`**—while synthetic zero-count CS seeds outranked real populated fields. Ranking populated tags by real `problemCount` descending restores Mathematics and Quantum/Theoretical Physics to their rightful prominence in catalog filters.
3. **Focused Homepage & Story-Only Cross-Disciplinary Atlas:** To keep the Homepage (`/{locale}/`) clean and high-signal (Hero → Catalog Ledger & 60-cell Human Knowledge Graph Frontier → Agent Quickstart → Four Acts → Open Nodes & Inscribed Discoveries), discipline tag-count pills and `LogicSpectrumAtlas` are omitted from the Homepage. The interactive cross-discipline gallery (`LogicSpectrumAtlas`) lives exclusively on `/{locale}/story`, silently filtering to populated realms (`problemCount > 0`) across **Quantum Physics & Quantum Information**, **Mathematical & Statistical Physics**, **Number Theory**, **Combinatorics, Graph Theory & Algebra**, and **Analysis, Geometry & Information Theory** with clickable live `L4H-` propositions and zero noisy tag-statistics clutter.
