#!/usr/bin/env python3
"""把现场 alpha 站点的 atlas 库导出成 `fixtures/site-alpha/` 回放夹具。

为什么从**库行**反推而不是直接存原始帧：原始 payload 没有留存
（`ingest_job.payload_ref` 全为空），只能按落库结果重建。

两层，可信度不同（见 fixtures/site-alpha/README.md）：

* **事实层**（从库里的 `host_inventory` / `host_net_assoc` 反推）：每台端侧主机一帧
  `hosts[] + interfaces[]`，IP / 网卡 / machine_id 都是当时 agent 报的值。
* **云侧层**（按 VPC CIDR 包含关系**显式声明**）：`子网 → VPC` 不抄库里的
  `network_domain_id`（那正是会出错的一维），而是用 `network_domain.cidr` 重新推导，
  并要求每个子网唯一落在一个 VPC 里；不唯一就直接报错。

用法：
    # 1) 在站点上导出四张表的快照（只读）
    psql -tA -f scripts/export-site-fixtures.sql > /tmp/site-dump.json
    #    或：ssh root@<site> 'docker exec -i <pg-atlas> psql -tA -U atlas -d wist_atlas -f -' \\
    #        < scripts/export-site-fixtures.sql > /tmp/site-dump.json
    # 2) 生成夹具
    python3 scripts/export-site-fixtures.py --dump /tmp/site-dump.json \\
        --out fixtures/site-alpha

脱敏：主机名 / machine_id / cloud_instance_id / 云账号 / VPC 与子网 external_ref
全部换成稳定假值；私有 IP 与 CIDR 保留（夹具的价值就在于真实的网段结构）。
"""

from __future__ import annotations

import argparse
import ipaddress
import json
import pathlib


def load(path: pathlib.Path) -> dict:
    return json.loads(path.read_text())


def cidr_contains(outer: str | None, inner: str | None) -> bool:
    if not outer or not inner:
        return False
    try:
        return ipaddress.ip_network(inner, strict=False).subnet_of(
            ipaddress.ip_network(outer, strict=False)
        )
    except ValueError:
        return False


def canonical(ip: str, prefix: int) -> str:
    return str(ipaddress.ip_network(f"{ip}/{prefix}", strict=False))


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dump", required=True, type=pathlib.Path)
    parser.add_argument("--out", required=True, type=pathlib.Path)
    args = parser.parse_args()

    raw = load(args.dump)
    domains = raw["domains"]
    segments = raw["segments"]
    hosts = raw["hosts"]
    assocs = raw["assocs"]

    # ---- 稳定映射（按名字排序，重跑结果一致） --------------------------------
    edge_hosts = sorted((h for h in hosts if h["machine_id"]), key=lambda h: h["name"])
    cloud_hosts = sorted((h for h in hosts if not h["machine_id"]), key=lambda h: h["name"])
    host_alias = {}
    for idx, host in enumerate(edge_hosts, start=1):
        host_alias[host["id"]] = (f"node-{idx:02d}", f"machine-{idx:02d}")
    for idx, host in enumerate(cloud_hosts, start=1):
        host_alias[host["id"]] = (f"cloud-{idx:02d}", None)

    vpc_refs = sorted({d["external_ref"] for d in domains if d["external_ref"]})
    vpc_alias = {ref: f"vpc-{idx:02d}" for idx, ref in enumerate(vpc_refs, start=1)}

    subnet_refs = sorted({s["external_ref"] for s in segments if s["external_ref"]})
    subnet_alias = {ref: f"subnet-{idx:04d}" for idx, ref in enumerate(subnet_refs, start=1)}

    account_alias = {
        account: f"cloud:acct-{chr(ord('a') + idx)}"
        for idx, account in enumerate(
            sorted({s["cloud_account"] for s in segments if s["cloud_account"]})
        )
    }
    default_account = next(iter(account_alias.values()), "cloud:acct-a")

    seg_by_id = {s["id"]: s for s in segments}

    # ---- 云侧：子网 → VPC（按 CIDR 包含关系重新推导，不抄库里的 domain_id） ----
    vpc_by_id = {d["id"]: d for d in domains}
    cloud_segments = [s for s in segments if s["external_ref"]]
    authored_parent = {}
    for seg in cloud_segments:
        owners = [d for d in domains if cidr_contains(d["cidr"], seg["cidr"])]
        if len(owners) != 1:
            raise SystemExit(
                f"子网 {seg['cidr']} ({seg['external_ref']}) 的 VPC 归属不唯一："
                f"{[d['name'] for d in owners]} —— 夹具不能靠猜"
            )
        owner = owners[0]
        if not owner["external_ref"]:
            raise SystemExit(f"子网 {seg['cidr']} 落在没有 external_ref 的域上，无法声明")
        authored_parent[seg["id"]] = owner["external_ref"]

    # ---- 云侧一帧 -----------------------------------------------------------
    used_domains = {authored_parent.get(s["id"]) for s in cloud_segments}
    used_domains.discard(None)
    cloud_payload = {
        "network_domains": [
            {
                "external_ref": vpc_alias[d["external_ref"]],
                "name": d["name"],
                "cidr": d["cidr"],
                "cloud_account": account_alias.get(d["cloud_account"], default_account),
            }
            for d in sorted(domains, key=lambda d: (d["name"], d["external_ref"] or ""))
            if d["external_ref"]
        ],
        "network_segments": [
            {
                "segment_name": s["name"],
                "cidr": s["cidr"],
                "gateway_ip": s["gateway_ip"],
                "external_ref": subnet_alias[s["external_ref"]],
                "parent_external_ref": vpc_alias[authored_parent[s["id"]]],
                "cloud_account": account_alias.get(s["cloud_account"], default_account),
            }
            for s in sorted(cloud_segments, key=lambda s: s["cidr"])
        ],
        "hosts": [
            {
                "hostname": host_alias[h["id"]][0],
                "cloud_instance_id": f"ins-{idx:04d}",
                "cloud_account": account_alias.get(h["cloud_account"], default_account),
                "ip_addr": assoc["ip_addr"],
                "subnet_external_ref": subnet_alias[seg_by_id[assoc["segment_id"]]["external_ref"]],
            }
            for idx, h in enumerate(cloud_hosts, start=1)
            for assoc in assocs
            if assoc["host_id"] == h["id"]
            and seg_by_id[assoc["segment_id"]]["external_ref"] is not None
        ],
    }

    # ---- 事实层：每台端侧主机一帧 -------------------------------------------
    edge_frames = []
    for idx, host in enumerate(edge_hosts, start=1):
        name, machine = host_alias[host["id"]]
        interfaces = {}
        for assoc in sorted(
            (a for a in assocs if a["host_id"] == host["id"]),
            key=lambda a: (a["iface_name"] or "", a["ip_addr"]),
        ):
            seg = seg_by_id[assoc["segment_id"]]
            cidr = seg["cidr"] or ""
            if "/" not in cidr:
                continue
            prefix = int(cidr.rsplit("/", 1)[1])
            family = "ipv6" if ":" in assoc["ip_addr"] else "ipv4"
            iface = interfaces.setdefault(
                assoc["iface_name"] or "",
                {"host_ref": name, "machine_id": machine, "addresses": []},
            )
            if assoc["iface_name"]:
                iface["name"] = assoc["iface_name"]
            iface["addresses"].append(
                {
                    "family": family,
                    "ip": assoc["ip_addr"],
                    "prefix": prefix,
                    # 采集端上报的是「主机地址/掩码」，归一化是 atlas 的活。
                    "cidr": f"{assoc['ip_addr']}/{prefix}",
                    "gateway": seg["gateway_ip"],
                }
            )
        edge_frames.append(
            {
                "source_name": f"wist:agent-host-{idx:04d}",
                "payload": {
                    "hosts": [{"hostname": name, "machine_id": machine}],
                    "interfaces": sorted(interfaces.values(), key=lambda i: i.get("name", "")),
                },
            }
        )

    cloud = {
        "source_kind": "externalsync",
        "source_name": "wist-harvest:cloud-a",
        "payload": cloud_payload,
    }

    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "cloud.json").write_text(
        json.dumps(cloud, ensure_ascii=False, indent=2, sort_keys=False) + "\n"
    )
    (args.out / "edge.jsonl").write_text(
        "".join(json.dumps(frame, ensure_ascii=False, sort_keys=False) + "\n" for frame in edge_frames)
    )

    print(
        f"vpc={len(cloud_payload['network_domains'])} "
        f"cloud_seg={len(cloud_payload['network_segments'])} "
        f"cloud_host={len(cloud_payload['hosts'])} "
        f"edge_frames={len(edge_frames)} "
        f"edge_addr={sum(len(i['addresses']) for f in edge_frames for i in f['payload']['interfaces'])}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
