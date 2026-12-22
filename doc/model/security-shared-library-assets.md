# 安全相关共享库资产（Linux `.so`）

> 关联：`wist-agentd/docs/design/security-shared-library-collection.md`（采集侧决策）。

## 1. 目标与范围

把 agentd 在 Linux 上按白名单采集到的共享库（`kind = "library"`，`source = "package"`）
接到 atlas 的完整链路：**适配器 → ingest → 物化 → 存储 → 只读 API**。

首版覆盖：

- 主机维度：`GET /api/hosts/{id}/libraries`
- 跨主机聚合：`GET /api/libraries`、`/api/libraries/hosts`、`/api/libraries/deployments`
- 存储：`library_instance`（明细）与 `library_scan`（扫描摘要），迁移
  `0032_library_instance.sql`

不覆盖（延后）：

- 漏洞/advisory 匹配（后续在软件归一化链路上做）
- Windows DLL / macOS `.dylib`
- 进程 → 库的显式边（当前只有 `loaded_by` 进程名与 `loaded_process_count`）

## 2. 为什么单独建模

共享库没有 `systemd_unit` / `container` / `argv0` 这类部署位锚点：

- 身份是 **主机 + 规范路径**（`host_id, real_path`），不是 soname
  （`ldconfig` 给 `libssl.so.3`、`/proc/maps` 给 `libssl.so.3.0.13`，用 soname 会抖）。
- 版本口径来自包归属（`dpkg`/`rpm`）或 OpenSSL 横幅，不采 hash。
- 「是否加载」是三态 `true` / `false` / `unknown`：`/proc` 视图不完整（非 root、
  部分 PID 不可读）时**不能**写成 `false`。

因此与 `software_instance` 分表建模，但复用 `SoftwareStore` / `AsyncSoftwareStore`
的存储接口与「缺席不清扫、空列表才清扫」语义。

## 3. 线格式

### 3.1 agentd → adapter（快照资源）

明细资源 `kind = "library"`，属性与 agentd 设计文档 §5.1 一致：

`library.name`、`library.path`、`library.real_path`（可缺省，回退 `path`）、
`library.category`、`library.arch`、`library.size_bytes`、`library.package_name`、
`library.version`、`library.version_source`、`library.loaded`（`true`/`false`/`unknown`）、
`library.loaded_process_count`、`library.loaded_by`（逗号分隔，最多 8 个）。

摘要资源 `resource_id = <host_id>:library:summary`，`library.kind = "summary"`：
`library.count`、`library.digest`、`library.truncated`、`library.listing_cap`、
`library.ldconfig_status`、`library.proc_maps_status`、`library.package_index_status`。

### 3.2 adapter → atlas（`atlas.in.edge.v1`）

`payload.libraries` 是一个对象（`None` 时**整个键不出现**）：

```json
{
  "items": [
    {
      "name": "libssl.so.3",
      "path": "/usr/lib/x86_64-linux-gnu/libssl.so.3",
      "real_path": "/usr/lib/x86_64-linux-gnu/libssl.so.3.0.13",
      "category": "crypto",
      "arch": "x86_64",
      "size_bytes": 733184,
      "package_name": "libssl3t64",
      "version": "3.0.13-0ubuntu3.15",
      "version_source": "package",
      "loaded": "true",
      "loaded_process_count": 2,
      "loaded_by": ["nginx", "sshd"]
    }
  ],
  "count": 53,
  "digest": "sha256:...",
  "truncated": false,
  "listing_cap": 256,
  "ldconfig_status": "ok",
  "proc_maps_status": "ok",
  "package_index_status": "ok"
}
```

适配器**只在快照里存在摘要资源（count + digest）时才输出 `libraries`**；
摘要资源本身不进 `items`。两个来源都不可用时 agentd 不产摘要 → atlas 不会收到
`libraries` → 不触发清扫（避免把「看不见」读成「没有共享库」）。

## 4. 物化与退役语义

- 按 `(host_id, real_path)` upsert，保留原 `library_id` 与 `first_seen_at`，
  `last_seen_at = max(...)`。
- `library.loaded` 原样三态保存；`loaded_by` 最多保留 8 个。
- 扫描摘要按主机 upsert 到 `library_scan`。
- 只有 `libraries.items` 存在（`reported`）、本轮所有候选都可规划（`all_planned`）
  **且摘要完整**（`truncated = false` 且 `count <= items 数`）时，才把该主机未出现的
  现役行标 `stale_at`。截断/只拿到子集时仍写入明细与摘要，但**不做退役清扫**。
- 帧里找不到主机：不写明细、不写摘要、不清扫，计入 `unresolved_library_count`。

ingest 回执 `PipelineRunSummary` 新增：
`library_count`、`stale_library_count`、`unresolved_library_count`。

## 5. API

所有接口 camelCase，命名与软件资产接口同构。

### 5.1 `GET /api/hosts/{id}/libraries`

返回 `libraries[]`（明细）与 `scan`（最近扫描摘要，未采过为 `null`）。
单项字段：`libraryId`、`name`、`path`、`realPath`、`category`、`arch`、`sizeBytes`、
`packageName`、`version`、`versionSource`、`loaded`、`loadedProcessCount`、`loadedBy`、
`firstSeenAt`、`lastSeenAt`。

### 5.2 `GET /api/libraries`

按小写化 soname 聚合，支持 `q`（库名/包名/路径/版本子串）、`category`、
`loaded`（`true`/`false`/`unknown`）、`limit`/`offset`。
返回 `libraries[]`（`key`、`name`、`packageName`、`categories`、`hostCount`、
`loadedHostCount`、`versions[]`、`lastSeenAt`）、`total`、`limit`、`offset`、`truncated`。

### 5.3 `GET /api/libraries/hosts?key=...`

持有该 soname 的主机列表（`hostId`、`hostName`、路径、版本、包名、`loaded`、
`loadedProcessCount`、`loadedBy`），`key` 为空返回 400。

### 5.4 `GET /api/libraries/deployments`

跨主机部署位，支持 `q` / `category` / `loaded` / `host_id` 过滤，保留
`libraryId`、`hostId`、`hostName`、`realPath`、`versionSource` 等完整事实。

### 5.5 语义约定

- 所有跨主机视图**排除退役主机**（与软件一致）。
- `loaded = "unknown"` 原样输出，不能用 `false` 覆盖。
- 扫描上限 `MAX_LIBRARY_SCAN = 50_000`（单机最多 256 条，约覆盖 195 台满配主机）；
  超限时 `truncated = true`。

## 6. 存储

迁移 `0032_library_instance.sql`：

- `library_instance`：`library_id` 主键，`UNIQUE (host_id, real_path)`，
  `loaded TEXT NOT NULL DEFAULT 'unknown'`，`loaded_by JSONB NOT NULL DEFAULT '[]'`，
  `stale_at TIMESTAMPTZ`（NULL = 现役）。
- `library_scan`：`host_id` 主键，存 `count` / `digest` / `truncated` / `listing_cap` /
  三个探针状态 / `observed_at` / `updated_at`。

内存、Postgres 同步/异步与 `MemoryPostgresExecutor` 替身均有对应实现。
