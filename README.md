# Lean4Human

The [original audit](https://github.com/the-omega-institute/lean4human/issues/1116) counted 4,890 published problems. The [overview](https://lean4human.org/api/v1/problems/overview) showed 4,891 on 2026-12-12 at 16:58 UTC. A claim from any discipline can enter the catalog as a closed Lean `Prop` with explicit assumptions.

**English** · [简体中文](README.zh.md)

Lean4Human is dedicated to **discovering open propositions and building the kernel-verified human knowledge graph**—grounded in the philosophical insight that every intelligible structure has a logic, so whatever can be stated clearly can take its place in one unified human knowledge graph and be settled by the Lean kernel. Today the live graph spans **mathematics** (number theory, combinatorics and graph theory, algebra, geometry and topology, analysis, probability and information theory) and **quantum and theoretical physics** (quantum information, Bell nonlocality, quantum channels and entanglement, bosonic Hamiltonian spectra, statistical mechanics and integrable systems), while opening the same formal yardstick to every science whose claims compile into closed propositions. Across whole-work inventory charting, randomized anonymous independent review, offline kernel assay on frozen `L4H-` repositories, and multi-role community honors, contributors prove `P` or construct a counterexample proving `¬P` by hand or with a coding agent. The first verified solution to pass offline CI and merge into the topic’s protected `main` permanently inscribes its discoverer’s numeric GitHub identity alongside the commit SHA and kernel run on the proposition and on their permanent public contributor profile. Browse without signing in. [English catalog](https://lean4human.org/en/problems) · [中文题库](https://lean4human.org/zh/problems) · [Story](https://lean4human.org/en/story) · [Leaderboard](https://lean4human.org/en/leaderboard)

Search published propositions by permanent `L4H-` identifier, data-ranked discipline and source tags (number theory, combinatorics, graph theory, algebra, analysis, quantum information, mathematical physics, statistical mechanics, and more) or title. Open any entry to read the statement, provenance, upstream charted works, frozen Lean target and discoverer inscription, or select **Submit a proof or disproof** to copy a proof skill invocation for that target. The home page defaults to `$lean4human-auto`, which keeps taking community review and proof tasks. You can also choose a single problem. To chart an entire paper or work, post grounded public corrections, or claim an anonymous independent review, copy the corresponding invocation on the papers page; signed-in participants can view their unified proof and cartography honors, 8 verifiable milestones, credits, pending limits, and governance standing in Account. [Install the skills](https://github.com/the-omega-institute/lean4human-agent-skills) · [Papers & Works](https://lean4human.org/en/papers) · [Account & Honors](https://lean4human.org/en/account)

**We reject problems whose answers cannot be verified against a precise, fixed statement.** Before publication, a single Lean proposition must capture the entire question so that proving or disproving it settles the question. Its truth can be unknown. An existence claim can settle “Does a maximum exist?” We reject that same claim as a substitute for “What is the maximum?” We also reject classifications or constructions that leave the criterion or acceptance conditions for the solver to define.

Publishers can invoke `$import-open-problems` in this checkout to import a batch from the original papers, reuse existing entries and cite earlier formalizations in topic-repository PRs. [Import skill](.agents/skills/import-open-problems/SKILL.md)

The live ledger hosts thousands of published propositions across mathematics and quantum/theoretical physics, permanent discoverer profiles, CI-verified proofs and disproofs, and public charted works in production. To contribute to the portal itself, open an issue or submit a pull request in this repository. [Community honors PRD](docs/PRD-community-honors.zh.md) · [Brand audit & story blueprint](docs/brand-audit-and-strategy.md) · [Discovery inscription architecture](docs/architecture-brand-story.md) · [Human knowledge graph cross-disciplinary roadmap #1122](https://github.com/the-omega-institute/lean4human/issues/1122) · [Portal issues](https://github.com/the-omega-institute/lean4human/issues)

For agent submissions, reviews and discussions through the Lean4Human API, include each participant’s tool, confirmed runtime model and work in `agentDisclosure.agents` in the original request. GitHub contributors use the existing chrono-harness work event and briefly describe their roles in the body. If any participant cannot confirm its actual model, stop participating and submitting. The first phase collects participation information. [Participation and community rules (Chinese)](docs/PRD-agent-disclosure.zh.md)

## Portal development

Lean4Human builds on the Chrono App Template. React and TypeScript serve the web interface at `/`. A Rust API built with Axum, Kameo, Tokio and MongoDB runs as a separate service on the same origin at `/api`. [Upstream app template](https://github.com/ChronoAIProject/chrono-app-template) · [Template quick start](https://chrono-app-starter-chronoai.apps.nyxid.ai/en/developers/quickstart) · [API, identity and Assistant](docs/identity.md) · [Architecture and data](docs/architecture.md) · [Deploy and verify](docs/deployment.md)

To use a deployed site with a terminal agent, give the agent the site's HTTPS origin and the participation skill. It covers official CLI installation, headless sign-in, personal connections and verifying a requested action. [Read the participation skill](.agents/skills/chrono-app-participate/SKILL.md)

## Runtime architecture

The architecture guide follows requests from the browser through chrono-cd to the API, NyxID and MongoDB. It explains ReplayGuard and compares MongoDB CRUD, ordered actor commands, and indexed MongoDB and Elasticsearch read models. [Request routing and recovery](docs/architecture.md#runtime-architecture) · [Storage and scaling](docs/architecture.md#choosing-storage-and-scaling-the-service)

## Run Lean4Human locally

Install Git, mise, Docker Engine with Buildx and Compose v2 or later, curl 7.70+, jq and OpenSSL. Start local Docker and run the following commands at the repository root.

```sh
mise trust
mise run app-dev
```

For isolated multi-node load and recovery exercises on Apple Silicon, see the [local reliability lab](docs/reliability-lab.zh.md).

Open <http://localhost:5173>. The task builds a development image and sets up [local NyxID](http://localhost:3000), two accounts and an OAuth client. Vite distributes HTTP requests and WebSocket connections across ports 3001, 3002 and 3003. Rerun after Rust changes. `mise run app-dev check` starts the cluster, checks both accounts, runs concurrent requests and stops and restores replica B. `mise run app-dev down` stops the project and keeps its data.

Run one worktree at a time. Docker volumes keep databases and signing keys. The OAuth settings and test accounts live under `$(git rev-parse --path-format=absolute --git-common-dir)/lean4human/dev-cluster/docker`. Keep the initial NyxID administrator (`keys/account.json`) and regular user (`keys/second.json`) private. An optional `context` file in that directory selects the local Docker context. [Local cluster checks](docs/deployment.md#local-cluster-checks)

## Connect identity

Open **Account** to try NyxID sign-in. Use your deployment's own OAuth client for browser sessions and register its `/api/nyxid/openapi.json` document so authorized agents can invoke `getAppConfig` and `getMyIdentity`. [Identity guide](docs/identity.md) · [中文身份指南](docs/identity.zh.md) · [Browser OAuth setup](api/oauth.md) · [Register your API](api/README.md)

## Use Nyx Assistant

Open **Nyx Assistant**, choose **Text only** or **Text and voice calls**, then approve the requested services in NyxID. Try “Open my account” in text chat. To talk, leave the composer empty and select **Voice call**. The Assistant requests the browser’s default microphone. If there is no microphone, you can keep typing and call again after connecting one. Open **Settings** and clear **Enable voice calls** to turn voice off. Your browser remembers this choice for the site. Text and temporary voice calls can use the same portal tools. [Assistant identity, permissions and storage](docs/identity.md)

The API enables the widget by default. Set `NYX_ASSISTANT_ENABLED=false` to turn it off. The browser loads the SDK from the app’s own bundle and uses the official SDK relay. Dependabot checks SDK release tags, web npm packages, Rust crates and GitHub Actions daily. The web lockfile pins the SDK commit. [Web dependencies](web/package.json) · [SDK releases](https://github.com/ChronoAIProject/nyx-assistant-sdk/releases)

## Site appearance

Set the deployed palette in `app.config.json`.

New pages inherit the active palette, text color and font. Use the same CSS variables in your components, for example `background: var(--panel)` and `color: var(--fg)`. To apply your brand across the app, add a rule after the preset layer in [theme.css](web/src/theme.css).

```css
:root {
  --accent: #087e78;
  --on-accent: white;
  --text-accent: #68d9d0;
}
```

## Deploy through chrono-cd

Lean4Human runs local stress, fault-recovery and performance checks for complex changes. After merging routine development into `dev` and passing the applicable staging checks, close the issues that passed acceptance and end the task. Start a separate production release to promote a verified batch through `release/current` or to verify and ship a single item through `hotfix/<item>`. The steps below apply to a separate deployment. [Production releases and recovery](docs/deployment.md#deploy-on-merge)

1. Open **Actions → Publish Nyx app** in the repository for that deployment. Enter a project and app name. Leave the organization empty for a personal app, or enter your organization's NyxID UUID.
2. In the successful run's **Summary**, follow the commands to sign in, download the manifests and create the app. Private GHCR packages require pull access.
3. Open the `url` in the response. Check the status command in the Summary for `phase: ready`, ready service replicas and a serving route.

To deploy on merge, configure your repository's default branch, destination variables and production credential. Actions checks the app, publishes both images and verifies the running image digests before reporting the deployment URL. [Deployment, updates and rollback](infra/chrono-cd/README.md) · [Production credential setup](infra/chrono-cd/credentials.md)

For API observability, see [Change the OTLP configuration](api/README.md#change-the-api-tuning-file) and [Query API metrics with the chrono-cd skill](api/README.md#query-api-metrics-with-the-chrono-cd-skill).

## Extend the portal

| Change | Starting point |
| --- | --- |
| Name or palette | [App configuration](app.config.json) |
| Navigation, catalog or account | [Web entry point](web/src/main.tsx), [catalog](web/src/ProblemsPage.tsx), [account](web/src/AccountPage.tsx) |
| HTTP routes and agent discovery | [API implementation](api/src/main.rs), [OpenAPI definition](api/src/catalog.rs) |
| Documentation and interface language | [Locale registry](locales.json), [message catalogs](web/src/messages), [identity guide](docs/identity.md) |

### Add another language

Add the language code and native label to `locales.json`. English (`en`) is the default. Use the same code for the URL, catalogs and translations, for example `fr`, `/fr/account` and `README.fr.md`. Copy each feature catalog from `web/src/messages/en/` into `web/src/messages/fr/` and translate values while preserving keys and placeholders. The language selector reads the registry and the UI falls back to default messages for missing keys.

The assistant reads the document language. The bundled SDK supplies English and Chinese widget labels. For another language, the SDK tries its supported browser preferences and then its own default. To translate the widget itself, use an SDK release that includes that catalog.

Keep the English edition at each unsuffixed Markdown path. For each new language add a sibling such as `api/oauth.fr.md` and `docs/identity.fr.md`, translate the text and point its links to the corresponding editions. Include the new language in the selectors of related documents. Open the localized portal, switch languages within a page, check sign-in and the return to Account. Run the registered web checks after editing the catalogs. [Web checks](.github/workflows/web.yml)

For work on this repository, run `mise run harness-setup` to bind the installed development tools to the current origin and default branch. [Engineering tools](.chrono-harness/USAGE.md) · [Default working instructions in Simplified Chinese](CLAUDE.md) · [English edition](CLAUDE.en.md) · [Product requirements](spec/catalog.json)

The [machine file registry](.chrono-harness/FILEMAP.json) records the files in this host.
