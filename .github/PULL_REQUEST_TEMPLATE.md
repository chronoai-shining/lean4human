## 变更与关联事项

<!-- 说明谁会用到这项变更、解决了什么。Refs #编号 关联事项，Closes #编号 表示合入后完成。 -->

<!-- 涉及证明模板与网站的交接时，先读 https://github.com/the-omega-institute/lean4human/blob/dev/spec/template-contract.zh.md 。未经用户显式授权不得改变契约。授权依据记在关联 Issue，勿在 PR 中填写仓库密钥。 -->

## 验证与交付

<!-- 写出实际执行的命令或 CI 运行、观察到的结果，以及仍需合入、发布或由下游验收的步骤。 -->

<!-- 旧 PR 缺少 Template contract authorization 时，在默认分支按 PR 号触发 Template contract。核对结果属于当前提交。 -->

<!-- 涉及并发、故障恢复、关键路径性能或发布流程的复杂变更，合入 dev 前填写以下本地验收结果。用关联 Issue 链接预先约定的负载、故障和性能预算。附上候选 SHA、命令、退出状态与原始输出摘录或链接。 -->
<!-- 分布式变更按本地集群验收流程记录三个 API 端口、本机 NyxID 版本、跨副本操作、故障和恢复回读。注明匿名覆盖范围，勿贴密钥、令牌或 Cookie。 -->
<!-- 压力：输入规模、并发数、持续时间、成功与失败数。故障：注入位置、受影响行为、恢复后副作用。性能：计时起止、单位、阈值和实测值。登记可重复执行的场景，由该组件的必需检查复验。 -->

[复杂变更验收与上线流程](https://github.com/the-omega-institute/lean4human/blob/dev/docs/deployment.zh.md#从需求到预发布) · [协作规范](https://github.com/chrono-harness/chrono-harness-instructions/blob/dev/docs/contributing.md)
