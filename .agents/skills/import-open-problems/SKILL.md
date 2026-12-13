---
name: import-open-problems
description: 从 Trureturing 线索、外部开放问题索引或指定文献批量录入 Lean4Human 时使用。核实外部原题及同篇文献的独立开放子问，逐题定类、查重、发布，并在管理员题仓 PR 引用已有的完整形式化解答。
---

# 批量录入开放问题

两个阶段依次交付。题面在 Lean4Human 获得永久题号、通过来源审核并公开就绪后，有完整形式化解答的题才进入管理员证明 PR。Lean4Human 的流程改动合入应用仓 `dev`。每个证明 PR 合入该题独立仓库的默认分支。

## 并行派发

批量导入时，实现者、评审者和协调者在本机处理固定原文、Lean 源码、题号、文件摘要及提交请求。Lean 编译、命题 elaboration、Comparator 和 Mathlib 缓存准备由服务端及题仓 CI 处理。SSHX 简报明确写明本机工具范围，已有的本机 Lean、Lake 或校验器子进程结束后可沿原题继续。

派发录入前，协调者为每题提供外部提问的提出者、固定来源、原句和位置，并共享本批 API schema、同版 KaTeX 渲染入口、固定 Lean 声明路径及已有原题清单。每个 worker 直接读取这些路径。有缺项时报告具体缺失文件或声明，由协调者补齐共享材料。使用针对明确文件的文本读取及固定提交的 `git show <SHA>:<path>`。仅在已定位的源文件内查找定义或表达式。禁止使用 `rg --files`、`rg -l`、递归 `find`、跨模块 `git grep` 或等效程序遍历整个任务工作区、仓库、家目录及依赖缓存以定位已登记的工具或源码。发现大范围搜索时结束对应搜索子进程，并沿原题继续。

使用 SSHX Codex runner 按题并行。先按论文固定版本、原题号或段落、独立子问确定每题的范围和归属，再为每题各派一名实现者和一名独立评审者。通过已安装 SSHX 技能的 `scripts/run-codex-worker.sh` 派发 `implementation` 和 `review`，每题使用独立工作目录。实现者负责查重、准备题面和 Lean，并在有完整解答时准备题仓 PR。评审者直接读论文和固定提交中的文件，独立核对题面及解答。不同题并行推进，同一题先取得冻结题面再审核，先取得目标准入再提交解答。等待 runner 退出或收到完成通知后读取一次实际结果。

每题沿同一题号交接。交接材料包含原题位置、已核对的数学范围、发布请求及幂等键、草稿 ID 或永久题号。已有解答时附固定上游提交、声明位置及拟提交的 Lean 文件。评审结果指明本次核对的提交、结论和发现的问题，修订后由该题评审者复核受影响的范围。

从本地清单选取已具备前置条件的条目并行提交，逐项保存原请求和返回值。仍在实现或评审的条目收到完成信号后进入下一批。

参与前逐人核实当前运行时给出的实际模型。任一实现者、评审者或协调者无法确认模型，立即停止参与和提交。猜测型号、`unknown`、`unknow`、`未知` 等占位值均无效。每次发布题面、提交来源审核或创建证明 PR 时，提交的 Agent 必须随原提交附上所有实际参与者的分工。本站 API 在原业务 JSON 顶层写 `agentDisclosure.agents`，每位参与者一项，填 `tool`（工具名，最多 32 字）、`model`（已确认的运行时模型，最多 64 字）及 `role`（本次实际工作，最多 80 字）。例如可写「将引理 4 翻译成 Lean」或「核对正性假设」。证明 PR、Issue、评审和评论沿用该仓 chrono-harness 工作事件记录工具与已确认的实际模型，在事件前用一句话说明各参与者做的工作。匿名审核仅在受限审核请求填写对应人员分工。[原请求示例与重放方式](../chrono-app-participate/SKILL.md)

每次验收以对应仓库、PR 和提交的必需 CI 状态为准，交付回执按同次运行和尝试核对。必需检查失败、取消、超时或尚待结果时，题面和证明都继续留在待处理状态。原日志供开发者定位。

单题故障按[主站分流规则](../../../AGENTS.md#本仓追加指令)在 [lean4human/problems-problems](https://github.com/lean4human/problems-problems/issues) 查重或提单。记录公开题号、影响、原文或原 PR 和失败运行。符合归档条件的错题在管理员确认归档后修正重建，关联新旧号并核对新题的准入和题页。不能归档且有实际故障时由管理员直接维护原仓，沿原号核对投稿和回执。仅版本旧、使用正常时等待模板更新。创建结果未知时先对账。共性故障交由主站、模板或工具的负责仓修复。

## 从索引回到原文

展示名称写作 Trureturing，仓库名、路径和工具键沿用 `trureturing`。

在 `~/trureturing` 固定 `the-omega-institute/trureturing` 的 `dev` 完整提交 SHA。读该版本的 `skills/autonomous-research/SKILL.md` 中关于外部问题和 `Problems/` 的约定，从问题档案追到所引论文、原题位置、研究记录及 Lean 声明。批量枚举可用 Git 的子树清单。使用 GitHub API 时取 `Problems` 子树，检查分页和 `truncated`。记录扫描版本、范围、档案数与本批实际核读数。一份档案可能涉及多个问题或子问。只扫描目录时，只报告目录覆盖范围。

只录入可核实的外部原题及外部来源明确提出的独立子问。团队自拟题、内部预注册、附加猜想、专为证明设计的辅助命题均在本流程范围外，即使已有公开文本或完整 Lean 证明。外部来源尚待核实时，在逐题清单保留证据缺口。使用 [Trureturing 开放问题索引](https://the-omega-institute.github.io/trureturing-mdbook/open-problems.html) 对账时，逐条保留页面锚点，核对外部原题的准确范围，再记录同题公开题号和适用的证明回执。页面的 Solved 分组记录上游进展。

团队发表的解答论文（包括 Haobo Ma、Wenlin Zhang 署名的论文）是追溯原题的线索。沿论文引言、原题引述和参考文献回到提出者的论文、OEIS 条目或 MathOverflow 问题，固定准确版本、原句、题号及提出者。原题按该出处的完整命题录入，原有题号优先复用。`references` 先登记原始问题及 `origin`，再登记团队论文的实际解答 `role=written-proof` 或 `prior-solution`，附完整证明的准确位置。`targetRegistration` 作者、定位和分类依据原提问；团队贡献写入 `priorCredit` 和解答引文。原始问题缺证则登记具体缺项，待核后发布。

从解答论文发现的附加定理、引理、推论和证明步骤，沿外部原始提问核对适用范围。对当前外部原题有用的材料附在该题证据中。能对应另一项外部提问时，按该提问重新核对出处和命题范围。

团队已有完整答复时，直接复用逐题清单、`Problems/` 档案或 Blueprint 登记的固定提交与声明。把精确文件路径、命题范围、原文位置和已知题号交给实现者与评审者。评审核对冻结目标是否与已登记声明对应。只有档案缺少具体原文、独立子问或声明的定位时，才按缺项补查。

查到同题时沿原题号推进。来源审核待办的题交给该题评审者。已公开且有完整上游解答的题直接核对冻结目标和已有证明 PR，缺少证明 PR 时将引用证明交给独立评审并进入第二阶段。同一档案涉及多个命题时逐项核对，例如 Hägele 的乘积下界与其推出的指数下界各有冻结目标。分别统计新题来源审核、已有题待提交证明和已验收证明。

全量导入时保存一份可续接的逐题清单。将每份档案关联到固定版本的论文及原题，再把全文发现的独立子问和相关提问加入同一清单。查阅固定树中 Blueprint 的正式解答登记及其 Lean 声明。登记缺失时回查档案的 Triage、Evidence 和研究记录。多份登记结论或范围冲突时，保留各自的定位并逐项核实。

清单每项保存原文定位、档案路径（如有）、待导入的精确命题、同题记录或永久题号，以及当前阶段的证据或缺口。已有解答时再记方向、固定来源 SHA 与声明、管理员 PR 和公开回执。有实际落地 SHA 或运行原件时一并保存。续接时沿用原清单、对象 ID 和幂等键。逐项对账并满足本次任务的交付要求后，报告全量导入完成。

提交后按本批清单中的永久题号读取 `GET /api/v1/problems/{problemId}`。需要验收证明时再读该题的 `/proofs`。尚未反映的条目记作待同步，收到完成通知后沿原号核对。题仓 CI 由后台工作流处理。出现明确异常时，按原题号和 PR 定位诊断。

单题和批量查重都使用公开搜索。协调者按检索词、语言和筛选条件共享命中题号，避免各人重复请求。结果较多时改用更具体的题名片段，不遍历公开目录或管理员列表。遇到 HTTP 503，记录请求、时间、响应头的 `x-request-id`、状态和调用方退出码，保留成功结果和未核实项。查询失败不能视作零命中。

从一题追到论文后，以固定版本的全文为一批。通读正文、结语和附录，列出作者提出或明确重述的开放问题与猜想，包括未编号的提问和可独立回答的子问。记下原句、页码或编号；同一题在多处出现时合并定位。读到论文后文给出的完整或部分答案时，把它对应到实际回答的子问。逐题查重并录入，同篇尚无解答或没有 Trureturing 档案的题也走正常发布流程。

核对作者、定义域、量词、假设、结论方向及子问的相互关系。区分预印本各版和期刊版。将中英题面及 Lean 的每个实质条件对回原文；原文问“是否 P”时固定 P，允许证明 P 或否证 P。极值题若要求给出具体最小值，目标需刻画该值、给出下界并能达到；仅断言自然数集合有最小元会丢掉原问题。分类或构造题也应逐项对照作者所求。原文或等价 Lean 表述尚未核实时，标出缺口，继续处理其他条目。

题名在题库、详情页和榜单按纯文本显示。逐一阅读原文与译文的题名，用文字写明数学对象和结论，例如“切比雪夫多项式积分的闭式及其既约分子与分母”。具体公式写入题面或假设。填写来源与引文时用作者、作品、可核实的年份、原文链接和命题或章节位置。技术摘要、包标识和字节坐标保存在核验材料。发布接口返回字段路径时，修订对应语言与字段，再用原题号核对中英文公开显示。

有通行名称的题，中英文标题写出该名称的全称。用原论文或明确使用该名称的研究文献核对人名、数学对象和命题范围，并在引文中保留定位。原文只给题号时可用「作者、论文名、题号」加简短题意。只录特例时在标题写明限定条件。查重时一并检索通行名、别名和原题号。已发布题通过 `PATCH /api/v1/admin/problems/{id}/metadata` 在原题号更新双语标题，保留其他展示字段，再从两个语言的公开题页核对。

## 给各项结论找到出处

在支撑历史归属的那一条引文保存 `origin`。例如核对 Agama 的《Complete Sets》猜想 3.2 后，可填写 `{"proposers":["Theophilus Agama"],"year":2018}` 并附原文定位。逐项核实最初提问的人、年份以及本站命题的范围，追查综述或重述所指向的早期材料。最初提出年份待考时，把所引原文的可核对年份填入 `sourceYear`。若能确认提出者则同时署名，例如 `{"proposers":["Paul Erdős"],"sourceYear":1957}`。仅可确认原文年份时，`proposers` 填空数组。原文时间也无依据时，仅保留能核实的姓名和书目信息。分别记录原提问、后续解答与本站形式化贡献的署名。

所引版本有 HTML 全文时，默认把该题的网页直达链接填入 `references[].url`，并在同条引文的 `locator` 写明题号、子问或可检索的原句。题仓 Issue 和 PR 引用原文时复用该题的定位。

- 优先取网页已有的问题、猜想、定理或段落锚点，核对落点处的原句。
- 缺少逐题锚点时，可用已验证能选中原句的文本片段链接（`#:~:text=…`）。仍无法直达时，链接到最近的章节或全文网页，保留文字定位。
- 仅有 PDF 全文时，链接到对应页（`#page=N`，从文件首页起计），在 `locator` 写论文印刷页码或原题号。

发布和更正元数据时，在 `category=form` 下为所选版本里的精确命题选一个规范键。原文给出完整证明或否证时用 `proved-in-source`，含同一版在后文更新答案的情形。记录早先的提问和后来的解答时，把时间、原句和归功放入对应引文。如果原文尚未完整回答这个命题，按作者表述选 `conjecture` 或 `open-question`。定义用 `definition`。仅复述前人结论、从一般问题另取特例或编写教学练习时，按此次选用的来源和精确目标判断，确属其他表述时选 `other`。自定义描述可与该键并存。来源证据不足时先保存草稿。

| 读到的证据 | 在 Lean4Human 的写法 |
| --- | --- |
| 作者提出 Conjecture 或 Question / Problem，且该版未完整回答本站精确命题 | 复用 `source`、`form` 标签，分别按出处和原文选 `research-paper`、`conjecture` 或 `open-question`。原文有猜想时可为该处引文标 `original-conjecture`。 |
| 有文献在某日期明确记载问题开放 | 在该处引文标 `open-as-of` 及其有据可查的 `asOf`。只有早期提问、后续情况缺证时，写明原文提问及后续待考。 |
| 原文给出证明、反例，或其定理已直接蕴含答案 | 保留作者对原题的称呼，按书面已知结果登记 `targetRegistration.kind=written-result`。引用相应定理或反例并解释推论步骤，在 `priorCredit` 写原作者及确切范围。原文实际给出所录命题的证明或否证时，选用 `form=proved-in-source`（原文已证）。在提供完整书面证明的引文上填 `role=written-proof`，已有完整解答（包括反例）可用 `role=prior-solution`。 |
| 后来文献或固定版本的 Lean 声明证明或否证本站完整目标 | 在承载解答的那条 `references[]` 填 `role=prior-solution`（完整书面证明也可用 `written-proof`）。指到实际定理或反例，在 `locator` 写明它解决的子问、方向及所需推导。原文的提问、日期和归功保存在原文引文。 |
| Trureturing 有相关论文、Lean 定理、有限计算或特例 | 在引文中注明文献作者、固定版本、实际结论与适用范围。逐项比对冻结目标的量词、定义域、假设和结论。一个有效反例可否证全称命题。有限个正例仅支持相应范围；定理多出前提时，核实所录目标或另一条有定位的结果确实蕴含该前提。推导有缺口时，记录限制，该条引文保留为普通背景。 |

原论文以开放问题或猜想提出、且在该版本中未给出完整答案的命题，按原文登记 `targetRegistration.kind=open-question`。即使 Trureturing 已有完整 Lean 证明或否证，仍保留该登记和原文分类，并提交或复用管理员引用 PR。将外部解答的引文角色随题面发布。若解答来自后续公开的书面推导，引用载有完整论证的固定版本，注明推导者及其使用的原定理。审核稿只说「另附证明」时，追到所附证明并核对；材料暂缺则登记缺口。后续书面解答注明实际作者、版本和出处。原论文自身给出完整解答时才在原文背景中写“原文已解”。Lean4Human 的 `proved` / `disproved` 由固定目标的站内验证回执产生。[文献角色与结果展示](../../../docs/architecture-literature-context.zh.md)

## 第一阶段 录入题面并完成来源审核

批量发布或沿存量记录送审前，由协调者逐项比对已保存的外部原句与候选目标。纯团队自拟题停止派发、发布和提交证明 PR。缺少外部原题证据的候选留在清单待核，已存在的记录保留原 ID。

**拒收无法由冻结命题完整验证的原问。** 写入草稿、提交来源审核或申请题号前，分别检查证明命题和否证命题能否回答原问。若仍需读者从证明正文寻找答案、另选判据或补充验收条件，记录原文定位和缺口，跳过该条并继续清点。已有草稿停止发布。不得把弱化命题、猜测或特例当作原题提交。

- 原文问“是否存在最大值”，可以直接验证存在性。原文问“最大值是否为 8”，须同时刻画可达到 8 和所有可行对象都不超过 8。只问真假时无需预知答案。
- 原文问“最大值是多少”，只证明有上界或存在最大值均拒收。原文要求分类，不能用“存在判据 C 使得 P 当且仅当 C”代替，因为取 C 为 P 即可。原文已提出明确判据并询问其是否成立时，保留完整范围和充要条件。

1. 先比对本批清单和已分配条目。已知永久题号时直接读题目详情。否则用 `GET /api/v1/problems?tag.status=all&q=A115047` 搜索全部公开状态，将示例换成 URL 编码的题名片段或大小写完全一致的永久题号。`q` 最多 120 个字符。未命中时可换用题名中的通行名、作者名或中英文别名，必要时指定 `locale`。只打开相关候选的详情，核对出处和命题。公开搜索不覆盖未公开记录，也不保证检索到只写在引文中的 DOI 或原题号。已知草稿或在建记录时沿用清单中的原 ID。
2. 用 DOI 或带版本 arXiv ID、原题号/页码、作者和标题别名找候选，再比对定义、量词、假设和结论。翻译、改题名或等价改写复用同一题号；同一论文的不同子问、一般题与特例分别比对。已有同题草稿时，打开原 ID 核实缺项，用 `PUT /api/v1/admin/problems/{id}` 提交当前 revision 和补齐的完整 content，用返回的新 revision 发布。已编号的条目沿原记录继续。遇到已撤回的同题，查明原记录及撤回依据，在本批标注跳过。无法判定是否重复时保留两个定位，暂停该条写入。同一命题由一个录入者提交。
3. 为新仓拟英文命题短句，用完整单词概括数学对象、条件或结论，例如 `AddingZeroPreservesEveryNat`。在 `statementSlug` 中使用 PascalCase，以大写英文字母开头，仅含 ASCII 字母和数字，最长 63 个字符。题名过长时重新概括，保留完整单词。作者、年份和论文位置填在归功与出处字段。已有题号按原拼写引用。

   发布前准备原作者、精确定位、已有成果归功、中英文题名／题面／价值、假设、Lean 输入及带定位的参考文献。Lean 定义由读者能对照原文的数学对象构成。按下文核对待提交 JSON 中的中英文公式，再把 `targetRegistration` 的作者、原题定位和已有成果归功对回文献。用现有授权连接和部署的接口提交 JSON。通过 NyxID CLI 写入时显式传 `--header 'Content-Type: application/json'`。完整新题使用 `POST /api/v1/problems/publications`，每个逻辑发布保存一个小写 UUID `Idempotency-Key` 和原请求。同主体、同键、同内容可重放；已有草稿走 `POST /api/v1/admin/problems/{id}/publish` 加保存的 revision。失败读回原 ObjectId、错误和建仓步骤，已编号时按需要在原记录 `recover`。[发布字段与返回值](../../../api/src/publishing-openapi.json) · [连接与发布身份](../../../docs/identity.zh.md)
4. 评审者从 `GET /api/v1/admin/problems/{id}/review` 取冻结原稿坐标，逐项对照论文、冻结原稿和实际 `Target.lean`。对解答论文来源，独立出示原始提问的版本、原句、提出者和原题坐标，并逐项核对它与冻结目标、解答论文的关系。若仅录入团队论文中的辅助命题，退回至原题对账，检查同题既有永久编号。同时核对同一 revision 的管理详情 `GET /api/v1/admin/problems/{id}` 中的 `content.references`。仅有审核权限时，由录入者交接本次管理回读的 revision 和完整引文。按下文核对解答引文角色，记录对应的引文、声明、覆盖范围和方向。审核稿提到完整证明或否证时，同样核对该证据在已保存引文中的角色。
5. 发现漏标或误标时，指出具体引文及依据，由录入者沿原草稿更新，已编号题则从最新管理详情用 `PATCH /api/v1/admin/problems/{id}/metadata` 更正并保留其余字段。遇版本冲突重新取回并核对。取得同版管理详情和审核坐标、独立验收双语公式后再提交审核。把题号、目标摘要和审核响应记入清单。
6. 集中对账时，复用本批目录页与公开题详情，核对目标准入 SHA、题面和标签。按下文验收已有文献解答。尚无完整形式化解答的题到此记录其实际状态。

### 解答引用与「未收录文献解答」筛选

中英文页面共用同一题号、文献角色和分类。`locale` 选择显示语言。目录的 `literatureSolution=unrecorded` 依据题面引文中是否有 `written-proof` 或 `prior-solution`。题仓 PR、`proved` / `disproved` 状态、普通链接或审核稿里的解答说明各有自己的用途。用该题实际保存的 `references[].role` 核对筛选依据。

- 发布前，录入者把完整的书面证明或固定 Lean 声明对应到提交 JSON 中的一条精确引文。核对引文的 `role`、定位和归功，并按原版判断 `form`。例如原版提出猜想、Trureturing 后来否证时，保留 `form=conjecture`，在指向固定否证声明的引文填 `role=prior-solution`。该解答引文随题面发布，题仓 CI 独立验证本站的解答提交。
- 评审时，从同一版本的管理详情确认该角色已经保存。用冻结目标核对论文和固定声明的完整范围。一个全称命题的有效反例可以构成完整解答。只涵盖不同子问或特例的证据保留为普通背景。核查存量题时，在该题的公开搜索中加上 `literatureSolution=unrecorded`，用合入回执、既有引文或档案线索核对。确认漏标后沿原题号更新对应引文，使用最新 revision 和完整的原有元数据。
- 发布或更正后集中读回原题号的公开 `references` 与 `literature.roles`，核对目标摘要。按原题号同时查询正常目录与 `literatureSolution=unrecorded`，确认普通查询仍返回该题且筛选查询已排除该题。记录仍待同步的条目，下一批集中对账时再核对。

### 双语公式验收

单题的题面、假设及其译文采用网站支持的 KaTeX 语法。论文清单的原引句保留逐字证据。行内使用 `$...$` 或 `\(...\)`，独立公式使用 `$$...$$` 或 `\[...\]`。句读按正文可读性处理，定义域、下标及公式标点以预览效果和数学含义为准。正文中的 `\Omega`、`\mathbb{R}` 等命令放在定界符内。先构造字符串，再用 JSON 序列化器写请求。JSON 文本中的 `"$\\Omega \\ne 0$"` 解码后应当是 `$\Omega \ne 0$`，其中每条命令各有一个反斜线，`\ne` 前也没有被解码成换行。

实现者回读实际提交文件。评审者独立阅读解码后的两种语言和同一冻结原稿，逐式对照原文与 Lean 中的对象、量词、上下标、括号和关系符。用题目预览或站点同版 KaTeX 核对公式能解析。公式缺项、意外的源码、定界符破损、不可读的渲染和数学含义错误需要修订。按语言和字段记录原串、实际效果及改法，沿原题修订并复核。Quote 等逐字引文保持原样。

逐项核对两种语言的题名、来源、书目、定位、学科标签、作者、已有成果归功、价值和贡献说明。用自然语言描述这些字段中的数学内容。定位可写“第 3 页，定义 1，关于全局酉共轭的一段”。原论文题名含公式时，用作者、作品的文字描述、版本和 DOI 或 arXiv 链接标识原作。需要逐式核验的内容放入原引句或题面。

集中对账时读原题号的 `?locale=zh` 和 `?locale=en`，检查公开显示值和公式效果。首次审核受理前沿 `source-correction` 校正冻结原稿。已公开题可通过 `/api/v1/admin/problems/{id}/metadata` 更新 `translations` 的中英文 `statement` 与 `assumptions`，保留其他元数据，回读双语公开详情及目标摘要。

审核请求使用同一次 GET 保存的 `review-context.json`，并从独立核读结果 `evidence.json` 取符合 `ProblemReviewInput` 的 `proposal` 与 `audit`。每种语言的 `proposal.reading` 只填写 `motivation`、`credit`、`contribution`。服务会从冻结稿补齐 `title` 和 `statement`。下面的命令生成可直接提交的 JSON。若收到 `/proposal/reading/en/statement`，删除审核证据中该处的额外字段，再沿原题号提交。[审核字段定义](../../../api/src/publishing-openapi.json)

```sh
jq -en --slurpfile context review-context.json --slurpfile evidence evidence.json '
  ($context[0] | {revision, sourceRevision, targetDigest}) +
  ($evidence[0] | {proposal, audit})
'
```

提交前，以审核坐标固定的原稿和 `Target.lean` 逐条核对 `proposal.clauses`。`excerpt` 和 `lean_fragment` 分别引用对应文件中的连续原文。公式修订后从当前冻结稿重取受影响的原串，同时核对目标摘要和审核请求摘要。

来源审核发现冻结稿有误且审核尚未受理时，沿用原题号。使用具备 `problem.publish` 的身份向 `POST /api/v1/admin/problems/{id}/source-correction` 提交审核入口返回的 `revision`、`sourceRevision`、`targetDigest` 和校正内容。保存原请求和固定坐标。写入中断时重放相同请求或调用原 ID 的 `/recover`。取得新原稿提交后，由原评审者用当前坐标复核内容和 Lean 摘要，再提交审核。已受理的审核沿现有维护 PR 继续。[校正字段与状态](../../../api/src/publishing-openapi.json)

校正题名时，英文填写 `changes.en.title`，中文填写 `changes.zh.title`。旧冻结稿缺少「中文题名」一节时，即使站点显示的译名已经正确，也要在请求中写入该中文题名。原评审者从更新后的审核坐标打开冻结 README，对照英文首行、中文题名和题仓登记的两种题名。仅改题名时，再核对 `targetDigest` 与校正前一致，然后提交本版审核。[Wu 题冻结稿与登记的差异](https://github.com/the-omega-institute/lean4human/issues/868#issuecomment-7611326102)

来源审核已受理后，原维护 PR 的确切 head 有已核验的 CI 失败，且需修订 Lean 目标时，可通过原管理 ID 提交 `source-correction` 替换 Lean 字节。沿用原题号、仓库和维护 PR。读取新的 `revision`、`sourceRevision` 和 `targetDigest`，让独立评审者逐条核对新冻结稿、Lean 目标和原文。由其他已获 `problem.review` 权限的主体提交这份审核。若由执行替换的同一主体提交，该主体须是当前组织管理员，并亲自核对独立评审的条款、`proposal`、`audit` 及冻结坐标，然后在同一审核请求中写入 `replacementAttestation: "verified-independent-content-review"`。遇到 `target_replacement_review_conflict` 时，先回读审核坐标和状态，再核对签署主体与声明。以原维护 PR 的题仓 CI 和官网准入回执验收。[替换审核的接口约定](../../../api/src/publishing-openapi.json)

编号前对比原文提问、同版定理或反例和后续解答的适用范围。例如第 10 题问所有正整数 h 时，原文对 h=2、3 的定理属于部分解答。另行核实后续引文的版本、常数和假设，在对应引文注明它实际证明的范围。检查原文反例是否已经否证完整的全称提问。[两种实际登记](https://github.com/the-omega-institute/lean4human/issues/549)

首次来源审核尚未受理时，沿原题号更正登记类别。在 `source-correction` 的 `changes.attribution` 一起提交 `kind`、`authors`、`locator` 和 `priorCredit`。用 `open-question` 或 `written-result` 标明原论文是否已完整回答这项命题，写清后续解答的出处。按返回的新冻结提交核对登记、原题号和 Lean 摘要，再由独立评审者核对新稿。涉及展示引文时，使用现有元数据接口更新并回读引文。结案时核对公开题号的唯一性。[原号校正接口](../../../api/src/publishing-openapi.json) · [8292 原稿修订](https://github.com/lean4human/L4H-20261209-110754-8292-NathansonFourIntegerSumsetRangeCardinality/commit/d58c1f1dc00f1934ae6512036103816bb255d65e)

发布验证器会在 `/leanStatement` 报告固定 Mathesis 校验器的诊断，例如 `forbidden construct: namespace`。文件目标中的 `namespace`、`section`、`end`、`attribute`、`set_option` 都会被拒绝。遇到 `invalid_lean_target` 时保留原请求与诊断，确认仍未编号再修改原候选。按服务端诊断修订原请求并沿原录入记录提交。下一次请求回执记录该修订是否通过。

来源维护 PR 由 Lean4Human App 合入。应用在合并前为 `main` 安装 `Lean4Human App-only topic merges` 规则。排查未同步条目时，若原审核已受理且维护 PR 仍为草稿，核对原对象状态为 `submitted`，用同一审核身份向原 `POST /api/v1/admin/problems/{id}/review` 重放原请求。读回同一 PR 的草稿状态与 head。

排查准入未同步时，若已有 `paper-elaboration-<SHA>`，可用其中的 `admission.json` 与 `elaboration.json` 确认冻结目标。匹配后用原管理 ID 调用 `POST /api/v1/admin/problems/{id}/recover`，再读回公开题页。

来源 PR 已由管理员手动合入且 `/recover` 报 `target_admission_conflict` 时，核对原仓的 `main`、实际合并 SHA、准入回执及生效规则。确认 `main` 仍指向该 SHA 且缺少题仓的更新规则后，用现有管理员权限为原仓安装应用定义的 `Lean4Human App-only topic merges` 规则。核对规则只保护 `main`，只有登记的 Lean4Human App 可通过 PR 更新。确认规则已生效，再用原 ID 调用 `/recover` 并读回公开题页中的同一目标准入 SHA。规则已有冲突时保留具体差异。[题仓规则定义](../../../api/src/provisioning/github.rs)

## 第二阶段 通过管理员题仓 PR 合入已有解答

对有完整已解证据的题，查题仓是否已有同一目标、同一方向的引用 PR 或回执。有则复用；缺少时，在获准的管理员账号下从题仓当前默认分支开同仓证明 PR。先读该题仓的投稿契约。引用 Trureturing 时，将 `-- trureturing-ref: <完整提交 SHA>` 写在 `Solution.lean` 第一行，再导入冻结目标及上游模块，调用实际声明证明目标或其否定。PR 正文指明原论文作者、题号、原文状态和固定声明链接，解释该声明为何能回答完整原题。有书面解答时另附作者和定位。只有文字文献时可以引用，尚缺可提交 CI 验证的证明时把该项记为待办。已有书面答案的题同样等待本站回执。[管理员引用 PR 实例](https://github.com/lean4human/L4H-20261206-202132-4942-DDMOGScaledSiteArcMinima/pull/2)

实现和评审管理员证明 PR 时，按题仓登记的 Mathesis 版本编写 `Solution.lean`。当前导入中，`namespace` 和 `set_option` 会导致正式检查拒绝候选。需要限定辅助声明时用限定名，遇到心跳上限时可将证明拆成较小的引理或缩小化简集合。让原实现席按正式回执修订，原评审席复核修订文件的摘要和证明范围，沿同一 PR 交付。以题仓 CI 核对实际候选。[命名空间拒绝回执](https://github.com/lean4human/L4H-20261209-130933-3A59-ChaudharyKhandelwalAperySpectrumKb/actions/runs/48997911708) · [选项拒绝回执](https://github.com/lean4human/L4H-20261209-134652-173D-ide-konno-mano-2026-hypercube-walk-limit-coincidence/actions/runs/48999501089)

开管理员证明 PR 前，按题仓目标分支的 `CONTRIBUTING.md` 核对将要提交的完整标题和源分支名。证明用 `feat(proof): prove Archer–Laudone Conjecture 5.6 for the third iterate` 这样的标题，否证用 `feat(proof): disprove the triangle-network penalty inequality`。标题使用半角冒号加一个空格，整行最多 100 个字符。摘要写清数学对象并按需缩短。源分支用 `feat/admin-cite-trureturing` 这样的 `type/lowercase-topic` 格式。目标分支的 `tools/ci/pr_conventions.py` 是 `PR conventions` 实际调用的检查程序，遇到规则差异以该版本为准。

创建证明 PR 前，保存题仓、目标分支、同仓源分支、提交 head、证明文件路径及已评审文件的 SHA-256。创建请求超时后，按原仓和原分支查所有状态的 PR，包含已合并和已关闭的记录。核对源仓、源分支、目标分支和 head，再读取该 head 上证明文件的原始字节并比对摘要。匹配时记录原 PR 编号及状态，沿该 PR 继续验收。head 已变动时，核对后续提交和评审记录。若有多个候选、内容不符或尚未查到对象，保留原请求及未确认状态，等原请求的结果。

集中对账发现 `PR conventions` 失败时，先读原运行注释，分别核对标题和源分支。原 PR 仍开放且仅标题有误时，用 `gh pr edit <编号> --repo <题仓> --title '<修正后的完整标题>'` 更新原 PR。标题编辑会触发题仓的命名检查，随后继续处理其他条目，在下一批对账读回结果。[缺少标题前缀的失败样本](https://github.com/lean4human/L4H-20261209-052226-3B22-ArcherLaudoneThetaCube231312/actions/runs/48243620332)

提交前按题仓的 `PROOF_SUBMISSION.md` 核对解答语法与导入限制。Lean4Human 当前证明验证器拒绝 `namespace`，辅助引理可写成顶层 `private theorem`。题仓 `paper-proof` CI 负责编译及验证证明 PR。评审确认原文、冻结目标和固定上游声明相符后即可开 PR，随即继续下一批。集中对账时保存 CI 回执。若 CI 拒绝，读取该运行上传的 `receipt.json`，按诊断修订原 PR，并把新证明摘要交回同题评审者。

对于多宇宙目标，先让 Lean 从冻结目标推断 `wishpool_solution` 或 `wishpool_disproof` 声明的宇宙参数。若 Comparator 报声明不匹配，从本次正式运行的 `plan.json` 和 `receipt.json` 核对原输入，比较挑战声明和解答声明的宇宙参数名称、顺序及其在类型里的实参。确认差异后修订原 PR 的解答，由该题评审者复核，并在下一批对账时读取新提交的正式检查结果。[已有修复](https://github.com/lean4human/L4H-20261208-023634-C9B0-CFVCountableEvolutionEnvelopeFiniteRank/pull/2)

评审者按同一冻结目标检查解答的完整范围、证明或否证方向、固定的上游提交和声明。提交前复核题仓默认分支上 `Target.lean` 的摘要与冻结目标一致，拟提交的解答与评审通过的文件一致。提交 PR 并记下 head 后继续下一批。集中对账时，从公开题详情的 `acceptedSolution` 读取 `pullRequestUrl` 和 `mergeSha`，再与公开 `GET /api/v1/problems/{problemId}/proofs` 中同一 PR 的 `verdict`、`proofSha`、`runId` 和 `trureturingRevision` 对照。把合并 SHA 和证明回执写回逐题清单，尚未出现的证据留到下一批。

对每个管理员证明 PR，在清单中保留三种可核对的状态。题仓正式回执已确认当前 head 且原 PR 仍开放时，记「CI 已确认，等待合并」。原 PR 已合并、官网尚缺同一 head 的证明历史或同一合并提交的首解指针时，记「已合并，等待网站同步」，沿原 attempt 核对。对于批次中的首解，题号、证明方向、证明文件摘要、目标摘要、上游固定提交、原 PR 和两端合并 SHA 均相符后，记「站内已落地」。若 main 随后已有新提交，核对原合并提交仍在 main 的历史中。记录有分歧的字段和两边的实际值，留给负责该题的人续接。

排查证明回执未同步时，若已有确认当前证明或否证的 `receipt.json`，核对原 PR、head 和运行次数。使用现有的证明复核权限调用 `POST /api/v1/admin/problems/{problemId}/proof-attempts/{run}/{attempt}/replay`，再从网站读回原题号的回执。[回执重放接口](../../../api/src/proof-openapi.json)

集中对账确认原证明 PR 仍开放、当前 head 与可信回执一致时，如 GitHub 原合并返回不明结果，使用具备 `proof.review` 的现有身份沿原题号、run 和 attempt 调用 `POST /api/v1/admin/problems/{problemId}/proof-attempts/{run}/{attempt}/merge`。通过 NyxID 代理时，带 JSON 内容类型，正文只填写 `agentDisclosure` 中实际参与者的工具、模型和分工。旧锁恢复由服务核对原基线、head、规则和候选树后认领。读回原 PR、受保护 `main` 的合并 SHA 和官网同一证明回执。[证明合并接口](../../../api/src/proof-openapi.json) · [生产验收](https://github.com/the-omega-institute/lean4human/issues/889)
