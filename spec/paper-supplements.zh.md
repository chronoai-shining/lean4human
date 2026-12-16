# Paper 本人补交与作品 DOI

## 公开目录与订阅

扩展的文字查询先从索引选取作品，再逐一复核固定来源的授权和匹配条件。题名和引文按完整词或连续短语检索，连续中文按整段词元匹配。标识仍保留完整编号与版本。索引准备在独立后台运行，旧投稿、核验和目录不等待它。需要的索引不可用时返回 503，禁止退回无索引的文字扫描。网页区分查询失败与命中零篇。

原目录仍使用 `/api/v1/paper-works`。页面显式打开 `?discover=1` 后才读取 `GET /api/v1/paper-discovery`。在原目录继续投稿、校对、建题、计分或核实证明时没有扩展读写。停用时可以独立停止转发新增路径，保留登记结果和请求键。重新开放后用原补交键回读。

```text
访客 -> 公开目录 -> 已公开的固定来源 -> 同份资料的书目条件
                                  +-> 同一就绪题号的题目条件
       两者命中 -> 作品去重、精确总数、命中题号和可读来源
本人 -> 关注条件 -> 当前公开动态 -> 按事件去重 -> 本人已读位置
       取消关注 -> 保存新版本 -> 旧设备迟到的相反操作返回冲突
```

- 书目条件含 q、title、abstract、author、authorId、category、primaryOnly、workSubject、language、source、genre、msc、object、method。重复 author 要求全部署名匹配，authorId 只查指定 ORCID。署名由投稿者提供，格式有效不代表本人认证。同名检索不合并账号。按 workId、roundId 或 treeId 和 revision 限定来源。
- problemSubject、form、collection、background、contribution、problemStatus 要求同一公开题号同时满足。各标签组内部取并集。missing 可查缺作者、摘要、分类、出处、清单、题号或日期。facet 返回去掉本组选项后的作品计数，用 facetQ 和 facetCursor 找长尾。列表按 cursor 翻页，结果包含 total、nextCursor、works 和 facets。
- dateField 和 sort 的日期轴为 submitted、revised、collected、progress。from 和 to 是含首尾的 UTC 日历日期。未指明日期轴时先用日期排序轴，否则按首次提交。收录和进展不代表论文发表日期。详情 `/{id}` 延用筛选并提供原件、补充书目和命中题号的各处定位。原文、清单、证明分别沿自己的出处引用，单题成立不表示整篇证明。
- 每次检索从当前公开来源和题目重算命中与总数。进展只取与公开结论、题号和冻结目标相符的已验证裁决。缺少指定裁决字段时取同一目标最早的有效无题号回执。无效指针不触发这条回退。
- 每个命中类别内，默认顺序按作品 ID，四种日期排序按 UTC 日降序、同日作品 ID 升序，缺日期排最后。筛选和游标翻页都由 MongoDB 的 `paperWorkOrder._id_` 索引提供顺序。缺键时只补缺项再读，无法确认完整索引结果时返回 503。撤回后即使旧键仍在，下一次查询也排除失去授权的来源。
- 日期键按作品和实际日期共享，单篇的不同键数最多为该篇公开来源的不同日期数加一个未知日期。分面保留已选项，其余按公开标签键升序，每个不同的公开标签键只存一次。键从写入起 12 至 24 小时分批到期，由 MongoDB 异步清理，上限按保留期内出现的值计算。排序索引不保存计数、检索条件、游标、选中的未知标签或读者身份。
- 公开动态 `/api/v1/paper-discovery/updates` 可加 kind（collected、problem、proved、disproved）、day 和 locale。按 position 降序，时间无据时不进入指定日期或 XML。相同条件可读 `updates.rss` 和 `updates.atom`。只接收公开筛选，不能传入账户和私稿数据。新请求核对当前公开来源，已经导出的副本不受撤回控制。
- 本人 `GET /api/v1/account/paper-follows` 返回 version、filters 和 readThrough。单账号在 paperFollows 保存一份，初始版本 0。POST 带 expectedVersion 和恰好一个操作。follow、unfollow 为无问号的目录查询串，空串为全部公开作品。最多保留 32 个条件，不保存语言和分页。readThrough 只向前更新至本人最新一页中可见的 position。重复到达已实现状态返回 200，过时的相反修改返回 409。失联后先 GET 核对，跨设备不自动覆盖。本人 `GET /api/v1/account/paper-follows/updates` 仅接收 locale 和 cursor，按已保存条件汇合，正文返回对应版本和已读位置。独立于科研任务订阅。

见[需求](../docs/PRD-paper-discovery.zh.md)、[设计](../docs/architecture-paper-discovery.zh.md)和 [#1516](https://github.com/the-omega-institute/lean4human/issues/1516)。

投稿成功后，持原回执的本人可以单独补充书目。旧的清单、稿件、校验、核验、派单、题号、计分和作品地址都不依赖补交。网站只解析输入，不抓取外部内容。

```text
本人 -> 旧投稿成功 -> 原回执保留
  +-> POST 本人补交 -> 核实本人和固定原件 -> 按预期版本登记书目和请求号
  |                      |                   +-> 争号或版本冲突 -> 409
  |                      +-> 无权 -> 404     +-> 断线 -> 本人按请求号查回
  +-> GET 本人补交 -> 原件当前资料或原请求的回执
公开扩展 -> 按作品批读最新资料 -> 原轮次公开或该修订的根授权和章节仍有效
                                +-> 是 -> 仅返回该原件可见字段
                                +-> 否 -> 不返回字段、计数或标识
```

## 本人接口

使用现有浏览器会话或 NyxID 代理。POST 代理请求在顶层附 [agentDisclosure](../docs/PRD-agent-disclosure.zh.md)。GET 与 POST 均用 `/api/v1/account/paper-supplements`。整篇用 `roundId` 与原回执的 `sourceSha256`，分章用 `treeId` 与正整数 `revision`，不能混用。分章按指定的不可变修订保存，后续编辑不会继承旧资料。

- POST 带上述定位、本人唯一的小写 UUID `requestId`、`expectedVersion` 和 `metadata`。首次填 0，后续填本人当前资料版本。写入整份新资料，只有 DOI 省略或空白时保留原值。显式清除用顶层 `clearDoi: true`。
- POST 撤回用新请求号、原件定位和当前版本，另带 `withdraw: true`，省略资料和清除标志。历史回执仍可恢复。撤回不释放登记号。
- GET 以原件定位作为查询参数查最新资料。GET 单独传 `requestId` 查当次成功结果。200 返回 `requestId, version, workId`、相应原件定位、`metadata, withdrawn, doiRegistered`。撤回回执的 metadata 为 null。历史回执记录写入当时的结果。
- 400 为输入或原件摘要不符，404 为不存在或非本人。409 `paper_supplement_conflict` 表示过时版本、同键不同内容或不允许的更正。409 `doi_in_use` 不返回占用方。未知结果先按请求号回读，仍需恢复时仅以同一请求号和相同内容重放补交。不得重投原稿。更正内容用新请求号。

`metadata` 的字段均可选。题名 title、原文摘要 abstract、期刊 journal、类型 genre、语言 language、来源 evidenceUrl、首次提交 submittedDate、修订 revisedDate 和 doi 为字符串。日期为 YYYY-MM-DD，修订不得早于提交。authors 为原序的 `{name,orcid?}` 数组，ORCID 检查格式和校验位，不绑定账号。categories 保留原 arXiv 码，首项为主类。subjects 使用题库稳定键。objects、methods、msc 同为字符串数组。references 为 `{citation,url?}` 数组。链接限 HTTPS。预印本和期刊版另以带出处的条目记录，不据引文合并作品或占用 DOI。

## 可见性与持久化

DOI 接受裸编号、doi: 前缀和 doi.org、dx.doi.org 链接，按原作品解析器转小写裸编号。私稿只保存提议，公开后以新请求号和当前版本再次补交才参与登记。作品同号共用登记，只有登记所属的固定资料能改号或释放。公开读取只保留与当前登记一致且当时已登记的 DOI。整篇依照目录的轮次公开条件。分章沿用 [根公开授权](paper-tree.zh.md) 和全部固定章节的公开条件，暂停时排除分章。

`paperWorkIdentities` 用原 workId 做主键，按字符串 doi 建部分唯一索引。每个原件独立检查资料版本。本人请求号摘要在同一文档内用写入条件排重，跨作品由唯一索引裁决。当前资料、请求标识和登记号在 MongoDB 同一次条件写入中生效。替换前将已确认旧回执按本人请求键存入 `paperSupplementReceipts`，中断时旧回执仍可读。新请求不写旧集合，无 Redis、进程内队列或启动依赖。保留每次成功回执，当前文档按原件数和请求键数增长，受 MongoDB 单文档限制。实际容量与延迟待测。

## 书目检索

补交写入时按固定原件同步替换 `search` 中的字段键。搜索按名称指定 `paper_supplement_search_v1` 多键索引，只读取候选作品 ID。标题、作者、摘要、其他书目信息、引文和规范标识分开编码。字面文本先做 NFC 归一化、空白折叠和小写转换，保留连续一到三个字符的片段。ORCID 与出处链接使用规范标识。每类只写实际出现的键，六类合计最多 98,304 个不同键。片段相同或哈希碰撞可能产生额外候选。公开方必须重新核对原件授权、具体修订和完整匹配条件，再返回字段或统计数量。

扩展准备入口调用 `supplements::prepare_search` 建索引，按 `searchVersion` 缺失的索引范围分批读取旧记录，按作品 ID 和原请求数组核对并发变化后回填。缺索引、仍有未回填记录或文档空间无法容纳派生键时，文本和标识查询返回 503 `paper_supplement_index_unavailable`，不自动扫描整库。回执和原始投稿保留。
