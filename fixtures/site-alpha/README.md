# site-alpha —— 现场快照的精简回放样本

> 目录名沿用仓库惯例 `fixtures/`（英文 fixture），本文称「回放样本」：
> 它是**固定的输入帧**，测试里按顺序重放，不是你拿去比对结果的快照。

来源：alpha 站点 `10.168.0.97` 的 atlas 库（只读导出），导出时运行版本 **0.9.7-alpha**。
体量：10 个 VPC / 20 个云子网 / 13 台端侧主机 / 9 台云主机 / 38 个端侧地址。

配套测试：`crates/atlas-api/tests/site_snapshot_replay.rs`。

## 这是「输入帧」，不是「库快照」

原始 ingest payload **没有留存**（`ingest_job.payload_ref` 全为空），所以只能从落库结果反推。
但导出的不是当前状态，而是两层的输入：

| 层 | 来源 | 可信度 |
|---|---|---|
| `cloud.json` 的 VPC 列表、子网 CIDR、云主机与子网归属 | 库里的 `network_domain` / `network_segment` / `host_net_assoc` | 可信 |
| `cloud.json` 的**子网 → VPC** | 按 `network_domain.cidr` 的包含关系**重新推导**，不是抄 `network_domain_id` | 刻意不抄 —— 那一维正是出过错的地方 |
| `edge.jsonl` 的 IP / 网卡 / machine_id | `host_net_assoc`（agent 当时上报的值） | 可信 |

导出脚本会要求「每个子网唯一落在一个 VPC 里」，不唯一直接报错，不做猜测。

**为什么不能直接 dump 当前库当期望值**：现场此刻仍然是不对的（5 个云子网在
`default` 里、VPC 因此为空）。把当前状态写成期望，等于要求这个错误永远存在；
而且那么生成的样本连 bug 都复现不出来（parent 会被补成正确的）。

## 文件

- `cloud.json`：一帧云采集（`network_domains` + `network_segments` + 带 `subnet_external_ref` 的 `hosts`）。
- `edge.jsonl`：一行一帧端侧主机（`hosts[]` + `interfaces[]`），`source_name` 各不相同 ——
  端侧的 `ingest_scope` 是**按主机**划分的，回放必须保留这个形状。
  地址里的 `cidr` 故意保留「主机地址/掩码」，它就是采集端的原始形状。

## 脱敏

主机名、`machine_id`、`cloud_instance_id`、云账号、VPC / 子网 `external_ref` 全部换成稳定假值
（`node-01…` / `machine-01…` / `cloud:acct-a` / `vpc-01…` / `subnet-0001…`）。
私有 IP 与 CIDR **保留**：样本的价值就在真实的网段结构（多网卡、docker 网桥、IPv6 ULA、
跨 VPC 同 CIDR 之类），平移网段会让这些关系失真。

## 重新生成

```bash
# 1) 站点上只读导出四张表（只取现役行）
ssh root@10.168.0.97 \
  'docker exec -i wist-field-stack-pg-1000000000000000001-atlas psql -tA -U atlas -d wist_atlas -f -' \
  < scripts/export-site-fixtures.sql > /tmp/site-dump.json

# 2) 生成样本
python3 scripts/export-site-fixtures.py --dump /tmp/site-dump.json --out fixtures/site-alpha
```

脱敏映射按名字排序生成，**同一份 dump 重跑结果一致**，可以直接看 diff 判断现场变化。

## 验收门（改样本/改引擎时必须守住）

把样本喂给「还没有修复」的引擎，测试必须红：

- 去掉 `resolve_network_candidate` 的「同域才按 CIDR 合并」→
  `云子网 10.118.0.0/24 被搬进了兜底域`。
- 把 `network_cidr` 改成恒等（模拟 0.9.2）→
  `段的 cidr 不是网络地址（归一化漏了）：10.178.0.6/24`。

两条都能红，说明样本确实描述了这个现场，而不是一个「本来就对」的现场。
