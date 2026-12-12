# Lean4Human 全站品牌审计、品牌战略与叙事方案

[English](brand-audit-and-strategy.md) · **简体中文**

本报告基于开源专业品牌方法论体系 [Brand-building-skills](https://github.com/arnabbagxd/Brand-building-skills)（`brand-audit`、`brand-strategy`、`brand-story`、`brand-positioning`、`brand-messaging`、`brand-manifesto`、`brand-identity`）与 [copywriting](https://github.com/coreyhaines31/marketingskills/blob/main/skills/copywriting/SKILL.md) 三问检验（画面感、可证伪性、竞品替换测试）完成，对照 `the-omega-institute/lean4human` 当前主干（`9f4d51d`）、生产题库接口（`lean4human.org`）以及上游题仓模板 `the-omega-institute/lean4human-prover-template` 逐页审计，为“让网站把故事讲起来——数学发现是掘金，会铭刻发现者的名字”提供战略、文案与视觉落地的唯一权威蓝本。

---

## 01 — 品牌健康度审计（Brand Audit Scorecard）

### 综合评分

| 维度 | 当前得分 | 状态 | 核心诊断 |
| --- | :---: | :---: | --- |
| 定位清晰度（Positioning Clarity） | **2.0 / 5** | 🔴 急需重塑 | 首页标题「数学命题图谱 / Problem atlas」与副标「选择一个 Lean 命题，尝试证明或否证」像作业题库，5 秒内无法传达“公开矿脉、内核试金、首证铭名”的独特命题。 |
| 视觉识别一致性（Visual Identity） | **2.0 / 5** | 🔴 急需重塑 | 直接沿用模板默认 `nyx` 紫色（`#5a2af1`），`web/src/theme.css` 缺少 Lean4Human 下游品牌层；`web/index.html` 残留浅色 `theme-color: #f7f6f1` 且缺少 favicon 与 SEO/OG 描述；首页的三叶结插图与数学发现/铭刻叙事脱节。 |
| 信息传递一致性（Messaging Consistency） | **2.0 / 5** | 🔴 急需重塑 | 最核心机制——“首个合入 `main` 的已验证证明或否证永久铭刻发现者 GitHub 身份并授予题仓维护权”——被埋在贡献页第 3 步细则与规格书深处；首页、题库列表、用户中心和上游题仓 `README.md` 均未传达。 |
| 语调与声音（Voice & Tone） | **2.5 / 5** | 🟡 有底色缺张力 | 学术克制、事实严谨是珍贵资产（如严格区分“文献背景”与“Lean 验证结果”），但整体行文像后台运维文档，缺乏探索感、分量感与对贡献者的致敬。 |
| 受众契合度（Audience Alignment） | **2.5 / 5** | 🟡 偏内部视角 | 界面多处使用内部术语（如“待 Lean 验证”、“PR 提交者 @loning”灰字藏在右侧栏底端），未直接回应数学研究者、形式化贡献者与 AI 证明开发者最在乎的“值不值得投入”与“归属是否可永久核验”。 |
| 竞争差异化（Competitive Differentiation） | **2.0 / 5** | 🔴 护城河隐身 | Lean4Human 拥有极强工程壁垒（一题一固定仓 + 冻结 `Target.lean` + 离线 Lean/NanoDa 内核回执 + 首证铭名与维护权 + 文献史与形式化诚实分列），但网站几乎把这些差异化全部藏在后台代码里。 |

**总分：13.0 / 30（2.17 / 5）** —— 底层工程与可信机制已经达到生产级，但品牌叙事、视觉识别与前端署名曝光严重落后于产品真实实力。

### 逐触点实证问题清单

| 触点 / 负责位置 | 当前表现（实证） | 品牌与产品缺口 |
| --- | --- | --- |
| 首页 Hero（`web/src/HomePage.tsx`、`messages/*/home.json`） | `数学命题图谱 / Problem atlas` + `选择一个 Lean 命题，尝试证明或否证` + 静态三叶结插图 | 讲不出故事，看不到活数据，看不到发现者名字，无法通过竞品替换测试。 |
| 首页“已有验证结果”（`HomePage.tsx`） | 仅列出 1 道已证明题和 1 道已否证题的标题和标签 | `GET /api/v1/problems` 未返回首证决定回执（`inscription`），页面连是谁证出来的都显示不了。 |
| 题库列表（`ProblemsPage.tsx`、`api/src/problems.rs`） | 已结题行只显示题名、题号、标签 | 无法在浏览题库时一眼看到“已由 `@author` 铭刻”或“待首个发现者摘取”。 |
| 命题详情页（`ProblemsPage.tsx`） | 结论仅有一行灰字说明；提交者 `@login` 缩在右侧栏“已验证的证明”小号灰字里，且按 `proofSha` 哈希降序排列 | 看不出哪条记录是**首证决定（`proofDecision`）**，没有“发现铭牌”仪式感，也未清晰对照“原文作者”与“本站首证发现者”。 |
| 贡献页（`/contribute`） | 只有克隆命令和提示词框，首证归属规则藏在步骤 3 末尾 | 贡献者在动手前不知道“第一个通过内核试金并合入者将永久铭名并成为题仓维护者”。 |
| 用户中心（`AccountPage.tsx`、`AccountContributions.tsx`） | 文案为“绑定你用于提交证明的 GitHub 账户” | 未与“认领并汇集你刻在 Lean4Human 账本上的每一项已验证发现”建立情感与叙事联结。 |
| 站点元信息与导航（`web/index.html`、`main.tsx`） | `theme-color` 错配为 `#f7f6f1`；无 favicon；无 `meta description` / OpenGraph；无“品牌故事 / 机制说明”独立页 | 分享到社交平台、学术群组或 GitHub 时缺少品牌摘要与统一暗金识别；首次访客无处读懂为何存在。 |
| 上游题仓模板（`the-omega-institute/lean4human-prover-template/README.md`） | 标题小写 `lean4human Proof Workspace`；直接以空模板建仓说明开头；未写明首证作者永久署名与题仓维护权规则（`#133`），也未链接回 Lean4Human 门户 | 每个新生成的题仓（如埃尔德什第 7 题）都在 GitHub 首页丢失品牌上下文和首证激励规则。 |
| 仓库说明（`README.md`、`README.zh.md`） | 仍写着“首个公开题目与已验证提交是首版里程碑” | 与生产站已上线 8 道真实命题、7 道获验（含 Agama 猜想与 DDMOG 论文问题）的事实脱节。 |

---

## 02 — 品牌战略与核心隐喻（Brand Strategy & Metaphor Boundary）

### 核心命题（Brand Truth）

> **数学发现是掘金。每条未解命题都是一条公开矿脉；Lean 内核是无人能贿赂的试金石；第一个交出有效证明或否证的人，名字会与精确提交、原始运行一起，永久铭刻在命题账本与独立仓库中。**

### 比喻的边界（遵循 `communication.plain-language` 与 `PRD-problem-context.zh.md`）

我们显式界定“掘金与铭刻”比喻的适用处与失效处，避免学术失真或空洞炒作：

- **哪里一致（怎样检验）：**
  1. **公开矿脉**：每道开放问题或待形式化命题都拥有永久 `L4H-` 题号与独立 GitHub 仓库，命题字节（`Target.lean`）冻结且对全球匿名可读。
  2. **客观试金**：任何人都可用人类推导或编程 Agent 提交 PR，但离线受限沙箱中的 Lean 内核与独立校验器会拒绝一切 `sorry`、新增公理和改题企图；纯金通过，愚人金立即淘汰。
  3. **永久铭名**：首个通过可信 CI 核验并合入受保护 `main` 的证明或否证确定首证作者（以不可改名的 GitHub 数字 ID 绑定），其署名、提交 SHA、PR 与原始 CI 运行永久留在门户账本与仓库历史中，并获得该题仓后续维护权。
- **哪里失效（绝不越过的红线）：**
  1. **不把“本站首证”夸大为“人类历史首解”**：如果古籍或论文已有书面证明，铭牌和卡片必须并列注明“文献载有证明 / 已有解答”与“本站 Lean 形式化首证”，原作者与形式化发现者各自署名、互不侵占。
  2. **不靠喧嚣赌博感吸引流量**：拒绝加密货币、赌场镀金或榜单噱头；所有视觉与文字保持数学档案、菲尔兹奖章铭刻与学术出版物的克制与庄严。

### 核心价值观（Brand Values）

1. **内核裁决（Kernel-Verified Truth）**：不靠声望、人情或投票判定对错。唯有冻结题面下通过 Lean 内核与独立回执核验的提交，才能落锤定音。
2. **首证铭刻（Permanent Attribution）**：发现值得被长久记住。以 GitHub 数字身份、提交摘要和原始 CI 运行把首证发现者与命题永久绑定，不随改名、重跑或后续 PR 流失。
3. **诚实记史（Honest Provenance）**：清晰分列数学史上的原问题提出者、已有书面证明作者与 Lean 形式化贡献者。证据到哪一步，公开文案就只说到哪一步。
4. **人机共探（Open to Humans and Agents）**：无论独立手写证明还是驱动编程 Agent 攻关，门户给出同一份精确靶点、同一条公开 PR 通道、同一把试金尺。

### 目标受众画像（Audience Personas）

1. **林砚（31 岁，数论与组合数学博士后）**
   - *心声*：“论文里的一个小猜想或者反例，发在 arXiv 附录没人复查；如果它能用 Lean 锁死、并且我的证明与名字能被永久引用，我愿意花一个周末拿下它。”
   - *痛点*：传统形式化社区门槛高、归属分散；公开开放问题列表往往缺少精确可机检陈述。
   - *Lean4Human 的解法*：给出带文献出处与固定 `Target.lean` 的独立矿脉，首证合入即永久铭名并托管题仓。
2. **Alex Chen（26 岁，AI 推理与形式化工程开发者）**
   - *心声*：“我做了一套驱动 Lean 的 Agent 流水线，但基准集都是做烂的旧题。我要真实、未解、有独立裁判的靶场。”
   - *痛点*：自建评测容易数据泄露或自说自话；缺少一键可喂给编程 Agent 的标准化命题入口。
   - *Lean4Human 的解法*：提供可复制的 Agent 提示词、离线独立回执和公开可核查的发现者账本。
3. **顾衡（42 岁，数学科普作者与审稿人）**
   - *心声*：“看到一道猜想被 Lean 证明了，我最想立刻确认三件事：它以前到底是不是开放问题、证明了原命题还是反例、到底是谁证出来的。”
   - *痛点*：新闻常把“形式化旧证明”误报成“攻克百年难题”，且难以直接跳到原始内核日志核对。
   - *Lean4Human 的解法*：首页、题库和详情并列展示文献背景、Lean 结论、首证发现者铭牌和直达提交/CI 运行的证据链。

---

## 03 — 竞争定位（Brand Positioning）

### 竞争格局对比

| 参照对象 | 他们占领的心智 | 局限 | Lean4Human 的独特定位 |
| --- | --- | --- | --- |
| **Mathlib** | 通用数学基础库 | 目标是系统化基础设施，不以单题悬赏/首证发现者铭刻为核心体验 | 一题一仓，聚焦前沿开放问题与待证命题的公开攻关与首证署名 |
| **Erdős Problems 等专题列表** | 经典开放问题档案 | 以自然语言为主，无统一机检裁判与自动归属账本 | 命题冻结为 `Target.lean`，由 Lean 内核自动裁决 `P` 或 `¬P` 并即时铭刻 |
| **arXiv / 传统期刊** | 学术论文发布 | 审稿周期长，证明存在隐含漏洞风险，反例与补证分散 | 离线内核回执即时给答案，零模糊空间，每条提交可独立复核 |
| **Kaggle / 竞赛榜单** | 刷分与排名 | 偏重短期积分而非永久学术命题归属 | 每道题是一座独立纪念碑，铭刻的是具体命题上的首证发现者与维护者 |

### 定位陈述（Positioning Statement）

- **中文版**：面向数学研究者、形式化贡献者与 AI 证明构建者，**Lean4Human** 是公开的数学发现账本与 Lean 试金场——每一道冻结命题都是一条等待发掘的公开矿脉，首个通过 Lean 内核验证的证明或否证，会将发现者的名字与原始证据永久铭刻在命题之上。
- **English**：For mathematicians, formalizers, and AI-assisted provers, **Lean4Human** is the open mathematical discovery ledger where every frozen Lean proposition is an open vein, the Lean kernel assays every claim without bias, and the first verified proof or disproof permanently inscribes its discoverer’s name alongside immutable cryptographic and CI evidence.

### Lean4Human 拒绝成为什么

- 不做只堆列表、藏起贡献者的冷冰冰数据库。
- 不做虚报“世纪突破”、混淆古证形式化与新解的标题党。
- 不做依赖人工裁判背书或黑盒评审的封闭竞赛。

---

## 04 — 品牌故事与宣言（Brand Story & Manifesto）

### 一句话缘起（One-Liner Origin）

- **中文**：Lean4Human 的起点很直接：当一道数学命题终于被证明或证伪时，判断对错不该靠人情与漫长等待，而第一个把它从未知里挖出来的人，名字应该被清清楚楚刻在石头上。
- **English**：Lean4Human exists because proving a mathematical claim should be settled by an incorruptible kernel, and the first person to unearth a verified proof or disproof deserves to have their name permanently inscribed on the proposition itself.

### 首页短故事（Short Story，用于首页与介绍块）

- **中文**：数学发现像在广袤矿区里掘金。论文末尾的开放问题、悬而未决的猜想、尚未经机器检验的经典定理，都在公开场域里静静等待。在 Lean4Human，每道命题被冻结成一份永久编号的 `Target.lean` 仓库；你可以独自推导，也可以带上编程 Agent 一起开掘。当你交出证明或反例，离线 Lean 内核会像试金石一样逐行检验，不留 `sorry`，不允改题。一旦首个有效解答通过核验，你的 GitHub 身份、提交摘要与原始运行就会永久铭刻在这道命题之上——同时清晰保留文献原作者的史料归功。
- **English**：Mathematical discovery is prospecting in open ground. Open questions from recent papers, longstanding conjectures, and classical theorems still awaiting machine verification sit exposed for anyone to examine. On Lean4Human, every proposition is frozen into a permanently numbered repository with an immutable `Target.lean`. Work by hand or alongside a coding agent. When you open a pull request, an offline Lean kernel assays your proof of `P` or `¬P`—rejecting placeholders, extra axioms, and target edits. The first verified solution settles the proposition and permanently inscribes your GitHub identity, commit hash, and kernel run onto the ledger, right beside the historical credit of the original literature.

### 品牌宣言（Brand Manifesto — 克制笃定体，用于 `/story` 故事页）

- **中文（四幕升级版，全链路故事见 `/zh/story`）**：
  > **勘矿测绘 · 盲审验矿 · 内核试金 · 铭名记史**
  >
  > 数学发现并非只发生在敲下最后一行证明的那一刻。整篇论文的命题测绘、公开有据的纠错、随机匿名的独立核验、冻结 `Target.lean` 后的离线内核试金，以及首个有效解答的永久铭刻与可纠错治理，共同构成一条可复核的发现链。
  >
  > 在 Lean4Human，复用站内已有题、复用外部定理库与由主条目直接推出的推论都如实记录，不为凑数强行建仓；获选通过轮次的支持票与退修轮次经独立复核成立的异议均按现行规则记入私有积分，核验者身份永不公开；文献原作者的历史首创与本站首证发现者的形式化功绩并列呈现，绝不混淆、绝不夸大。

- **English (Four-Act full-lifecycle narrative for `/en/story`)**：
  > **Charted papers · Blind review · Kernel assay · Inscribed names**
  >
  > Mathematical discovery is not a single click at the finish line. Charting an entire paper in source order, posting grounded public corrections, performing randomized anonymous independent review, passing the offline Lean kernel assay on frozen `Target.lean`, and permanently inscribing the first accepted solution alongside reviewable governance form one auditable chain.
  >
  > Entries that reuse an existing Lean4Human proposition, rely on external libraries like Mathlib, or follow directly as corollaries are recorded honestly without forcing redundant repositories. Supporting reviews on passing selected rounds and confirmed objections that return a round for revision earn private credit under the active rules while reviewers remain anonymous. Original literature authors and Lean4Human first-solution discoverers stand side by side—never conflated, never overstated.

---

## 07 — 第二阶段全链路叙事升级（2026-12-09 · 路线图 #519）

基于 2026-12-09 生产站实测（879 道公开题、4 位已铭刻发现者、4 轮公开论文）与 3 席位独立架构评审，全站品牌叙事从“单题三步掘金”升级为**“四幕全链路 + 真实分支 + 四类社区角色”**：

1. **01 勘矿测绘（论文清点与公开纠错）**：按论文原文顺序逐条定位并对照本站与 Mathlib，诚实分流新建、站内复用、外部复用与推论（复用与推论不强行建仓）；任何人均可提交带原文定位的公开纠错，被后版引用即公开致谢。
2. **02 盲审验矿（随机匿名独立核验）**：独立核验者随机领单（2 小时有效窗口），逐项对照原文 SHA-256、提取稿与 `Target.lean` 精确字节给出支持或有据异议；异议交由另一位独立核验者复核，核验者身份全程保密。
3. **03 内核试金（冻结题仓与离线校验）**：通过核验的新命题冻结为永久 `L4H-` 独立仓库；人类或编程 Agent 提交 `P` 或 `¬P` 的 PR，离线 Lean 内核与 NanoDa 拒绝 `sorry`、新公理与改题。
4. **04 铭名记史（荣耀殿堂、永久档案与可纠错治理）**：首个合入受保护 `main` 的有效解答绑定不可变 GitHub 数字 ID、提交 SHA、PR 与 CI 运行，生成公开可访问的永久发现者铭刻档案（`/{locale}/contributors/{githubId}`）并授予题仓维护权；后续已验证解答继续记入证明史与个人荣耀中心（`/{locale}/account`）；文献归功与论文处分均保留可复核的纠错与申诉通道。

- **四类核心角色与可见性契约**：解题者（GitHub 实名公开）、论文测绘者与公开纠错者（论文模块按账号哈希派生的固定公开代号，跨轮次稳定，不关联 GitHub/NyxID）、匿名独立核验者（恒为私有，不公开榜单或徽章）、门户维护者与论文治理者（分工负责归属复核与行为申诉）。
- **页脚与导航更新**：页脚品牌副标升级为 `论文测绘 · 盲审验矿 · 内核试金 · 首证铭名`，页脚导航补齐 `故事`、`题库`、`论文`、`贡献榜` 与 `GitHub`。[社区荣誉体系 PRD（含二期升级）](PRD-community-honors.zh.md) · [路线图 #519](https://github.com/the-omega-institute/lean4human/issues/519)

---

## 05 — 信息层级与文案规范（Messaging Architecture & Copywriting Gates）

### 标语方案评估（Tagline Options）

| 标语方案（中 / 英） | 风格 | 三问检验（画面/可证伪/不可替换） | 评价 |
| --- | --- | --- | --- |
| **数学发现是掘金，每个经验证的证明都铭刻发现者的名字。** / *Mathematical discovery is prospecting for gold. Every verified proof inscribes its discoverer’s name.* | 叙事宣言型 | ✅ 画面清晰 / ✅ 绑定可核查铭牌 / ✅ 竞品无法套用 | **推荐主叙事（首页 Hero 核心表达）** |
| **冻结命题，内核试金，首证铭名。** / *Frozen claims. Kernel assay. Inscribed names.* | 凝练记忆型 | ✅ 动作具体 / ✅ 逐项可验 / ✅ 辨识度极强 | **推荐副标 / 页脚与三步流程锚点** |
| 数学命题图谱 / *Problem atlas*（现状） | 静态目录型 | ❌ 无画面 / ❌ 无承诺 / ❌ 任意题库皆可用 | **淘汰** |

### 四层信息架构（Messaging Hierarchy）

1. **Level 1 — Hero 主标题（首页第一眼）**
   - 中文：`每一道待证命题，都是等待铭名的数学矿脉`（眉标：`LEAN4HUMAN · 数学发现账本`）
   - English：`Every open proposition is a vein waiting for a name` (Eyebrow: `LEAN4HUMAN · MATHEMATICAL DISCOVERY LEDGER`)
2. **Level 2 — 支撑说明（1–2 句，具体且零 AI 腔）**
   - 中文：`数学发现是掘金。在 Lean4Human，每道题都以冻结的 Lean 目标公开立仓；提交证明或否证，通过离线内核试金，首个有效解答会将你的名字永久铭刻在命题账本上。`
   - English：`Mathematical discovery is prospecting for gold. Each proposition is frozen in its own Lean repository; prove P or ¬P under offline kernel verification, and the first accepted solution permanently inscribes your name on the ledger.`
3. **Level 3 — 三步叙事支柱（掘金三步：立题 · 验真 · 铭名）**
   - **01 锁定公开矿脉 / Stake an open vein**：每道命题分配永久 `L4H-` 编号与独立 GitHub 仓库，原文、假设、文献背景与 `Target.lean` 一经准入即冻结。
   - **02 接受内核试金 / Pass the Lean assay**：手动编写或调用编程 Agent 提交 PR。离线沙箱核对精确命题、Lean 内核与 NanoDa 回执，拒绝占位符、新公理与改题。
   - **03 铭刻发现者名字 / Inscribe your name**：首个通过核验并合入的证明或否证敲定结论，以不可变 GitHub 数字身份永久铭刻首证发现者并授予题仓维护权。
4. **Level 4 — 实证锚点（全部来自生产数据库实时读数，禁止杜撰）**
   - 实时账本遥测条（`GET /api/v1/problems/overview`）：已发布命题总数 · 待掘矿脉（待证） · Lean 已证明 · Lean 已否证 · 已铭刻发现者人数。
   - 首页铭刻陈列与题库/详情首证铭牌：展示真实 `@login`、验证日期、12 位短 SHA、PR 链接与原始 CI 运行尝试。

### 禁说清单（Things Not To Say）

- 直接陈述事实。禁用先否定再转折的套话、连续排比式的承诺和“世界一流”“革命性”“赋能”等空洞修辞。
- 禁止夸大数学史实：没有文献开放性依据时，绝不把“本站首证”写成“世界首次攻克”；保留并强化 `PRD-problem-context.zh.md` 的文献与贡献诚实标签。
- 禁止伪造数据：未加载成功或尚无验证作者时，诚实降级展示已验证提交与运行链接，绝不编造数字或占位作者。

---

## 06 — 视觉识别系统（Brand Identity Brief）

### 视觉策略陈述（Identity Strategy Statement）

将 Lean4Human 从通用的暗紫 SaaS 模板（`nyx` `#5a2af1`）升级为**“黑曜石铭刻档案”（Archival Obsidian & Engraved Gold）**视觉语言：以深黑曜石底色模拟碑刻与天文铜仪的沉静空间，以温润的锻金/黄铜色作为掘金与铭牌的主强调色，配合清晰的高对比度翡翠绿（已证明）与朱砂红（已否证），让数学公式、Lean 代码与发现者铭牌在零冗余装饰中自然散发出“经得起时间检验的科学纪念碑”气质。

### 色彩体系（下游覆盖层 `web/src/theme.css`，兼容 `app.config.json`）

| 角色 | Token | 色值 | 语义与对比度约束 |
| --- | --- | --- | --- |
| 碑石底色 | `--bg` | `#0b0c0f` | 深黑曜石主背景，同步写入 `web/index.html` `theme-color` |
| 档案面板 | `--panel` | `#13151a` | 卡片、筛选栏与侧边档案面板 |
| 浮起铭牌面 | `--panel-raised` | `#1b1e25` | 铭刻匾额、代码框与悬浮控件 |
| 刻线分隔 | `--line` | `#292d38` | 锐利而克制的 1px 细线 |
| 主文字 | `--fg` | `#f5f2eb` | 暖象牙白，减轻纯白刺眼感，对比度 > 16:1 |
| 次文字 | `--muted` | `#aca89e` | 暖石灰，对比度 > 7:1 |
| 辅助文字 | `--subtle` | `#87837a` | 题号、编号等低频元数据，对比度 >= 4.7:1 |
| 锻金主强调 | `--accent` | `#d4a24c` | 主按钮与品牌徽章底色；配 `--on-accent: #0b0c0f`（深墨字，对比度 > 8.5:1） |
| 铭文亮金 | `--text-accent` | `#e7c278` | 暗底上的链接、发现者署名高亮与重点刻字（对比度 > 10.5:1） |
| 铭牌金晕 | `--gold-soft` | `color-mix(in srgb, #e7c278 12%, var(--panel))` | 铭牌底纹与细微金边 |
| 已证明翡翠 | `--positive` | `#6cd4a0` | Lean 证明成立（兼容 PR #251 图标语义） |
| 已否证朱砂 | `--danger` | `#f59384` | Lean 否证成立（兼容 PR #251 图标语义） |

### 品牌标识与主视觉（Brand Mark & Hero Plate）

1. **专属几何 BrandMark（`BrandMark.tsx` & `web/public/favicon.svg`）**：淘汰通用书架图标 `LibraryBig`，改用定制几何铭印 SVG——外框为切角八边/棱形碑印，内含抽象的“试金棱镜 / 刻刀与推导符号 `⊢`”，在 16px favicon 与 28px 页头下均锐利清晰。
2. **首页主视觉——发现铭牌标本（Hero Inscription Specimen）**：淘汰与叙事无关的三叶结插图。在 Hero 右侧呈现一张真实数据驱动的**“最新铭刻发现标本”铭牌卡片**（由生产 API 已验证命题的 `inscription` 实时填充：显示永久 `L4H-` 题号、命题标题、Lean 结论徽章、**铭刻发现者 `@login`**、验证日期与 12 位提交哈希，点击直达该命题；若尚无已验证命题或加载中，则展示清晰的“试金流程铭板”降级态：`Target.lean → Lean Assay → @discoverer`）。

### 设计原则（Design Principles）

1. **碑刻克制，拒绝花哨**：不滥用发光霓虹、浮夸渐变或动画噪音；用 1px 细金线、等宽哈希刻度、宽敞字距与清晰层级塑造“可传世的数学档案”质感。
2. **发现者永远在一级视野**：只要命题已有可信决定回执，发现者的 `@handle` 就是主角之一——在首页铭刻墙、题库列表行与详情页顶部铭牌均清晰可见。
3. **证据紧贴宣言**：每一句品牌承诺下方都紧跟可点击的真实证据（实时统计数字、GitHub 提交 SHA、PR 编号、CI 运行链接），让读者 1 秒验证而非盲信。
4. **双语同等精致**：中英文排版分别优化字距与行高（中文取消负字距、保留清晰标点节奏；英文利用 `Inter Tight` / `Mona Sans` 紧凑标题张力），窄屏手机端触控热区 >= 44px。

---

## 08 — 第三阶段叙事升级：发现与绘制人类知识图谱（2026-12-12 完整方案讨论稿）

本节与[《全站荣耀体系整体升级总案》](PRD-community-honors.zh.md)同步设计，继续采用外部产品经理技能库 `deanpeters/Product-Manager-Skills`（`positioning-workshop` → `problem-framing-canvas` → `storyboard` → `jobs-to-be-done` → `prd-development` → `roadmap-planning`），并结合现有品牌文案三问检验（画面感、可证伪性、竞品替换测试），将全站故事主轴从「单题掘金」升维为**「发现与绘制机器可验证的人类知识图谱」**。[Positioning Workshop](https://github.com/deanpeters/Product-Manager-Skills/blob/837706eb44961c80c651652d7fe6c06dfd10a78c/skills/positioning-workshop/SKILL.md) · [Storyboard](https://github.com/deanpeters/Product-Manager-Skills/blob/837706eb44961c80c651652d7fe6c06dfd10a78c/skills/storyboard/SKILL.md) · [Problem Framing](https://github.com/deanpeters/Product-Manager-Skills/blob/837706eb44961c80c651652d7fe6c06dfd10a78c/skills/problem-framing-canvas/SKILL.md) · [PRD Development](https://github.com/deanpeters/Product-Manager-Skills/blob/837706eb44961c80c651652d7fe6c06dfd10a78c/skills/prd-development/SKILL.md)

### 8.1 为什么要从「单点掘金」升维到「发现与绘制人类知识图谱」（Problem Framing）

第一、二阶段的「掘金」比喻成功解决了「题库像冷冰冰作业列表」的问题，但当整篇论文清点（`papers`）与作品聚合目录（`#969` `paper-works`）上线后，**「单点掘金」叙事出现了明显的结构性盲区**：

| 审计维度 | 「掘金」旧叙事的隐含假设 | 生产真实发生的科研工作 | 造成的叙事与荣誉撕裂 |
| --- | --- | --- | --- |
| **什么算核心产出** | 只有「挖出新矿脉并首个炼出金子」（`create` 新建题 + `acceptedSolution` 首解）才算高光时刻 | 12 月 12 日三个公开已完成轮次共 **51** 个条目中，仅 **5** 项新建题；其余 **46** 项是在**织网连边**（`10` 项连通本站已有题、`17` 项锚定外部形式化库、`19` 项建立主从推导链） | 一篇核对完 14 项（10 项外部锚定 + 4 项推论）、零新题的严谨测绘，在掘金叙事里像「没挖出金子的空矿井」，页面只显示「已完成 · 14 项」与「0 道相关题目」 |
| **作品之间是什么关系** | 每道 `L4H-` 题是一座彼此孤立的矿井或纪念碑 | 同一命题节点会被多篇论文共同引用或独立重现（`workSources`），一篇论文的主定理会推出多条推论，外部 Mathlib 定理会支撑站内新猜想 | 访客在首页和故事页只看到孤立的题数（879 道题），看不见文献与定理之间正在生长的连接网络 |
| **现有视觉资产与文案是否契合** | 文案讲「矿脉与矿镐」，但首屏背景画的是 72 刻度星盘与几何流形（`MathObservatory3D`），下方放的是 60 格疆域矩阵（`FrontierMosaic`） | 星盘、星场、流形、疆域刻度与黑曜石碑刻，在视觉语义上本来就是**天体观测与知识疆域测绘仪** | 升维到「发现与绘制人类知识图谱」后，**零视觉推翻成本**——现有三维星盘、60 格疆域刻度图与暗金碑刻视觉首次与文字叙事完全合一 |

**沿用视觉设计。** 保留既有视觉 Token（`#0b0c0f` 黑曜石、`#d4a24c` 锻金、`#6cd4a0` 已证翡翠绿、`#80b9fa` / `#f59384` 已否证色）、八角试金印章 `BrandMark` 与三维数学星盘。「内核试金、首证铭名」描述内核核验图谱中未知命题并记录首证者的过程。

### 8.2 战略定位陈述（Geoffrey Moore Positioning Statement）

- **中文定位陈述**：面向数学研究者、文献测绘者、形式化贡献者与 AI 推理构建者，**Lean4Human** 是**由机器内核验真的人类数学知识图谱与发现账本**。百万篇已发表论文像散落在纸面上的孤岛；不同于只堆自然语言条目的问答列表、也不依赖大模型未经核验的自动连线，我们在精确原文定位与离线 Lean 内核双重校验下，将每篇文献测绘为可核查的**命题节点**与**四类有向知识边**（新辟未知节点、连通站内等价节点、锚定外部定理库、建立主从推导链），把悬而未决的未知疆域开放给人机共同攻关，并将每一位测绘织网者、盲审校图者、公开纠错者与首证发现者的功绩记录在他们推进的坐标之上。
- **English Positioning Statement**：For mathematicians, literature cartographers, formalizers, and AI-reasoning builders, **Lean4Human** is the **kernel-verified human mathematical knowledge graph and discovery ledger**. Published papers sit scattered as isolated islands; rather than stacking unverified prose lists or hallucinated links, we chart whole papers under exact source location and offline Lean kernel verification into auditable **proposition nodes** and **four directed knowledge edges** (uncharted frontier nodes, local equivalences, external library anchors, and logical derivations), open unsettled frontiers to human and agent resolution, and credit every cartographer, blind verifier, public corrector, and proof discoverer on the coordinates they advanced.

### 8.3 六幕用户故事板（6-Frame Storyboard：从文献孤岛到连通图谱）

按 `storyboard` 技能的六帧叙事弧线，用真实发生的跨角色协作检验新故事的画面感与同理心：

| 故事帧 | 真实场景与冲突 | 产品给出的关键体验 |
| --- | --- | --- |
| **1. 主角登场（Main Character）** | 研究者林砚（或她驱动的科研 Agent）读到一篇含 15 条定理、引理与猜想的论文，想知道哪些结论已有机器验证依据、哪处未知缺口最值得投入算力 | 从首页或论文目录看到「把整篇论文测绘入图，或挑一个未知节点定真」的清晰路径与一键 Agent 技能调用 |
| **2. 孤岛困境（Problem Emerges）** | PDF 原文、Mathlib 代码库与各处的开放问题列表彼此割裂：同名定理假设微妙不同，附录推论隐式依赖正文里的正数条件 | 传统检索搜不到跨库等价关系，读者只能凭经验逐条盲翻 |
| **3. 失真危机（"Oh Crap" Moment）** | 若直接把 15 条全部拆成新题扔给证明 Agent，不仅会造出 14 个重复题仓浪费算力，还会因抄漏 `x > 0` 假设造出一道伪命题污染题库 | 没有测绘与校图，自动化只会加速制造垃圾题仓与错误连线 |
| **4. 测绘与盲审校图（Solution Appears）** | 测绘者按原文顺序提交清单，画出四类知识边：7 条锚定外部库、6 条连向主定理推论、1 条连通本站已有节点、仅 1 条立为新未知节点；随机盲审者逐字节核对原文 `SHA-256` 与 `Target.lean`，公开纠错者补齐遗漏假设并获新版采纳 | 每条边都绑定可点击的检索或推导依据；伪边与漏条件在入图前被拦截 |
| **5. 双重顿悟（"Aha" Moment）** | 另一篇 14 项论文经测绘发现 10 条已有外部形式化、4 条可由主定理推出（**零新题**），依然作为「点亮 14 条知识连边的完整作品」登上荣耀殿堂并生成黑金测绘引用卡；而在那 1 个真正的新未知节点上，解题者交出首个离线 Lean 否证，节点瞬间点亮 | **「织清已知网络的测绘者」与「攻克未知节点的破题者」第一次在同一张图谱上获得同等庄重的认可** |
| **6. 图谱生长与回流（Life After）** | 未知节点结题后，真值沿图谱边自动回流至上游论文作品页；后来者点开这篇论文，10 秒内看清整片局部知识拓扑，顺着边就能走到下一处真正的未知前沿 | 散落的文献孤岛一步步生长为双向可走、机器保真的人类知识图谱 |

### 8.4 知识图谱四层信息屋与双语文案规范（Message House）

以下文案遵循禁说清单，每一句都应有真实数据库字段支撑，涉及史实的表述应可查证。

1. **北极星主主张（Core Manifesto / Roof）**
   - **中文**：**发现未知节点，绘制人类知识图谱。**
   - **English**：**Discover open nodes. Chart the human knowledge graph.**
2. **首页首屏（`HomePage.tsx` · `messages/*/home.json`）**
   - **眉标（Eyebrow）**：`Lean4Human · 人类数学知识图谱` / `Lean4Human · Verified Knowledge Graph`
   - **主标题（Headline）**：`发现未知命题，绘制内核验真的人类知识图谱` / `Discover open propositions. Chart a kernel-verified knowledge graph.`
   - **导语（Intro）**：`百万篇数学文献散落在纸面上。在 Lean4Human，社区与 Agent 按原文逐条测绘论文，把已有成果连成复用与推导边，将真正的未知命题冻结为独立 Lean 节点；首个通过离线内核验证的证明或否证，会把发现者的名字永久刻在该节点上。`
   - **英文导语**：`Published mathematics sits scattered across millions of papers. On Lean4Human, contributors and agents chart papers in source order—linking known theorems as reuse and derivation edges, freezing genuinely open claims into standalone Lean nodes, and permanently inscribing the first kernel-verified proof or disproof onto the node.`
3. **故事页宣言与升级四幕（`StoryPage.tsx` · `messages/*/story.json`）**
   - **宣言主标**：`孤岛连成图谱，真伪交由内核，每一步推进都留名。` / *Islands woven into a graph. Truth settled by the kernel. Every advance recorded.*
   - **三条信条（Three Tenets）**：
     - **01 连边如实（Honest Edges）**：整篇文献按原文顺序入图。外部已有定理直接锚定，站内同题直接连通，推论归入主定理有向边，只为真正的未知缺口立新节点。
     - **02 定真公正（Kernel Truth）**：每个未知节点都有冻结的 `Target.lean` 坐标。真假只由离线沙箱中的 Lean 内核与 NanoDa 回执裁定，头衔与热度票数不参与判定。
     - **03 各记其功（Layered Credit）**：文献原作者的历史首创、测绘者的织网清单、公开纠错者的坐标校订、盲审者的匿名勘界与首解者的内核破题，在同一张图谱上分层记录、互不侵占。
   - **全链路四幕（从孤立文献到连通图谱）**：
     - **第 01 幕 · 文献测绘（织边入图 / Chart Literature into Edges）**：按原文顺序清点定理、推论、猜想与定义，为每一条画出四类知识边——**新辟未知节点**（`create`）、**连通站内节点**（`local`）、**锚定外部定理库**（`external`）、**建立主从推导边**（`derived`）。零新题的完整测绘同样在图谱上点亮一片已知版图。
     - **第 02 幕 · 盲审校图（匿名勘界 / Blind Cartographic Verification）**：随机派单、2 小时窗口、身份保密。核验者独立核对原文 `SHA-256`、假设边界与 `Target.lean` 字节，按具体疑点（`findings-v1`）拦截伪复用与遗漏条件。
     - **第 03 幕 · 内核定真（攻坚未知节点 / Kernel Assay on Open Nodes）**：未知节点冻结为永久 `L4H-` 题仓。人类或编程 Agent 提交证明 `P` 或否证 `¬P` 的 PR，离线 Lean 内核与 NanoDa 拒绝 `sorry`、新公理与改题。
     - **第 04 幕 · 坐标铭刻（多角色荣誉与图谱回流 / Inscribe Coordinates & Propagate）**：首个合入受保护 `main` 的有效解答点亮该节点、永久铭刻发现者 GitHub 数字 ID 并授予节点仓维护权；后续新证法留存节点验证史；结题真值自动回流至上游文献作品，荣耀殿堂并列展示「节点首证铭刻」与「文献测绘成果」。
4. **页脚品牌副标（`shell.json`）**
   - **中文**：`文献织网 · 盲审勘界 · 内核定真 · 坐标铭名`
   - **English**：`Charted works · Blind review · Kernel assay · Inscribed nodes`

### 8.5 「人类知识图谱」比喻的真实映射与五条诚实红线（遵循 `communication.plain-language`）

- **哪里与真实程序行为完全一致（读者如何现场检验）**：
  1. **节点有不可篡改的坐标**：文献作品绑定持久标识（`paperIdentity` / `workSources.id`）与原文件 `SHA-256`；命题节点绑定永久 `L4H-` 编号与冻结 `Target.lean` 字节，点开即可逐字节核对。
  2. **四类有向边各有回执**：每条 `create / local / external / derived` 均携带原文页码/定理号定位、检索证据或推导依据，且推导链必须在同篇主条目终止、禁止悬空环路。
  3. **多文献共引同一节点**：当两篇论文指向同一道本站公开题时，`works.rs` 通过 `workSources` 与 `planResults` 自然汇交于同一节点，形成真实的跨文献连通图。
  4. **真值仅由内核点亮**：节点的翡翠绿（已证明）与星蓝/朱砂（已否证）状态严格取自受保护 `main` 的离线内核回执。
- **比喻到哪里止步（绝不越过的五条红线）**：
  1. **已入图 ≠ 覆盖人类全部知识**：账本只展示已经提交并通过核验的局部图谱。未经核实的文献关联必须诚实标注「出处待确认」（`identityConfirmed: false`），**绝不用大模型自动生成未经逐条核验的知识连线**。
  2. **本站点亮节点 ≠ 人类历史首创**：无论形式化已有定理还是解开开放猜想，节点与分享卡必须并列展示原文献提出者、年份与本站贡献角色。
  3. **四种「完成」各看各的回执**：文献清单测绘完成、命题节点通过准入公开、本站首个 Lean 解答合入、数学史上首次证明，四件事各自独立记录，文案绝不混为一谈。
  4. **不为刷榜造孤点，也不画无用「毛线团」**：已有外部或站内定理直接连边复用；图谱展示以「10 秒查清已知连边与未知缺口、1 次点击打开原始依据」为准绳，拒绝渲染看不清文字、点不开证据的装饰性力导向球动画。
  5. **知识图谱公开，盲审校图者保密**：图谱上的节点、连边与科学退修理由公开可查，但随机盲审者的身份与个人核验记录恒为 `PrivateOnly`，永不画进公开人物网络。

### 8.6 让知识图谱「肉眼可见、双向可走」的四大产品联动（零图数据库依赖）

访客通过以下入口浏览知识图谱。各入口与[《全站荣耀体系整体升级总案》](PRD-community-honors.zh.md)共用一组轻量只读投影，无需新增真源表或图数据库。

| 产品触点 | 访客或贡献者能直观感受到的「图谱生长」 | 复用的现有数据结构 |
| --- | --- | --- |
| **1. 首页与故事页「节点 + 连边」双维疆域遥测** | 既有 60 格「未知数学疆域刻度图」与命题账本展示**节点定真进度**（待探未知节点 / 已证明 / 已否证 / 已铭刻发现者）；紧邻的公开文献条从裸轮次列表升级为**文献织网实证卡**，直接呈现最近获采纳文献画出的四类知识连边 | `/api/v1/problems/overview` 快照 + 匿名实时 `/api/v1/paper-works` 或扩展后的 `/api/v1/papers` 摘要（`credentials: 'omit'`） |
| **2. 文献作品页「局部知识拓扑条」** | 打开任一论文作品（`/{locale}/papers` → 作品视图），顶部一眼看清该文献在图谱上的四类出边分布（`新辟未知节点` · `连通站内节点` · `锚定外部定理` · `主从推导边`），彻底消除零新题论文显示「0 道相关题目」的错觉 | `api/src/papers/works.rs` 聚合已内嵌的 `planResults` 四类处置计数 |
| **3.「文献 ⇄ 边 ⇄ 节点 ⇄ 解答」双向一跳漫游** | 从文献条目可顺着边跳到外部 Mathlib 链接、主条目或本站 `L4H-` 节点；反过来，从任一 `L4H-` 题页的文献出处区可一键跳回测绘/引用该节点的上游论文作品聚合页，节点结题状态也自动回显在作品页 | `proofProblems.workSources` 双向关联 `papers.workSource` 与 `planResults` |
| **4. 荣耀殿堂双柱与黑金「知识图谱测绘卡」** | 荣耀殿堂并列**「节点首证铭刻」**（致敬点亮未知节点的发现者）与**「文献测绘成果」**（致敬织清知识连边与公开纠错的测绘者）；公开论文作品支持一键导出 1200×630 黑金测绘碑刻卡与标准学术引用 | 既有 `ContributorBoard` + 扩展 `TrophySubject`（新增 `kind: 'paper_work'`） |

---

## 09 — 第四阶段叙事校准：以「构建人类知识图谱」为北极星愿景，以维特根斯坦逻辑空间为跨学科哲学基石（2026-12-13 · 路线图 #1122 / #1132）

本节基于 2026 年 12 月 13 日对主站 `https://lean4human.org`（**4,890** 道已发布命题、**2,049** 道已证明、**964** 道已否证、**1,877** 道待证明、**200+** 篇作品）与预发站（**1,086** 道命题）的真实数据普查，运用 `deanpeters/Product-Manager-Skills`（`problem-framing-canvas` → `positioning-workshop` → `jobs-to-be-done` → `storyboard` → `prd-development`）确立清晰的三层叙事秩序：**顶层北极星愿景始终是「发现未知命题，共同构建机器可核验的人类知识图谱」**；**维特根斯坦《逻辑哲学论》的「逻辑空间」思想作为解释数学、量子物理与各公理科学为何能汇入同一张人类知识图谱的哲学根基**；首页保持纯粹克制的五段式主干（移除首屏标签统计胶囊与首页星谱组件），跨学科形式化星谱仅安放在故事页（`/{locale}/story`），并与[系统架构设计 §9](architecture-brand-story.zh.md#9-人类知识图谱跨学科数据架构真实题数防截断与故事页星谱)同步落地。

[原始审计](https://github.com/the-omega-institute/lean4human/issues/1116)统计了 4,890 道公开题。2026-12-12 16:58 UTC 复查[主站总览](https://lean4human.org/api/v1/problems/overview)时已有 4,891 道。各学科均可写明假设，提交闭合的 Lean `Prop`。原始审计按结论分为已证 2,049、已否证 964、待证 1,877，合计 4,890。学科可重叠，不能将各科数量相加当作总题数。[英文学科列表](https://lean4human.org/api/v1/problems/subjects?locale=en)按名称取前 100 项，止于 Linear optics，直接筛选仍能找到数论、量子信息、数理物理和统计力学。[回归用例](../api/tests/community_honors.rs)中的 192 个 A–L 单题学科足以挤出这四科。按学科键去重计数后再截取，四科以 25、12、9、8 题排在前四。

### 9.1 问题界定：从「计算机小逻辑」回归「万物皆有逻辑结构」与现网真实数据（Problem Framing）

维特根斯坦在《逻辑哲学论》（*Tractatus Logico-Philosophicus*）开篇指出：**「逻辑空间中的诸事实就是世界」**（1.13），**「凡是可以思考的，都可以清晰地思考；凡是可以言说的，都可以清晰地言说」**（4.116），并在终命题划定边界：**「凡不可言说者，对此必须保持沉默」**（7）。在科学哲学与莱布尼茨普遍语言（*characteristica universalis*）的脉络中，「逻辑」从来不局限于软件代码、协议包或电路规约等计算机工程子领域——**逻辑是数学结构、物理自然法则与一切清晰思想的共同骨架**。

对照主站 `lean4human.org` 的 4,890 道真实命题，此前实现存在三处实证断层：

| 实证断层 | 主站 `lean4human.org` 真实数据证据 | 此前窄化方案的问题 | 本轮根因修正策略 |
| --- | --- | --- | --- |
| **1. 哲学视野窄化与顶层愿景反客为主** | 主站现网沉淀的是纯粹与应用数学（数论、图论、组合、代数、分析、拓扑、概率）以及**量子物理与理论物理**（量子信息、贝尔非局域性、纠缠浓缩、线性光学、玻色哈密顿谱、统计力学、可积系统） | 早期把逻辑窄化为软件测试样例；而在引入维特根斯坦「逻辑空间」后，又一度在标题中以「逻辑图谱」「未知逻辑空间疆域」反客为主，冲淡了**「构建人类知识图谱」**这一核心愿景 | 明确三层关系：**愿景是构建内核验真的人类知识图谱**；维特根斯坦「万物皆有逻辑结构，凡可清晰言说者皆可形式化」解释**为何**数学与量子物理等一切公理科学能共筑同一张知识图谱；不可明确验证之含糊问题则按准入边界留在图谱之外 |
| **2. 现网字母序截断隐藏了量子物理与数论** | 主站拥有超过 180 个真实学科，其中 `quantum-information`（量子信息）、`mathematical-physics`（数学物理）、`statistical-mechanics`（统计力学）、`number-theory`（数论）、`probability`（概率论）、`topology`（拓扑学）均有大批量真题与结题铭牌（如量子仪器 Choi 迹判据 `9AA0` 已证、广义 Bell 基局部酉等价 `6A24` 已否证、有限玻色扇区最大特征值 `8C6E` 已证） | `/api/v1/problems/subjects` 与 `/api/v1/problems/tags` 未聚合真实题数，仅按字母序/拼音序截断前 100 项（英文止步于 `linear-optics`），导致 `M–Z` 的**量子信息、数学物理、统计力学、数论、拓扑、概率**在接口中被截断；0 题的计算机种子标签反而排在前面 | 后端聚合真实就绪题数 `problemCount` 并经 Verus 证明「有真实数据的学科（`problemCount > 0`）严格优先且按题数降序排列」，让题库筛选抽屉直接呈现主力数学与量子物理学科，彻底终结字母序截断与 0 题种子污染 |
| **3. 首页堆叠标签统计与重型星谱导致视觉过载** | 首页已有三维星盘 Hero、60 格人类知识图谱疆域刻度、Agent 快速接入、四幕机制与热门待探未知节点 | 在首页额外塞入学科标签题数统计条和五领域交互星谱，导致首屏信息拥挤、重点分散 | **首页彻底减负**：移除首页学科标签统计条与首页星谱组件（首页零额外 `/api/v1/problems/tags` 请求）；跨学科形式化实录 `LogicSpectrumAtlas` 仅保留在深度阅读页 `/{locale}/story`，并去掉琐碎数字角标、仅展示确有真题的数学与量子物理等版图 |

### 9.2 升级战略定位陈述（Positioning Statement）

- **中文定位陈述**：面向数学家、量子与理论物理学家、形式化研究者及 AI 科学推理构建者，**Lean4Human** 是**共同发现未知命题、构建由机器内核验真的人类知识图谱与发现账本**。万物皆有其逻辑结构——正因逻辑是数学命题（数论、组合图论、代数几何与分析）与自然物理定律（量子信息、贝尔非局域性、哈密顿对称谱与统计力学）及一切清晰公理科学的共通骨架，散落在文献中的知识得以在精确溯源、随机盲审校图与离线 Lean 4 内核检验下，汇入**同一张人类知识图谱**，凝结为**冻结命题节点**与**四类有向知识边**（新辟未知节点、连通站内节点、锚定外部定理、建立主从推导链），以证明 `P` 或反例否证 `¬P` 刻下不可篡改的真值与多角色署名。
- **English Positioning Statement**：For mathematicians, quantum and theoretical physicists, formalizers, and AI scientific-reasoning builders, **Lean4Human** is the **open discovery ledger for building the kernel-verified human knowledge graph**. Because every intelligible structure has a logic—spanning number theory, combinatorics, algebra, geometry, and analysis alongside quantum information, Bell nonlocality, Hamiltonian spectra, statistical mechanics, and every axiomatic science whose claims admit clear statement—scattered literature is woven under exact source provenance, blind verification, and offline Lean 4 kernel assay into **one human knowledge graph** of **frozen `L4H-` nodes** and **four directed knowledge edges**, settling `P` or counterexample `¬P` with enduring multi-role attribution.

### 9.3 故事页专属「人类知识图谱 · 跨学科形式化实录」五大版图（Story Page Only）

交互组件 **`LogicSpectrumAtlas`（人类知识图谱 · 跨学科形式化实录）** 从首页撤出，仅作为故事页（`/{locale}/story`）宣言之后的深度实证画廊呈现，不堆砌标签数字角标，后台静默按 `problemCount > 0` 过滤并直连主站与预发站确有真题的五大科学版图：

| 真实科学疆域（Live Cluster） | 主站现网代表命题与文献根基 | 自然语言直觉盲点 → 冻结 `Target.lean` 内核裁定（`P` / `¬P`） | 实时数据联动 |
| --- | --- | --- | --- |
| **1. 量子物理与量子信息**<br>`quantum-information` · `bell-nonlocality` · `physics` | 有限量子仪器 Choi 矩阵迹判据（`9AA0` 已证）、广义 Bell 基局部酉等价性（`6A24` 已否证）、量子因果网络不相容测量与纠缠见证 | 物理直觉常默认「所有最大纠缠基在局部酉变换下等价」或略去算子完备归一化边界；化为酉矩阵与迹恒等式 `Prop` 后，内核既能证明普适量子判据 `P`，也能核验推翻直觉的精确反例 `¬P` | 实时读取 `quantum-information` 等物理标签 `problemCount`，直连站内量子物理真题 |
| **2. 数学物理与统计力学**<br>`mathematical-physics` · `statistical-mechanics` · `integrable-systems` | 埃夫宁有限玻色扇区最大特征值猜想（`8C6E` 已证）、张量配分函数渐近指数、圆柱渗流与可积哈密顿流 | 粒子数与动量双重守恒扇区的谱界在散文推导中极易遗漏简并态或边界模态；冻结守恒约束后，内核严密裁定对称扇区上界与破缺反例 | 实时聚合数学物理、统计力学与可积系统真题数及站内最新样本 |
| **3. 数论与算术结构**<br>`number-theory` · `analytic-number-theory` | 约数和倒数阈值最小元（`9DD7`、`92FE` 已证）、Zagier 对合恒等式、分圆与模同余结构 | 有限数值验证往往掩盖大模数或合数伪素数反例；在 `Target.lean` 中固定量化域后，普适算术定律与首个反例分界一目了然 | 实时显示数论领域题数并展示站内数论真题 |
| **4. 组合、图论与代数对称**<br>`graph-theory` · `combinatorics` · `group-theory` · `algebra` | 德萨格图阿贝尔凯莱宿主结构性排除（`93CE` 已证）、排列模式 Wilf 等价（`B887` 已证）、李代数与群对称 | 图与群的构造常受隐式奇偶度或阶数阻碍限制；形式化不变量可在有限与无限族上同时给出存在性构造或结构性不可能证明 | 实时显示组合、图论与代数领域题数并直达真题 |
| **5. 分析、几何与熵信息**<br>`analysis` · `linear-algebra` · `probability` · `information-theory` · `topology` | Monkman–Sirker 构型熵端点极小值猜想（`6AF4`）、算子迹范数与凸优化半间距稳定性（`7454` 已证） | 连续不等式与熵泛函极值对凸性区间、边界测度与维数极其敏感；内核逐条校验分析假设，杜绝隐式跳步 | 实时显示分析、几何、拓扑与概率信息真题数并直达真题 |

### 9.4 「构建人类知识图谱」四层信息屋与诚实边界（Message House & Wittgensteinian Boundary）

1. **北极星愿景与哲学根基（North Star Vision & Philosophical Basis）**
   - **北极星愿景（中文 / English）**：**发现未知命题，共同构建内核验真的人类知识图谱。** / **Discover open propositions. Build the kernel-verified human knowledge graph.**
   - **跨学科哲学根基**：**万物皆有其逻辑结构；凡可清晰言说者，皆可以逻辑为共通骨架汇入同一张人类知识图谱。** / **Every intelligible structure has a logic; whatever can be stated clearly belongs in one unified human knowledge graph.**
2. **首页首屏与克制布局（`HomePage.tsx` · `messages/*/home.json`）**
   - **眉标（Eyebrow）**：`Lean4Human · 构建机器可验的人类知识图谱` / `Lean4Human · Building the Verifiable Human Knowledge Graph`
   - **主标题（Headline）**：`发现未知命题，共同构建内核验真的人类知识图谱` / `Discover open propositions. Build the kernel-verified human knowledge graph.`
   - **首页聚焦五段结构**：Hero（无学科标签统计条）→ 命题账本与 60 格「人类知识图谱疆域」刻度 → Agent 快速参与 → 从原作到人类知识图谱的四幕 → 热门待探未知节点与铭刻发现；跨学科星谱仅置于 `/{locale}/story`。
3. **两条维特根斯坦式诚实边界**：
   - **可言说之门槛（清晰封闭命题准入）**：只有能完整固定为单一封闭 Lean 命题 `P`（证明 `P` 或 `¬P` 即可完备回答原问）的科学断言才进入人类知识图谱；意义含混、判据未定或不可检验的提问留在图谱边界之外。
   - **逻辑必然与经验世界之别**：内核检验的是「给定公理、希尔伯特空间算子或数学假设下的必然推论（`P`）或逻辑反例（`¬P`）」，物理实验对自然常数的测量与文献历史首创归属各自独立记录、互不混淆。
