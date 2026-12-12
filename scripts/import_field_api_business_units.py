#!/usr/bin/env python3
"""把 wist-field-api 的 `[[business.units]]` 一次性导入 Atlas。

背景：
- field-api 的 `agents` 是 VictoriaMetrics 的 `agent` label（形如 `agent-host-<hash>`）。
- Atlas 的 `/api/hosts` 现在输出 `agentId`，来自 `host_agent_identity`：
  只由 edge 帧写入，云侧快照不会覆盖；历史数据从 edge `ingest_scope` 回填。
- 这是 **best-effort**：纯云主机没有 agent（`agentId` 为空）；对不上的 agent
  会列在 unmatched 里，不猜、不按名字硬套。

用法：
  WIST_ATLAS_TOKEN=... python3 scripts/import_field_api_business_units.py \
    --base-url http://127.0.0.1:18080 \
    --tenant <cust_id> \
    --config /path/to/field-api.toml \
    [--dry-run] [--overwrite]

行为：
- 业务单元按 `externalId = unit.id` 复用；缺的才创建（origin=manual）。
- 归属一律写 `manual` + `primary=true`。
- 主机已有 active 归属时默认跳过；`--overwrite` 会把旧 primary 收口后改归当前单元。
- `--dry-run` 只打印计划，不写。

依赖：Python 3.9+，`toml` 包（`pip install toml`）。
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request
from typing import Any, Dict, List, Optional, Tuple

try:
    import toml  # type: ignore
except ImportError:  # pragma: no cover - 运行期提示比 traceback 更有用
    print("缺少 toml 包：pip install toml", file=sys.stderr)
    raise SystemExit(2)


def api_request(
    base_url: str,
    token: str,
    method: str,
    path: str,
    tenant: Optional[str],
    body: Optional[Dict[str, Any]] = None,
) -> Tuple[int, Any]:
    url = base_url.rstrip("/") + path
    if tenant:
        separator = "&" if "?" in url else "?"
        url += separator + "tenant=" + urllib.parse.quote(tenant)
    data = None
    headers = {
        "Accept": "application/json",
        "Authorization": f"Bearer {token}",
    }
    if body is not None:
        data = json.dumps(body).encode("utf-8")
        headers["Content-Type"] = "application/json"
    request = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(request) as response:
            raw = response.read()
            return response.status, json.loads(raw) if raw else None
    except urllib.error.HTTPError as error:
        raw = error.read()
        try:
            payload = json.loads(raw) if raw else None
        except json.JSONDecodeError:
            payload = raw.decode("utf-8", errors="replace")
        return error.code, payload


def fetch_hosts(base_url: str, token: str, tenant: Optional[str]) -> List[Dict[str, Any]]:
    hosts: List[Dict[str, Any]] = []
    offset = 0
    while True:
        status, payload = api_request(
            base_url,
            token,
            "GET",
            f"/api/hosts?limit=500&offset={offset}",
            tenant,
        )
        if status != 200 or not isinstance(payload, dict):
            raise RuntimeError(f"GET /api/hosts 失败：{status} {payload}")
        batch = payload.get("data", {}).get("hosts", [])
        hosts.extend(batch)
        if len(batch) < 500:
            return hosts
        offset += 500


def fetch_units(base_url: str, token: str, tenant: Optional[str]) -> List[Dict[str, Any]]:
    status, payload = api_request(
        base_url, token, "GET", "/api/business-units?limit=500", tenant
    )
    if status != 200 or not isinstance(payload, dict):
        raise RuntimeError(f"GET /api/business-units 失败：{status} {payload}")
    return payload.get("data", {}).get("units", [])


def fetch_memberships(
    base_url: str, token: str, tenant: Optional[str]
) -> List[Dict[str, Any]]:
    status, payload = api_request(
        base_url, token, "GET", "/api/business-memberships?limit=500", tenant
    )
    if status != 200 or not isinstance(payload, dict):
        raise RuntimeError(f"GET /api/business-memberships 失败：{status} {payload}")
    return payload.get("data", {}).get("memberships", [])


def unit_key(unit: Dict[str, Any]) -> str:
    return str(unit.get("externalId") or "")


def find_unit(units: List[Dict[str, Any]], external_id: str) -> Optional[Dict[str, Any]]:
    for unit in units:
        if unit_key(unit) == external_id:
            return unit
    return None


def create_unit(
    base_url: str,
    token: str,
    tenant: Optional[str],
    external_id: str,
    name: str,
    dry_run: bool,
) -> Dict[str, Any]:
    body = {
        "name": name,
        "externalId": external_id,
        # 用 field-api 作为 source_system：external_id 的作用域是
        # (tenant, source_system, external_id)，避免和手工单元撞。
        "sourceSystem": "field-api",
    }
    if dry_run:
        return {"id": "<dry-run>", "name": name, "externalId": external_id}
    status, payload = api_request(
        base_url, token, "POST", "/api/business-units", tenant, body
    )
    if status == 200 and isinstance(payload, dict):
        return payload.get("data", {})
    if status == 409:
        # 已存在：刷新列表按 externalId 复用。
        existing = find_unit(fetch_units(base_url, token, tenant), external_id)
        if existing:
            return existing
    raise RuntimeError(f"创建业务单元 {external_id} 失败：{status} {payload}")


def assign_host(
    base_url: str,
    token: str,
    tenant: Optional[str],
    unit_id: str,
    host_id: str,
    dry_run: bool,
) -> None:
    if dry_run:
        return
    body = {
        "businessUnitId": unit_id,
        "targetKind": "host",
        "targetId": host_id,
        "primary": True,
    }
    status, payload = api_request(
        base_url, token, "PUT", "/api/business-memberships", tenant, body
    )
    if status != 200:
        raise RuntimeError(f"归入主机 {host_id} 失败：{status} {payload}")


def main() -> int:
    parser = argparse.ArgumentParser(
        description="把 field-api 的 business.units 导入 Atlas"
    )
    parser.add_argument("--base-url", default="http://127.0.0.1:18080")
    parser.add_argument(
        "--token",
        default=os.environ.get("WIST_ATLAS_TOKEN", ""),
        help="Atlas 读/写令牌；默认读 WIST_ATLAS_TOKEN",
    )
    parser.add_argument(
        "--tenant",
        default=os.environ.get("WIST_ATLAS_TENANT", ""),
        help="多客户部署的客户号；单库部署可留空",
    )
    parser.add_argument("--config", required=True, help="field-api.toml 路径")
    parser.add_argument("--dry-run", action="store_true", help="只打印计划，不写入")
    parser.add_argument(
        "--overwrite",
        action="store_true",
        help="主机已有 active 归属时也改归当前单元（默认跳过）",
    )
    args = parser.parse_args()

    if not args.token:
        print("缺少令牌：--token 或 WIST_ATLAS_TOKEN", file=sys.stderr)
        return 2
    tenant = args.tenant.strip() or None

    raw = toml.load(args.config)
    config_units = raw.get("business", {}).get("units", [])
    if not config_units:
        print(f"{args.config} 里没有 [[business.units]]", file=sys.stderr)
        return 1

    hosts = fetch_hosts(args.base_url, args.token, tenant)
    host_by_agent: Dict[str, Dict[str, Any]] = {}
    duplicate_agents: List[str] = []
    for host in hosts:
        agent_id = host.get("agentId")
        if not agent_id:
            continue
        if agent_id in host_by_agent:
            duplicate_agents.append(agent_id)
            continue
        host_by_agent[agent_id] = host

    existing_units = fetch_units(args.base_url, args.token, tenant)
    existing_memberships = fetch_memberships(args.base_url, args.token, tenant)
    assigned_hosts = {
        str(membership.get("targetId"))
        for membership in existing_memberships
        if membership.get("targetKind") == "host"
    }

    created_units = 0
    reused_units = 0
    assigned = 0
    skipped = 0
    unmatched: List[Tuple[str, str]] = []
    conflicts: List[Tuple[str, str, str]] = []

    for raw_unit in config_units:
        external_id = str(raw_unit.get("id", "")).strip()
        if not external_id:
            print("跳过没有 id 的业务单元", file=sys.stderr)
            continue
        name = str(raw_unit.get("name") or external_id)
        agents = [str(agent).strip() for agent in raw_unit.get("agents", [])]
        agents = [agent for agent in agents if agent]

        unit = find_unit(existing_units, external_id)
        if unit:
            reused_units += 1
        else:
            unit = create_unit(
                args.base_url, args.token, tenant, external_id, name, args.dry_run
            )
            existing_units.append(unit)
            created_units += 1
        unit_id = str(unit.get("id"))

        for agent_id in agents:
            host = host_by_agent.get(agent_id)
            if not host:
                unmatched.append((external_id, agent_id))
                continue
            host_id = str(host.get("id"))
            if host_id in assigned_hosts and not args.overwrite:
                conflicts.append((external_id, agent_id, host.get("hostName", host_id)))
                skipped += 1
                continue
            assign_host(
                args.base_url, args.token, tenant, unit_id, host_id, args.dry_run
            )
            assigned_hosts.add(host_id)
            assigned += 1

    mode = "dry-run" if args.dry_run else "applied"
    print(f"mode={mode}")
    print(f"units_created={created_units}")
    print(f"units_reused={reused_units}")
    print(f"memberships_assigned={assigned}")
    print(f"memberships_skipped={skipped}")
    print(f"agents_unmatched={len(unmatched)}")
    print(f"agents_duplicate={len(duplicate_agents)}")
    for unit_id, agent_id in unmatched:
        print(f"unmatched unit={unit_id} agent={agent_id}")
    for agent_id in duplicate_agents:
        print(f"duplicate_agent={agent_id}")
    for unit_id, agent_id, host_name in conflicts:
        print(f"skipped unit={unit_id} agent={agent_id} host={host_name} (already assigned)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
