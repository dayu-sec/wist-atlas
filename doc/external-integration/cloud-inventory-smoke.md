# 云资产接入 smoke：真账号 → 真库

单元用例和 `--ignored` 真库用例都只用构造数据。**构造数据不会暴露「字段名对不上」「
sync/async 只改了一边」「某条 SQL 从没被执行过」这三类问题** —— 它们恰恰是真账号跑一次
才会露头的。这份手册是那条链路的固定跑法。

## 为什么值得每次改动后跑

第一次跑这套流程时（2026-11-13），一次就抓到两个单测抓不到的 bug：

| 症状 | 真因 |
| --- | --- |
| 库里 20 个子网 / 10 个 VPC 的 `cloud_account` 全是 NULL，退役永远打不到它们 | `atlas-wist-ingest` 只给主机和 EIP 写了 `cloud_account` |
| 子网的 `cloud_account` 补上后仍然是 NULL，`ingest_scope` 也是 NULL | `materialize_candidates_async` **没跟着 sync 一起改** —— 而生产路径走的正是 async |
| 某个 VPC 的子网全删光那一轮，整条 ingest 报 `error serializing parameter 0` | `get_network_domain` 的 SQL 写成 `= $1`，参数是 `&str`，tokio-postgres 按列类型推成 `uuid` |

## 链路

```
wist-harvest --source <云账号源>  ──TCP 帧──▶  capture.py 落盘
                                                │
                              make_rounds.py 造多轮（每轮少一台/少一个子网）
                                                │
                          atlas-wist-ingest --store postgres  ──▶  PG
                                                                  │
                                                    psql 断言（下表）
```

## 步骤

```sh
# 1. 真采集（凭据走 sec-value.yml，不要写进命令行）
python3 capture.py out/frame.bin 19501 &
wist-harvest once --config harvest.toml --source sources.d/tencent-cloud-prod.toml --fresh

# 2. 造轮次：round1 = 原始快照，round2..N = 每轮少一台主机
python3 make_rounds.py out/frame.bin out/rounds 4

# 3. 灌库（每轮一个独立 checkpoint，否则第二轮会被当成已消费）
for r in 1 2 3 4; do
  DATABASE_URL=... atlas-wist-ingest --input out/rounds/round$r.jsonl \
    --checkpoint out/rounds/ck$r --tenant <TENANT_UUID> --store postgres --once
done
```

## 断言清单

跑完 round1 就该成立（**注意 `no_acct` 三列必须全是 0**，否则退役逻辑对该类对象永久失效）：

| 检查 | 期望 |
| --- | --- |
| `host_inventory` 行数 | ≥ 快照里的 `CLOUD_HOST` 条数 |
| `host_inventory.cloud_instance_id` 非空 | 全部（云侧来源） |
| `network_segment` / `network_domain` / `elastic_ip` 的 `cloud_account is null` | **0** |
| `network_segment.ingest_scope is null` | **0** |
| `host_net_assoc where valid_to is null` | 有私网 IP 的主机应各有一条 |
| `network_interface` / `vpc_peering` / `cloud_network` / `security_group` / `nat_gateway` / `network_acl` / `load_balancer` 行数 | 等于快照对应 `Assets` 条数（该类型 `partial` 时只含成功工作项） |
| 新资源表 `cloud_account is null`（`stale_at is null`） | **0** |
| 新资源表 `data->>'ingest_scope' is null` | **0** |
| `public_address` 的 `identity_key` | 唯一（`group by tenant_id, data->>'identity_key' having count(*) > 1` 为 0 行）；同账号同 `address` 不因 NAT/ENI/host 投影重复计数 |
| `cloud_network_attachment` / `security_group_binding` / `network_acl_association` / `public_address_binding` 开放行 | 分别对应 CCN/CEN 挂载、主机/ENI 安全组绑定、子网 ACL 关联、已绑定公网地址 |
| 子网 `network_acl_id` 投影与 `network_acl_association` | 有 `network_acl_id` 的存活子网都有对应开放关联（缺失为 0） |
| `host_net_assoc.network_interface_id` / `network_interface_external_ref` | 有 ENI 的主机关联至少一项非空（无 ENI 的旧数据允许空） |
| `network_interface_ip` 行数与内容 | 等于存活 ENI 的 `private_ips` + `ipv6_addresses`（按地址去重）；`family`/`is_primary`/`public_ip_address` 与 ENI 行一致；无孤儿行 |
| 新对象 `rules_state` | ENI / 对等连接 `not_applicable`；安全组、NAT、ACL、CCN/CEN、负载均衡 `not_collected`（带对应 `parts`，如 NAT `snat`/`dnat`、LB `listeners`/`rules`） |

```sql
select (select count(*) from host_inventory) hosts,
       (select count(*) from network_segment where cloud_account is null) seg_noacct,
       (select count(*) from network_domain where cloud_account is null) dom_noacct,
       (select count(*) from elastic_ip where cloud_account is null) eip_noacct,
       (select count(*) from network_segment where ingest_scope is null) seg_noscope;
```

第一梯队新表（资源行要求 `cloud_account` 与 `data->>'ingest_scope'` 非空；
关系表只看开放窗口与父对象对应）：

```sql
select (select count(*) from network_interface where stale_at is null) enis,
       (select count(*) from network_interface_ip) eni_ips,
       (select count(*) from vpc_peering where stale_at is null) peerings,
       (select count(*) from cloud_network where stale_at is null) ccn_cen,
       (select count(*) from security_group where stale_at is null) sgs,
       (select count(*) from nat_gateway where stale_at is null) nats,
       (select count(*) from network_acl where stale_at is null) acls,
       (select count(*) from load_balancer where stale_at is null) lbs,
       (select count(*) from public_address where stale_at is null) public_addrs,
       (select count(*) from network_interface where stale_at is null and cloud_account is null) eni_noacct,
       (select count(*) from vpc_peering where stale_at is null and cloud_account is null) peer_noacct,
       (select count(*) from cloud_network where stale_at is null and cloud_account is null) ccn_noacct,
       (select count(*) from security_group where stale_at is null and cloud_account is null) sg_noacct,
       (select count(*) from nat_gateway where stale_at is null and cloud_account is null) nat_noacct,
       (select count(*) from network_acl where stale_at is null and cloud_account is null) acl_noacct,
       (select count(*) from load_balancer where stale_at is null and cloud_account is null) lb_noacct,
       (select count(*) from public_address where stale_at is null and cloud_account is null) pa_noacct;

-- 资源表 ingest_scope 缺失数
select (select count(*) from network_interface where data->>'ingest_scope' is null) eni_noscope,
       (select count(*) from vpc_peering where data->>'ingest_scope' is null) peer_noscope,
       (select count(*) from cloud_network where data->>'ingest_scope' is null) ccn_noscope,
       (select count(*) from security_group where data->>'ingest_scope' is null) sg_noscope,
       (select count(*) from nat_gateway where data->>'ingest_scope' is null) nat_noscope,
       (select count(*) from network_acl where data->>'ingest_scope' is null) acl_noscope,
       (select count(*) from load_balancer where data->>'ingest_scope' is null) lb_noscope,
       (select count(*) from public_address where data->>'ingest_scope' is null) pa_noscope;

-- 关系开放行（默认查询只看 valid_to IS NULL）
select (select count(*) from cloud_network_attachment where valid_to is null) ccn_attach,
       (select count(*) from security_group_binding where valid_to is null) sg_bind,
       (select count(*) from network_acl_association where valid_to is null) acl_assoc,
       (select count(*) from public_address_binding where valid_to is null) pa_bind;

-- 公网地址去重：identity_key 唯一；同一账号同一地址不应有多个 PublicAddress
select tenant_id, data->>'identity_key', count(*)
from public_address group by 1, 2 having count(*) > 1;
select tenant_id, cloud_account, data->>'address', count(*)
from public_address where stale_at is null group by 1, 2, 3 having count(*) > 1;

-- ENI IP 子表无孤儿行（父对象已退役或不存在，应为 0）；
-- 并校验每个存活 ENI 都至少有一行 IP（除非其 private_ips/ipv6 都为空）
select count(*) as eni_ip_orphans
from network_interface_ip ip
where not exists (
  select 1 from network_interface i
  where i.network_interface_id = ip.network_interface_id and i.stale_at is null
);

-- 子网 ACL 投影与关联一致（应为 0）
select count(*) as subnet_acl_missing
from network_segment s
where s.network_acl_id is not null and s.stale_at is null
  and not exists (
    select 1 from network_acl_association a
    where a.valid_to is null and a.data->>'network_segment_id' = s.network_segment_id::text
  );
```

跑完第 3 个「缺席」轮之后：

| 对象 | 期望 |
| --- | --- |
| 被移除的主机 | `stale_at` 非空，`miss_count = 3` |
| 被移除的子网 | 同上；**行不删除** |
| 被移除的 EIP | 同上 |
| 被移除的 ENI / 对等连接 / CCN(CEN) / 安全组 / NAT / ACL / 负载均衡 | 同上；**行不删除** |
| 被移除 ENI 的 `network_interface_ip` | 随父对象退役同步清空（不留孤儿行） |
| 被移除对象的关系（CCN 挂载 / SG 绑定 / ACL 关联 / 公网地址绑定） | 开放行封口（`valid_to` 非空）；历史区间保留 |
| 被移除 EIP 的 `PublicAddress` | `stale_at` 非空；`public_address_binding` 无开放行 |
| 类型 `partial` / `failed` / `skipped` 的对象 | `miss_count` **不动**、不标 stale（只 upsert，不判死） |
| 子网还在的 VPC | `stale_at` **为空**（不能因为同账号别的段没了就退役） |
| 子网全没了的 VPC | `stale_at` 非空 |

再把原始快照灌一轮（新 `snap_id`），所有 `stale_at` 必须被清空、`miss_count` 归零，
关系重新开放、`PublicAddress` 绑定重建（旧区间的 `valid_to` 保留）——
**退役必须可逆**，否则一次采集抖动就留下永久错误的目录。

## 类型级 partial 与 `type_states`

正常一轮（十一类全开、接口正常）快照应满足：

| 检查 | 期望 |
| --- | --- |
| `coverage.scope` / `coverage.complete` | `account` / `true` |
| `coverage.type_states` | 十一类均为 `complete`（AWS 仅出现的四类） |

模拟单类型不可用（推荐用关闭开关验证，不需要改权限）：临时在数据源里写
`assets.network_acl = false`（或让某类接口权限不足），再跑一轮：

| 检查 | 期望 |
| --- | --- |
| 快照仍发布（非 `Aborted`） | 其他类型数据照常入库 |
| `coverage.type_states` | 关闭类型为 `skipped`；权限不足为 `failed` 且 `error_class = permission_denied`；部分工作项失败为 `partial`（带 `completed_items` / `failed_items`） |
| `coverage.complete` / `coverage.scope` | `false`；`scope` 仍为 `account`（不因类型失败降级） |
| 失败/跳过类型已有对象的 `miss_count` | **不动**（不推进淘汰、不标 stale） |
| 其他 `complete` 类型 | 正常 upsert 与 3 轮退役清扫不受影响 |

恢复开关/权限后再跑一轮：该类型 `type_states.state = complete`，对象恢复 `stale_at`
清空、`miss_count = 0`。旧版 harvest 快照没有 `type_states` 时仍回退旧语义：
`scope == account && complete && account` 才允许全局退役；新版 atlas 不能把缺键当成全类可扫。

## 退役权：一个账号只认一个采集器

一个云账号只该由一个采集器声称账号级完整覆盖。两个生产者同时报同一账号时，每帧都会给
缺行 `miss_count + 1`，退役速度直接翻倍（3 轮变 1.5 轮）。

| 检查 | 期望 |
| --- | --- |
| `retirement_owner` 行数 | 每个 `(tenant, cloud_account)` **恰好 1 行** |
| 换一个生产者名重跑同一帧 | ingest 成功入库，但打 warn「本帧不推进退役」且 `miss_count` **不动** |
| 持有者 `claimed_at` 超过 `RETIREMENT_OWNER_TTL_HOURS` | 新生产者可以接管（不再报 warn） |

## 不要拿它验的东西

- **用户可见性**：本手册只查库。页面/接口是否能看见这些资产是另一件事（见
  `doc/roadmap/todo-backlog.md` 里 EIP 读接口那条）。
- **性能**：真账号 26 台机的量级说明不了大规模问题。
