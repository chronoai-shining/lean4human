# Lean4Human 证明模板与网站契约 v1

**未经用户对具体变更的显式授权，任何人或 Agent 都不得改变此契约。** 新增、删除、改名、改变字段含义、放宽验收、更新固定版本和修改保护机制均适用。兼容性检查通过、拥有管理员权限、PR 获批、紧急恢复和依赖升级都不能代替授权。保持接口不变的内部实现改进沿用普通流程。

本文是两仓的共同约定。[验收样本](../api/tests/fixtures/mathesis/template-contract.json)固定当前输入与网站必须识别的能力，供网站的 `new_topic_accepts_the_current_template_registry` 读取。运行时仍由[网站准入实现](../api/src/provisioning/target.rs)中的 `PAPER_POLICIES` 逐版本判定。样本来自[模板 035c28e](https://github.com/the-omega-institute/lean4human-prover-template/tree/035c28e70d311fd212290db1dc59797ef7c96935)和[网站 91c4f5f](https://github.com/the-omega-institute/lean4human/tree/91c4f5f832a3ff78b9ac29e2e14aa83bce18c3f0)。这两个提交标识制定 v1 时的依据。新仓仍按本次创建固定实际提交和树。

两仓的数学验证只接受一个冻结的闭合 Lean 命题 `wishpool_target_prop : Prop`。投稿提交 `wishpool_solution : wishpool_target_prop` 或 `wishpool_disproof : ¬ wishpool_target_prop`，产生对应的证明或否证回执。来源评审负责核对命题是否完整表达原问和验收条件。具名答案模式停止接入。 [既有决定](https://github.com/the-omega-institute/lean4human/issues/1038#issuecomment-7651870824)

## 参与者和结果

```text
模板 main -> 初始文件树 -> 网站 GitHub App -> 永久题号对应的题仓 main
                              |                 |
                              | 写 problem.json   | Actions 生成原稿、登记
                              v                 v
                         已签来源审核 ------> 已合并的单个目标
                                                |
题仓工作流 -> 签名完成事件 -> 网站回查原运行与产物 --+-- 证据齐全 -> ready
                                                +-- 缺证或冲突 -> 保留题号
证明 PR -> 同次验证计划、回执、内核日志 -> 网站核验 -> 证明历史与首解
```

| 交接 | 生产者交付的内容 | 接收方必须核对的结果 |
| --- | --- | --- |
| 建仓 | [公开模板](https://github.com/the-omega-institute/lean4human-prover-template)的默认分支 `main`、根树、`README.md` 和下列初始化输入 | [网站](../api/src/provisioning/github.rs)固定模板身份、提交及树。只认本次创建且根树匹配的公开仓。仓名等于永久题号，记录仓库与安装数字 ID。 |
| 初始化 | 网站向已核验的题仓提交一份公开的 `problem.json`。模板预留生成路径，提供空登记、两份应答和生成工作流 | 题仓重新绑定登记和两份应答中的仓名，保留原环境。网站核对原仓、原树和签名。 |
| 冻结 | 题仓 Actions 写入根 README、`lean/preparation/portal-publication/{README.md,Target.lean}`，有登记时同时写目标，再用原稿提交和摘要登记准备目标 | 题仓提交必须保留冻结 Lean 字节和来源。空登记、`preparing` 及缺少准入凭据的题不公开。 |
| 审核 | [网站](../api/src/provisioning/source_review.rs)绑定审核主体、原稿提交、目标摘要、维护 PR、base 和 head。提交 `lean/preparation/proposition/{proposal.json,audit.json}`、`lean/targets/proposition/Target.lean` 和登记 | 题仓按 `mathesis.paper-target-proposal.v1`、`mathesis.paper-target-audit.v1` 核验。网站核对 `Paper contribution checks`、必要步骤和受保护合并结果，保留实际合并 SHA。 |
| 准入 | 题仓发布 `paper-elaboration-<合并 SHA>`，附 `admission.json` 与 `elaboration.json` | 网站按下节核对后将单一目标 `proposition` 与题目 `ready` 原子写入。通过审核本身不产生证明结论。 |
| 解答 | 题仓 PR 交付验证计划、回执及原始内核日志 | [网站](../api/src/proofs/receipt.rs)核对提交、环境和数学证据，记录 `proved` 或 `disproved`、PR 作者及原运行。合入资格另按[首解规则](catalog.zh.md#查询固定目标的已验证证明及贡献者)判断。 |

## 单文件初始化与校正

生产题仓使用 `the-omega-institute/lean4human-prover-template`。预发布题仓独立使用[预发布模板](https://github.com/the-omega-institute/lean4human-prover-template-staging)的 main，数字 ID 为 `1494331159`。两仓共享受保护路径，各自按仓名、PR 和提交坐标授权。GitHub Generate 没有分支参数，预发布验证无需改动生产模板。两份模板中初始工作区的上游登记保留正式模板名，生成时重绑到题仓自身。存量题仓沿用创建时记录的来源。

1. 网站固定官方模板的实际提交和树。受保护的 `.github/problem-input.json` 是单行 `{"schema":"lean4human.problem.v1"}`，以 LF 结尾。它与 `.github/problem-input.cjs`、`.github/workflows/layer-lean4human-problem-input.yml` 必须都是普通文件。三者都没有时沿用原版网站写入流程，按原登记追加必要文件。组合残缺、版本未知、树不完整时停止。已创建题仓始终使用自己的初始树。兼容的模板升级无需在网站更新生成器摘要。
2. 正常创建由门户调用一次 Generate。网站核验题仓、登记 webhook 和配置 Pages 后，用仅限该仓的 Contents 写权限向 main 提交一次 `problem.json`。门户初始化不调用 GraphQL。令牌、配置、读取、题仓 Actions 提交及正式审核分别计量。有登记时 Actions 用两次带预期 head 的签名提交，将第二次登记指向第一次原稿。无登记时只写原稿。
3. [编码器](../api/src/provisioning/problem_input.rs)只公开版本 `schema`、仓名 `repository`、父提交 `base`、原树 `templateTree`、题名 `title`、题面 `statement`、来源 `source`、假设 `assumptions`、原始 `lean` 和可空的 `paperCitation`、`registration`、`manuscript`。登记只含 kind、authors、locator、priorCredit、value 和 reading。私有账号、替换申请人和授权凭据不进入题仓。原稿保留模板指南或论文引用。
4. 首次输入的父提交必须是原始模板提交。校正要求旧登记、原稿和文件一致，输入携带旧原稿 `previousRevision`，PUT 比对旧文件 blob。仅更新内容发生变化的文件，题名变更保留 Lean 字节，换题后重新审核。GitHub Contents 不提供分支 head 原子条件，收到提交后还须核对唯一父提交，冲突不得认定成功。
5. [网站验收](../api/src/provisioning/verify_generation.rs)核对已签名的 App 输入和 Actions 原稿及登记、唯一父链、同仓 main 推送、同次成功的生成任务和步骤、输出路径及字节、登记中的原稿提交和摘要。签名 webhook 仅触发回查。只有核验成功才以版本条件保存原稿和运行凭据。来源审核、维护 PR 与正式准入仍独立执行。
6. 题号和输入意图写入 MongoDB。授权失败尚未写入时可恢复，已发送但响应不明时保留原记录，按原提交、输入摘要和运行尝试回查。生成中断可在原运行重放，已签输出前缀逐文件一致才续写。缺证、失败或冲突不得改写已确认版本。

## 准备推送与正式检查

[Mathesis 84009d8](https://github.com/the-omega-institute/mathesis/commit/84009d86218d9cbd7ae39fa138402d8f2b212e07) 按题仓组织核对模板全名和数字 ID。`lean4human` 只接受生产模板（`1479728351`）和 `lean4human[bot]`（`363727369`），`lean4human-staging` 只接受预发布模板（`1494331159`）和 `lean4human-staging[bot]`（`366727284`）。仅当非 fork 题仓的 main 普通推送由指定 App 发送和签名，父提交唯一、文件清单只有 `problem.json`、登记未变且仍为空或准备中的匹配校正时，才按准备推送处理。其余情况保留完整证明作业。此判断不产生准入或证明回执。旧题仍按各自检查器版本和工作流摘要核验。

## 生成稿的证明归档

[Mathesis 4b61356](https://github.com/the-omega-institute/mathesis/pull/316) 按提交顺序核对来源审核之前的身份和文件。对应环境的 App 签名提交单个 `problem.json`，GitHub Actions 随后签名生成稿件并单独更新登记。校正输入须引用上一稿。归档时核对每一步的父提交、签名、文件范围及最终目标摘要。来源审核仍由该 App 合并。直接由 App 发布的旧题沿用原身份检查。

网站保留 84009d8 的独立工作流摘要。新模板同时固定登记、证明与归档工作流，旧题的运行和尝试仍按原版本核对。更新模板不会重放已有题仓的归档。

## 固定输入与证据

1. 新模板登记使用 `mathesis.paper-targets.v1`。仓名为 `the-omega-institute/lean4human-prover-template`，分支为 `main`，`targets` 是空对象，无 `primary`，`auto_merge` 为假。检查器 `harness_revision`、更新能力 `allow_solution_updates`、Lean 工具链与 Mathlib 提交见样本的 `registry`。禁止额外顶层字段。当前版本不在环境中预写 `libraries`。
2. `.github/workflows/paper-proof.yml` 与 `.github/workflows/paper-publish.yml` 的原始字节 SHA-256 分别对应样本的 `proofSha256` 与 `publishSha256`。两者、来源审核能力、上传步骤序号和上游解析方式须来自同一检查器记录。未知检查器不能初始化题仓。不得用修改摘要的方法消除不匹配。
3. 题仓向网站 `/api/github/webhook` 发送签名的 `workflow_run` 或 `pull_request` 事件。网站核实签名、安装及仓库身份，按运行编号和尝试次数保存并去重。通知只触发回查。按原仓、PR、base、head、工作流和同一 `run_id`、`run_attempt` 取正式结论及其必需产物。发布工作流另核对来源运行及保存步骤。禁止跨尝试拼接或凭步骤日志认定通过。
4. 准入 Release 必须由 Actions bot 发布，标签与目标提交一致且非草稿。`mathesis.paper-elaboration-evidence.v1` 绑定仓库、提交、检查器、演绎摘要、工作流、运行编号、尝试及链接。`mathesis.target-elaboration.v1` 的环境与登记一致，唯一目标摘要匹配，`closed_prop_guard` 为真。核对默认分支的正式运行成功。
5. 证明产物 `paper-proof-<PR 号>-<尝试次数>` 归属原上传窗口且名称唯一。核对压缩包摘要和 `plan.json`、`proof-output/receipt.json`、`proof-output/kernel.log`。计划与回执使用 `mathesis.paper-contribution.v1`，身份、唯一目标、输入、工具链和解答摘要须一致。核对 `lean-lake-comparator.v1`、沙箱、Lean 内核、Nanoda 与日志摘要。维护任务的演绎产物不得充当证明。

## 授权和发布顺序

[检查器](../.github/template-contract.cjs)列出两仓受保护路径。网站保护本文、验收样本、检查器及其测试和工作流。模板保护初始登记、两份应答、证明和发布工作流、输入声明、生成脚本、生成工作流和授权入口。文件改名、删除和模式变化同样受控。业务代码的行为由网站测试和题仓正式验收验证，未列入清单的代码仍须遵守本文。

网站的 `dev` 和模板的 `main` 要求 `Template contract authorization`。网站的 `main` 要求 `Template contract authorization (main)`，覆盖同仓 `hotfix/` 单发和 `release/current` 整批发布。生产 PR 由默认分支按实际 PR 和提交检查，必要时可按 PR 号手动补跑。

1. 变更前取得用户对具体差异的显式授权，在相应 Issue 记录范围、依据、存量影响、迁移和回退。没有授权就保持原版，不自行写授权值。授权不能跨仓复用。
2. 由有权维护目标仓 Actions secrets 的管理员按用户授权将仓库级 `L4H_TEMPLATE_CONTRACT_AUTHORIZATION` 设为单行 `OWNER/REPO#PR号@完整baseSHA..完整headSHA`。默认留空。用同一 PR 的当前坐标重新触发检查。变更任一坐标须重新核对。验完及时移除，撤销时重新触发检查并阻止旧候选合入。
3. 默认分支的 `Template contract` 工作流收到 PR 运行通知后，回查当前 PR。网站取默认分支的固定提交，模板引用固定网站提交。检查器对比分叉点和 head 的 Git 树，在实际 head 上为目标分支提交契约检查结果。旧 PR 或撤销授权时可在默认分支按 PR 号触发该工作流。授权缺失或不符、证据不完整、检查缺失时禁止合入。普通题仓副本不运行此检查。保护清单按整文件判定，触及受保护文件的排版调整也要显式授权。
4. 授权后先升级网站，验证旧题和新输入，依次核对 dev、staging 和获准发布的生产版本。再按[兼容流程 #1092](https://github.com/the-omega-institute/lean4human/issues/1092)核对实际生产支持，最后启用模板。变更检查器时同步更新模板的固定引用。保留旧题创建时的验证器、工作流、目标、回执和维护历史。不得批量改写。
5. 取消或回退仍须在授权范围内。先阻止新仓采用不兼容模板，再恢复已验证组合，保留对已建题仓的支持。建仓结果不明时核对原创建标识和树。待验或缺产物时保留原题号、PR 和运行坐标，冲突时停止写入，失败、取消或超时不能通过。修复负责仓后沿原题核对新提交和同次证据，重复投递不得覆盖已确认结论。
